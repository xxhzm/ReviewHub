"""Disposable integration dependencies. Run from repository root; never reads .env."""
import json
import os
import secrets
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.request import build_opener, ProxyHandler


class Gateway(BaseHTTPRequestHandler):
    delayed_pass = threading.Event()

    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path != '/v1/fixture/delayed-pass':
            self.send_error(404)
            return
        # Synchronize the test with the late response, without assuming a
        # particular machine speed or depending on a client disconnect.
        self.send_response(204 if self.delayed_pass.wait(timeout=5) else 504)
        self.end_headers()

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        example = {
            'decision': 'FAIL', 'summary': '测试替身要求补齐规范',
            'evidence': [{'source': 'diff', 'file': 'fixture.txt'}],
            'recommendations': ['补齐测试后再提交']
        }
        if 'personal.txt' in data['messages'][-1]['content']:
            example['evidence'][0]['file'] = 'personal.txt'
        slow = data['model'] == 'delayed-pass'
        if slow:
            time.sleep(2)
            example.update(decision='PASS', summary='延迟到达的测试响应', recommendations=[])
        # Fixture prices are explicit gateway metadata. A malformed first
        # answer is still metered, and retry charges have a different currency.
        usage = {'total_tokens': 11}
        invalid = data['model'] == 'invalid'
        if data['model'] == 'fixture' and 'fixture.txt' in data['messages'][-1]['content']:
            time.sleep(0.01)
            if '上次格式无效' in data['messages'][0]['content']:
                usage.update(cost='0.00501', currency='CNY')
            else:
                usage.update(cost=0.00125, currency='USD')
                invalid = True
        content = 'not JSON' if invalid else json.dumps(example)
        result = json.dumps({'choices': [{'message': {'content': content}}],
                             'usage': usage}).encode()
        try:
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(result)))
            self.end_headers()
            self.wfile.write(result)
        except (BrokenPipeError, ConnectionResetError):
            if not slow:
                raise
        if slow:
            self.delayed_pass.set()


created = []


def docker(*args):
    return subprocess.check_output(['docker', *args], text=True).strip()


def run(image, port, *args):
    name = 'rh-reviews-' + secrets.token_hex(6)
    cid = docker('run', '--rm', '-d', '--name', name, '-p',
                 f'127.0.0.1::{port}', *args, image)
    created.append(cid)
    return cid, docker('port', cid, str(port))


try:
    _, db = run('postgres:16-alpine', 5432, '-e', 'POSTGRES_HOST_AUTH_METHOD=trust',
                '--tmpfs', '/var/lib/postgresql/data')
    _, redis = run('redis:7.2-alpine', 6379)
    git, address = run('gitea/gitea:1.25.3-rootless', 3000, '-e',
                       'GITEA__security__INSTALL_LOCK=true',
                       '-e', 'GITEA__database__DB_TYPE=sqlite3',
                       '-e', 'GITEA__server__DISABLE_SSH=true',
                       '-e', 'GITEA__service__DISABLE_REGISTRATION=true',
                       '-e', 'GITEA__webhook__ALLOWED_HOST_LIST=host.docker.internal')
    url = 'http://' + address
    opener = build_opener(ProxyHandler({}))
    for _ in range(60):
        try:
            version = json.load(opener.open(url + '/api/v1/version', timeout=2))['version']
            print('Gitea', version, flush=True)
            break
        except (OSError, ValueError):
            time.sleep(0.5)
    else:
        raise RuntimeError('isolated Gitea not ready')

    def admin(*args):
        return docker('exec', git, 'gitea', 'admin', 'user', *args)

    admin('create', '--username', 'fixtureowner', '--email', 'fixture@example.org',
          '--random-password', '--must-change-password=false', '--admin')
    token = admin('generate-access-token', '--username', 'fixtureowner', '--token-name',
                  'reviews-fixture', '--scopes', 'all', '--raw')
    admin('create', '--username', 'fixtureauthor', '--email', 'author@example.org',
          '--random-password', '--must-change-password=false')
    author = admin('generate-access-token', '--username', 'fixtureauthor', '--token-name',
                   'reviews-author', '--scopes', 'all', '--raw')
    admin('create', '--username', 'fixturereviewer', '--email', 'reviewer@example.org',
          '--random-password', '--must-change-password=false')
    reviewer = admin('generate-access-token', '--username', 'fixturereviewer', '--token-name',
                     'reviews-reviewer', '--scopes', 'all', '--raw')
    server = ThreadingHTTPServer(('127.0.0.1', 0), Gateway)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = dict(os.environ, APP_MASTER_KEY=secrets.token_hex(32), SESSION_SECRET=secrets.token_hex(32),
               APP_PROFILE='demo', PUBLIC_BASE_URL='http://127.0.0.1:8080',
               MODEL_BASE_URL=f'http://127.0.0.1:{server.server_port}/v1',
               MODEL_API_KEY='', MODEL_NAME='fixture', MODEL_REQUESTS_PER_MINUTE='500',
               REVIEW_TEST_GIT=url,
               REVIEW_TEST_REVIEWER=reviewer, REVIEW_TEST_TOKEN=token, REVIEW_TEST_AUTHOR=author, REVIEW_TEST_REDIS='redis://' + redis,
               REVIEW_TEST_PG='postgres://postgres@' + db + '/postgres')
    subprocess.run(['cargo', 'test', '--locked', '-p', 'reviews', '--test', 'workflow',
                    '--', '--ignored', '--nocapture'], env=env, cwd='backend', check=True)
finally:
    for cid in reversed(created):
        subprocess.run(['docker', 'stop', '--time', '3', cid], stdout=subprocess.DEVNULL)
