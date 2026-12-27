"""Black-box tests. Every Git invocation targets disposable test data."""
import base64
import hashlib
import hmac
import http.client
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import queue
import secrets
import socket
import sqlite3
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import uuid

SCRIPTS = Path(__file__).resolve().parents[3] / "scripts"
REPO = "/repos/team/example"
HOOKS = REPO + "/hooks"


def isolated(root):
    return {"HOME": str(root), "PATH": os.environ["PATH"], "LC_ALL": "C",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_ATTR_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
            "GIT_AUTHOR_NAME": "Fixture", "GIT_AUTHOR_EMAIL": "test@example.invalid",
            "GIT_COMMITTER_NAME": "Fixture", "GIT_COMMITTER_EMAIL": "test@example.invalid"}


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Receiver(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        status = self.server.reply
        self.send_response(status)
        if status == 307:
            self.send_header("Location", self.server.url + "/wrong")
        self.end_headers()
        self.server.events.put((self.path, self.headers, raw))


class SmartHTTPS(BaseHTTPRequestHandler):
    """Disposable authenticated read-only loopback Git Smart HTTP endpoint."""

    def log_message(self, *args):
        pass

    def handle_git(self):
        path, _, query_string = self.path.partition("?")
        self.server.paths.append(path)
        if self.headers.get("Authorization") != self.server.auth:
            self.send_response(401)
            self.send_header("WWW-Authenticate", 'Basic realm="fixture"')
            self.end_headers()
            return
        if self.server.redirect:
            self.send_response(302)
            self.send_header("Location", "/wrong")
            self.end_headers()
            return
        if path not in ("/first.git/info/refs", "/first.git/git-upload-pack"):
            self.send_error(403)
            return
        root = self.server.root
        env = dict(isolated(root), GIT_PROJECT_ROOT=str(root), GIT_HTTP_EXPORT_ALL="1",
                   REQUEST_METHOD=self.command, PATH_INFO=path, QUERY_STRING=query_string,
                   CONTENT_TYPE=self.headers.get("Content-Type", ""),
                   CONTENT_LENGTH=self.headers.get("Content-Length", "0"))
        output = subprocess.check_output(
            ["git", "-c", "core.hooksPath=/dev/null", "http-backend"], env=env, cwd=root,
            input=self.rfile.read(int(env["CONTENT_LENGTH"])), timeout=10)
        headers, body = output.split(b"\r\n\r\n", 1)
        self.send_response(200)
        for header in headers.decode().splitlines():
            self.send_header(*header.split(": ", 1))
        self.end_headers()
        self.wfile.write(body)

    do_GET = do_POST = handle_git


class TestBridge(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.env = isolated(self.root)
        self.env["TMPDIR"] = str(self.root)
        self.receiver = HTTPServer(("127.0.0.1", 0), Receiver)
        self.receiver.url = "http://127.0.0.1:%d" % self.receiver.server_port
        self.receiver.reply = 202
        self.receiver.events = queue.Queue()
        threading.Thread(target=self.receiver.serve_forever, args=(0.05,), daemon=True).start()
        self.addCleanup(self.receiver.server_close)
        self.addCleanup(self.receiver.shutdown)
        self.addCleanup(self.stop)
        self.token = secrets.token_hex(32)
        self.secret = secrets.token_hex(32)
        self.callback = "/hooks/generic/" + str(uuid.uuid4())
        self.hook = {"type": "gitea", "active": True, "branch_filter": "*", "events": ["push"],
                     "config": {"url": self.receiver.url + self.callback, "secret": self.secret,
                                "content_type": "json", "http_method": "post"}}
        self.main = self.root / "first.git"
        self.other = self.root / "other.git"
        for directory, fmt in [(self.main, "sha1"), (self.other, "sha256")]:
            self.git("init", "--quiet", "--bare", "--template=", "--object-format=" + fmt,
                     "--initial-branch=main", directory=directory)
        self.sha = self.commit(b"initial\n")
        self.update(self.sha)
        self.port = free_port()
        self.config = dict(listen="127.0.0.1", port=self.port, poll_seconds=1, token=self.token,
                           callback_base=self.receiver.url, state_dir=str(self.root / "state"),
                           repositories=[dict(id=i, path="team/" + name, git_dir=str(directory),
                                              default_branch="main") for i, name, directory in
                                         [(1, "example", self.main), (2, "second", self.other)]])
        self.file = self.root / "bridge.json"
        self.file.write_text(json.dumps(self.config))
        self.file.chmod(0o600)
        self.command = [sys.executable, str(SCRIPTS / "git-bridge.py"), "--config", str(self.file)]

    def git(self, *args, data=b"", directory=None):
        return subprocess.check_output(["git", "--git-dir=" + str(directory or self.main),
                                        "-c", "core.hooksPath=/dev/null", *args],
                                       input=data, cwd=self.root, env=self.env).decode().strip()

    def commit(self, content, *parents, directory=None, filename="note.txt"):
        blob = self.git("hash-object", "-w", "--stdin", data=content, directory=directory)
        tree = self.git("mktree", data=f"100644 blob {blob}\t{filename}\n".encode(), directory=directory)
        return self.git("commit-tree", tree, *[x for p in parents for x in ("-p", p)],
                        "-m", "test", directory=directory)

    def update(self, sha, branch="main", directory=None):
        self.git("update-ref", "refs/heads/" + branch, sha, directory=directory)

    def start(self):
        self.child = subprocess.Popen(self.command, env=self.env, cwd=self.root)
        for _ in range(150):
            self.assertIsNone(self.child.poll())
            try:
                self.api("/version")
                return
            except OSError:
                time.sleep(0.04)
        self.fail("bridge not ready")

    def stop(self):
        if getattr(self, "child", None) and self.child.poll() is None:
            self.child.terminate()
            self.child.wait(timeout=5)

    def api(self, path, method="GET", body=None, status=200, token=None):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=8)
        try:
            connection.request(method, "/api/v1" + path, json.dumps(body) if body is not None else None,
                               {"Authorization": "token " + (self.token if token is None else token),
                                "Content-Type": "application/json"})
            response = connection.getresponse()
            raw = response.read()
            if status is None:
                self.assertTrue(400 <= response.status < 500, (path, response.status))
            else:
                self.assertEqual(status, response.status, (path, raw[:128]))
            if raw and response.headers.get_content_type() == "application/json":
                return json.loads(raw)
            return raw
        finally:
            connection.close()

    def event(self, before, after, branch="main", secret=None, repo=1):
        path, headers, body = self.receiver.events.get(timeout=8)
        self.assertEqual(path, self.callback)
        self.assertEqual(headers["X-Gitea-Event"], "push")
        self.assertNotIn("Authorization", headers)
        self.assertEqual(headers["X-Gitea-Signature"],
                         hmac.new((secret or self.secret).encode(), body, hashlib.sha256).hexdigest())
        self.assertEqual(json.loads(body), {"repository": {"id": repo}, "sender": {"id": 1},
                                           "before": before, "after": after, "ref": "refs/heads/" + branch})
        return str(uuid.UUID(headers["X-Gitea-Delivery"])), body

    def quiet(self, seconds=1.25):
        with self.assertRaises(queue.Empty):
            self.receiver.events.get(timeout=seconds)

    def test_config(self):
        self.file.chmod(0o644)
        result = subprocess.run(self.command, env=self.env, capture_output=True, timeout=5)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn(self.token.encode(), result.stderr)
        self.assertFalse((self.root / "state").exists())
        self.file.chmod(0o600)
        for change in ({"token": "short"}, {"callback_base": "http://example.invalid"},
                       {"callback_base": "https://user@host"}, {"callback_base": "https://host?q"},
                       {"state_dir": str(self.main / "state")}):
            self.file.write_text(json.dumps(self.config | change))
            result = subprocess.run(self.command, env=self.env, capture_output=True, timeout=5)
            self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.main / "state").exists())

    def test_https_mirror_to_signed_delivery(self):
        auth = self.root / "auth"
        auth.mkdir(mode=0o700)
        password = secrets.token_hex(32)
        (auth / "username").write_text("fixture\n")
        (auth / "password").write_text(password + "\n")
        (auth / "password").chmod(0o600)
        cert = auth / "ca.pem"
        key = auth / "tls.key"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-days", "1", "-subj", "/CN=127.0.0.1", "-addext",
                        "subjectAltName=IP:127.0.0.1", "-out", str(cert), "-keyout", str(key)],
                       env=self.env, cwd=self.root, check=True, capture_output=True, timeout=15)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        source = HTTPServer(("127.0.0.1", 0), SmartHTTPS)
        source.socket = context.wrap_socket(source.socket, server_side=True)
        source.auth = "Basic " + base64.b64encode(("fixture:" + password).encode()).decode()
        source.root = self.root
        source.paths = []
        source.redirect = False
        threading.Thread(target=source.serve_forever, args=(0.05,), daemon=True).start()
        self.addCleanup(source.server_close)
        self.addCleanup(source.shutdown)
        mirror = self.root / "mirror.git"
        url = f"https://127.0.0.1:{source.server_port}/first.git"

        def sync(remote=url, success=True):
            result = subprocess.run([str(SCRIPTS / "git-mirror-sync.sh"), remote, str(mirror),
                                     "sha1", str(auth)], env=self.env, cwd=self.root,
                                    timeout=15, capture_output=True)
            self.assertNotIn(password.encode(), result.stderr + result.stdout)
            self.assertEqual(result.returncode == 0, success, result.stderr)

        for bad in (url.replace("https://", "http://"), url.replace("//", "//user@"),
                    "file://" + str(self.main), "ssh://host/path", url + "?token=bad"):
            sync(bad, success=False)
        self.assertFalse(mirror.exists())
        source.redirect = True
        sync(success=False)
        self.assertFalse(mirror.exists())
        source.redirect = False
        sync()
        self.assertEqual(self.git("rev-parse", "main", directory=mirror), self.sha)
        self.assertNotIn(password, (mirror / "config").read_text())
        self.config["repositories"][0]["git_dir"] = str(mirror)
        self.file.write_text(json.dumps(self.config))
        self.start()
        self.api(HOOKS, "POST", self.hook, 201)
        tip = self.commit(b"HTTPS\n", self.sha)
        self.update(tip, "topic")
        sync()
        self.event("0" * 40, tip, "topic")
        self.assertIn(b"+HTTPS", self.api(REPO + "/git/commits/" + tip + ".diff"))
        self.update(self.sha, "topic")
        sync()
        self.event(tip, self.sha, "topic")
        self.git("update-ref", "-d", "refs/heads/topic")
        sync()
        self.event(self.sha, "0" * 40, "topic")
        source.redirect = True
        sync(success=False)
        self.assertNotIn("/wrong", source.paths)
        sync(url + ".different", success=False)

    def test_limits_and_scope(self):
        self.start()
        self.api("/version", token="wrong", status=401)
        self.assertEqual(self.api("/version"), {"protocol": "reviewhub-git-bridge/1",
                                                "version": "reviewhub-git-bridge/1"})
        self.assertEqual(self.api("/user"), {"id": 1, "login": "reviewhub-bridge"})
        self.assertEqual(len(self.api("/user/repos")), 2)
        self.assertEqual(self.api("/user/repos?page=2&limit=1"), [self.api("/repositories/2")])
        self.assertEqual(self.api("/user/repos?page=3&limit=1"), [])
        repo = self.api("/repositories/1")
        self.assertEqual(repo["permissions"], {"admin": True, "push": False})
        self.assertFalse(repo["has_pull_requests"])
        for path in ("/repositories/0", "/user/repos?limit=0", "/user/repos?page=1&page=2",
                     "/repos/team%2Fexample/hooks", REPO + "/pulls", REPO + "/fetch",
                     REPO + "/git/commits/HEAD", REPO + "/git/commits/" + self.sha[:8],
                     REPO + "/commits?sha=--all", REPO + "/commits?sha=" + self.sha + "&not=HEAD",
                     REPO + "/git/commits/" + "f" * 40, "/repos/team/../hooks"):
            self.api(path, status=None)
        for url in (self.receiver.url + "/hooks/gitea/" + str(uuid.uuid4()),
                    self.receiver.url + "/hooks/generic/abc", self.receiver.url + self.callback + "?x",
                    "https://example.invalid" + self.callback):
            self.api(HOOKS, "POST", self.hook | {"config": {"url": url, "secret": self.secret}}, 400)
        for extra in ({"events": ["push", "pull_request"]}, {"git_dir": str(self.other)},
                      {"config": self.hook["config"] | {"token": "bad"}}, {"active": 1}):
            self.api(HOOKS, "POST", self.hook | extra, 400)
        self.api(HOOKS, "POST", {"body": "z" * 16384}, 413)
        self.assertEqual(self.api(HOOKS), [])

    def test_history_diff_and_merge(self):
        self.start()
        root = self.sha
        left = self.commit(b"left\n", root)
        right = self.commit(b"right\n", root)
        head = self.commit(b"merge\n", left, right)
        path = REPO + "/commits?sha=" + head + "&stat=false&verification=false&files=false"
        rows = self.api(path)
        self.assertEqual([row["sha"] for row in rows],
                         self.git("rev-list", "--topo-order", head).splitlines())
        self.assertEqual(self.api(path + "&page=2&limit=2"), rows[2:])
        self.assertEqual(self.api(path + "&page=3&limit=2"), [])
        self.assertEqual(self.api(path + "&not=" + left), [{"sha": head}, {"sha": right}])
        self.assertEqual(self.api(REPO + "/commits?sha=" + root + "&not=" + head), [])
        prefix = REPO + "/git/commits/"
        self.assertEqual(self.api(prefix + root + "?files=false"), {"sha": root})
        diff = self.api(prefix + root + ".diff")
        self.assertTrue(diff.startswith(b"diff --git a/note.txt b/note.txt\n"))
        self.assertIn(b"+initial\n", diff)
        self.assertIn(b"-left\n+merge\n", self.api(prefix + head + ".diff"))
        self.api(prefix + self.git("rev-parse", head + "^{tree}"), status=None)

    def test_reject_incomplete_diff(self):
        self.start()
        for data, status in [(b"a\0b", 422), (b"0\n" * 8000 + b"\x00", 422), (b"\xff\n", 422),
                             (b"initial\n", 422), (b"version https://git-lfs.github.com/spec/v1\n", 422),
                             (b"X" * 262144, 413), (b"0" * (8 * 1024 * 1024), 413)]:
            sha = self.commit(data, self.sha)
            self.api(REPO + "/git/commits/" + sha + ".diff", status=status)
        (self.main / "shallow").write_text(self.sha + "\n")
        self.api(REPO + "/commits?sha=" + self.sha, status=422)

    def test_graph_bound_and_gitlink(self):
        history = b"".join(
            f"commit refs/heads/long\ncommitter Test <test@example.invalid> {1700000000+i} +0000\ndata 2\nx\n\n".encode()
            for i in range(1501))
        self.git("fast-import", "--quiet", data=history)
        tip = self.git("rev-parse", "long")
        self.start()
        self.api(REPO + "/commits?sha=" + tip + "&limit=1", status=413)
        parent = self.git("rev-parse", "long~1")
        self.assertEqual(self.api(REPO + "/commits?sha=" + parent + "&page=51&limit=30"), [])
        tree = self.git("mktree", data=f"160000 commit {self.sha}\tmodule\n".encode())
        link = self.git("commit-tree", tree, "-m", "submodule")
        self.api(REPO + "/git/commits/" + link + ".diff", status=422)

    def test_ref_failure_does_not_advance_baseline(self):
        self.start()
        self.api(HOOKS, "POST", self.hook, 201)
        partial = self.main / "shallow"
        partial.write_text(self.sha + "\n")
        new = self.commit(b"recovered\n", self.sha)
        self.update(new)
        self.quiet()
        partial.unlink()
        self.event(self.sha, new)

    def test_ignore_local_drivers_and_replacements(self):
        # Unusable names only. No fixture creates or executes a repository script.
        self.git("config", "diff.external", "/does-not-exist")
        self.git("config", "diff.unusable.textconv", "/does-not-exist")
        self.git("config", "core.hooksPath", "/does-not-exist")
        (self.main / "info").mkdir(exist_ok=True)
        (self.main / "info/attributes").write_text("* diff=unusable\n")
        self.git("update-ref", "refs/replace/" + self.sha, self.commit(b"wrong\n"))
        self.start()
        patch = self.api(REPO + "/git/commits/" + self.sha + ".diff")
        self.assertIn(b"+initial\n", patch)
        self.assertNotIn(b"wrong", patch)

    def test_sha256(self):
        self.start()
        prefix = "/repos/team/second"
        self.api(prefix + "/hooks", "POST", self.hook, 201)
        root = self.commit(b"sha256\n", directory=self.other)
        self.assertEqual(len(root), 64)
        self.update(root, directory=self.other)
        self.event("0" * 64, root, repo=2)
        self.assertEqual(self.api(prefix + "/commits?sha=" + root), [{"sha": root}])
        self.assertIn(b"+sha256", self.api(prefix + "/git/commits/" + root + ".diff"))
        self.api(prefix + "/git/commits/" + root[:40], status=None)
        self.api(REPO + "/git/commits/" + root, status=None)

    def test_subscription_lifecycle(self):
        self.start()
        created = self.api(HOOKS, "POST", self.hook, 201)
        path = HOOKS + "/" + str(created["id"])
        self.assertEqual(created, self.api(HOOKS, "POST", self.hook, 201))
        self.assertEqual(self.api(HOOKS), [created])
        self.assertNotIn("secret", json.dumps(created))
        self.assertEqual(self.api(HOOKS + "?page=2&limit=1"), [])
        self.api(path.replace("example", "second"), "PATCH", {"active": False}, 404)
        self.api(path + "/tests", "POST", status=202)
        test, _ = self.event(self.sha, self.sha)
        first = self.commit(b"one\n", self.sha)
        self.update(first)
        changed, _ = self.event(self.sha, first)
        self.assertNotEqual(test, changed)
        self.update(first, "feature/china")
        self.event("0" * 40, first, "feature/china")
        self.update(self.sha, "feature/china")
        self.event(first, self.sha, "feature/china")
        self.git("update-ref", "-d", "refs/heads/feature/china")
        self.event(self.sha, "0" * 40, "feature/china")
        self.api(path, "PATCH", {"active": False})
        self.api(path + "/tests", "POST", status=409)
        self.update(self.sha)
        self.quiet()
        new_secret = secrets.token_hex(32)
        self.api(path, "PATCH", {"active": True, "config": {"secret": new_secret}})
        self.git("update-ref", "refs/tags/ignored", self.sha)
        self.quiet()
        self.update(first)
        self.event(self.sha, first, secret=new_secret)
        self.api(path, "DELETE", status=204)
        self.api(path, "DELETE", status=204)
        self.update(self.sha)
        self.quiet()
        self.assertEqual(self.api(HOOKS), [])

    def test_retry_and_restart(self):
        self.start()
        self.api(HOOKS, "POST", self.hook, 201)
        self.receiver.reply = 307
        first = self.commit(b"first\n", self.sha)
        self.update(first)
        delivery = self.event(self.sha, first)
        self.quiet(0.25)
        self.stop()
        second = self.commit(b"second\n", first)
        self.update(second)
        self.receiver.reply = 202
        self.start()
        self.assertEqual(delivery, self.event(self.sha, first))
        self.event(first, second)
        # Wait for the sender to commit the acknowledgement. A crash before
        # that point can legitimately replay the same delivery ID.
        db = sqlite3.connect(self.root / "state/bridge.sqlite")
        try:
            for _ in range(100):
                if not db.execute("SELECT count(*) FROM pending").fetchone()[0]:
                    break
                time.sleep(0.02)
            else:
                self.fail("acknowledgement not persisted")
        finally:
            db.close()
        self.stop()
        self.start()
        self.quiet()


if __name__ == "__main__":
    unittest.main()
