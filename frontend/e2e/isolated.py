"""Create only disposable local test services. Never attach to a running project."""
from contextlib import ExitStack
from pathlib import Path
import base64
import json
import os
import re
import secrets
import socket
import subprocess
import sys
import time
import urllib.request

os.chdir(Path(__file__).resolve().parents[1])
docker_files = Path("../compose.yaml").read_text() + Path("../deploy/demo.yaml").read_text()
binary = Path("../backend/target/debug/reviewhub").resolve()
if not binary.is_file():
    sys.exit("First build the backend with cargo build --locked --bin reviewhub")
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def random_key():
    return secrets.token_hex(32)


def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return str(listener.getsockname()[1])


def docker(*args):
    result = subprocess.run(["docker", *args], text=True, stdout=subprocess.PIPE, timeout=240)
    if result.returncode:
        raise RuntimeError("Could not run Docker " + args[0])
    return result.stdout.strip()


def service(image, ports, env=None, args=()):
    digest = re.search(r"image: (" + re.escape(image) + r":[^\s]+@sha256:\w+)", docker_files)[1]
    flags = [part for port in ports for part in ["-p", "127.0.0.1::"+str(port)]]
    flags += [part for k, v in (env or {}).items() for part in ["-e", k+"="+v]]
    ident = docker("run", "--rm", "-d", *flags, digest, *args)
    stack.callback(subprocess.run, ["docker", "stop", "-t", "2", ident], stdout=subprocess.DEVNULL)
    return ident, [docker("port", ident, str(port)).split(":")[-1] for port in ports]


def ready(url):
    for _ in range(120):
        try:
            with opener.open(url, timeout=2):
                return
        except OSError:
            time.sleep(.25)
    raise RuntimeError("Service startup failed " + url)


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def run(cmd, env):
    proc = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    stack.callback(stop, proc)
    return proc


with ExitStack() as stack:
    database = dict(POSTGRES_USER="rh", POSTGRES_DB="rh", POSTGRES_PASSWORD=random_key())
    redis_password, admin_password, git_password = random_key(), random_key(), random_key()
    pg, (pg_port,) = service("postgres", [5432], database)
    _, (redis_port,) = service("redis", [6379], args=("redis-server", "--requirepass", redis_password))
    _, (smtp, mail) = service("axllent/mailpit", [1025, 8025], {"MP_DISABLE_VERSION_CHECK": "true"})
    gitea, (git_port,) = service("gitea/gitea", [3000], {
        "GITEA__security__INSTALL_LOCK": "true", "GITEA__server__DISABLE_SSH": "true",
        "GITEA__database__DB_TYPE": "sqlite3", "GITEA__actions__ENABLED": "false",
        "GITEA__service__DISABLE_REGISTRATION": "true", "GITEA__server__OFFLINE_MODE": "true",
        "GITEA__webhook__ALLOWED_HOST_LIST": "host.docker.internal",
        "GITEA__repository__DEFAULT_BRANCH": "main"})
    _, (model,) = service("python", [8000], args=("python", "-B", "-c", Path("../deploy/mock.py").read_text()))
    local = "http://127.0.0.1:"
    git = local + git_port
    ready(git + "/api/v1/version")
    ready(local + model + "/health")
    docker("exec", gitea, "gitea", "admin", "user", "create", "--username", "reviewbot",
           "--email", "reviewbot@example.test", "--password", git_password, "--must-change-password=false")
    docker("exec", gitea, "gitea", "admin", "user", "create", "--username", "author",
           "--email", "author@example.test", "--password", git_password, "--must-change-password=false")
    auth = "Basic " + base64.b64encode(("reviewbot:" + git_password).encode()).decode()

    def forge(path, body):
        request = urllib.request.Request(git + "/api/v1" + path, data=json.dumps(body).encode(),
                                         headers={"Authorization": auth, "Content-Type": "application/json"})
        with opener.open(request, timeout=20) as response:
            return json.load(response)

    token = forge("/users/reviewbot/tokens", {"name": "browser", "scopes": ["all"]})["sha1"]
    forge("/user/repos", {"name": "sample", "auto_init": True, "default_branch": "main"})
    auth = "Basic " + base64.b64encode(("author:" + git_password).encode()).decode()
    human = forge("/users/author/tokens", {"name": "human", "scopes": ["all"]})["sha1"]
    web_port, api_port = free_port(), free_port()
    while web_port == api_port:
        api_port = free_port()
    provider_port = free_port()
    while provider_port in (web_port, api_port):
        provider_port = free_port()
    # Only quick.spec.ts listens here, during its own tests on this disposable stack.
    provider = local + provider_port
    runtime = dict(PATH=os.environ["PATH"], HOME=os.environ["HOME"], **database,
        RH_TEST_SMS_URL=provider, RH_TEST_GITHUB_URL=provider,
        APP_PROFILE="demo", PUBLIC_BASE_URL=local + web_port, BIND_ADDR="127.0.0.1:" + api_port,
        HOOK_BASE_URL="http://host.docker.internal:" + api_port, DB_HOST="127.0.0.1", DB_PORT=pg_port,
        REDIS_HOST="127.0.0.1", REDIS_PORT=redis_port, REDIS_PASSWORD=redis_password,
        REDIS_KEY_PREFIX="rh:e2e", APP_MASTER_KEY=random_key(), SESSION_SECRET=random_key(),
        SMTP_HOST="127.0.0.1", SMTP_PORT=smtp, SMTP_FROM="reviewhub@example.test",
        REGISTRATION_MODE="open", MODEL_BASE_URL=local + model + "/v1", MODEL_API_KEY=random_key(),
        MODEL_NAME="demo", DEMO_GITEA_PORT=git_port, RUST_LOG="warn")
    docker("exec", pg, "sh", "-ec", "for n in $(seq 1 60); do pg_isready -h 127.0.0.1 -U rh && exit 0; sleep 1; done; exit 1")
    subprocess.run([binary, "migrate"], env=runtime, check=True)
    subprocess.run([binary, "init-admin", "admin@example.test"], input=admin_password+"\n",
                   text=True, env=runtime, check=True)
    run([binary, "api"], runtime)
    ready(local + api_port + "/health/ready")
    run([binary, "worker"], runtime)
    run(["node_modules/.bin/vite", "preview", "--host", "127.0.0.1", "--port", web_port, "--strictPort"],
        dict(os.environ, RH_API=local + api_port))
    ready(local + web_port)
    test_env = dict(os.environ, E2E_URL=local + web_port, E2E_MAIL=local + mail, E2E_QUICK=provider,
                    E2E_MODEL=runtime["MODEL_BASE_URL"],
                    E2E_GIT=git, E2E_TOKEN=token, E2E_HUMAN=human, E2E_GIT_PASSWORD=git_password, E2E_PASSWORD=admin_password)
    result = subprocess.run(["node_modules/.bin/playwright", "test", *sys.argv[1:]], env=test_env)
    sys.exit(result.returncode)
