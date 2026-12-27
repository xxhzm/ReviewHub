#!/usr/bin/env python3
"""Exercise a temporary Gogs 0.13.3 with no input credentials or existing repositories."""
import argparse
import base64
import contextlib
import getpass
import hashlib
import hmac
import http.client
import http.server
import io
import json
import os
import platform
import re
import secrets
import signal
import socket
import subprocess
import tempfile
import threading
import time
import urllib.request
import zipfile
from pathlib import Path

HOST = "127.0.0.1"
ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "backend/target/debug/reviewhub"
REPO = "rhfixture/sample"
RP = "/repos/" + REPO
SUMMARY = "Gogs 联调固定响应，未运行真实评审"
# SHA-256 from the release assets published by gogs/gogs.
DIGESTS = {
    "darwin_arm64": "23804e5e246f054f53c2dce1d735f73710d348adc91cd461631a922351097cea",
    "darwin_amd64": "98e5728e9a18aeef1d182492a3cba9d78d7a17df5d7c54a34db93082970f2fb1",
    "linux_amd64": "cb146291e29bbf1e7a8dc13e71a23eb47b5ec55eec44680e8bd8777aa0bdaeb4",
}


def check(condition, label):
    if not condition:
        raise RuntimeError(label)


def wait(label, test):
    for _ in range(240):
        if result := test():
            return result
        time.sleep(0.25)
    raise RuntimeError(f"Timeout waiting for {label}")


def unused_port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


def run(*args, cwd=None, env=None, data=None):
    result = subprocess.run(args, cwd=cwd, env=env, input=data, text=True, capture_output=True, timeout=60)
    check(result.returncode == 0, f"{Path(args[0]).name} failed ({result.returncode}), output suppressed")
    return result.stdout.strip()


@contextlib.contextmanager
def process(*args, cwd, env):
    child = subprocess.Popen(args, cwd=cwd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        yield child
    finally:
        child.terminate()
        try:
            child.wait(timeout=20)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()


def ready(child, port):
    check(child.poll() is None, "server exited during startup")
    try:
        with socket.create_connection((HOST, port), timeout=1):
            return True
    except OSError:
        return False


class Client:
    def __init__(self, port):
        self.url = f"http://{HOST}:{port}"
        self.port = port
        self.headers = {"Content-Type": "application/json"}

    def api(self, path, data=None, method=None, expected=200):
        method = method or ("POST" if data is not None else "GET")
        body = None if data is None else json.dumps(data).encode()
        with contextlib.closing(http.client.HTTPConnection(HOST, self.port, timeout=15)) as conn:
            conn.request(method, "/api/v1" + path, body, self.headers)
            res = conn.getresponse()
            check(res.status == expected, f"{method} {path} returned HTTP {res.status}")
            if cookie := res.getheader("Set-Cookie"):
                self.headers["Cookie"] = cookie.split(";")[0]
            if expected in [200, 201]:
                return json.load(res)


def install_binary(d, archive):
    arch = platform.machine().replace("x86_64", "amd64")
    target = platform.system().lower() + "_" + arch
    check(target in DIGESTS, "Supported hosts: macOS arm64/amd64 and Linux amd64")
    if archive:
        data = archive.read_bytes()
    else:
        url = f"https://github.com/gogs/gogs/releases/download/v0.13.3/gogs_0.13.3_{target}.zip"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(url, timeout=90) as response:
            data = response.read(64 * 1024 * 1024)
    check(hashlib.sha256(data).hexdigest() == DIGESTS[target], "Gogs release digest mismatch")
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        (d / "gogs").write_bytes(z.read("gogs/gogs"))
    (d / "gogs").chmod(0o700)


class Gogs(Client):
    def __init__(self, stack, d):
        super().__init__(unused_port())
        self.d = d
        self.env = dict(HOME=str(d), USER=getpass.getuser(), PATH=os.environ["PATH"],
                        GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0")
        conf = d / "custom/conf/app.ini"
        conf.parent.mkdir(parents=True)
        conf.write_text(f"""RUN_USER = {getpass.getuser()}
RUN_MODE = prod
[database]
TYPE = sqlite3
PATH = {d}/gogs.db
[server]
OFFLINE_MODE = true
DISABLE_SSH = true
HTTP_ADDR = {HOST}
HTTP_PORT = {self.port}
EXTERNAL_URL = {self.url}/
LOCAL_ROOT_URL = {self.url}/
[repository]
ROOT = {d}/repos
[security]
INSTALL_LOCK = true
SECRET_KEY = {secrets.token_hex(32)}
LOCAL_NETWORK_ALLOWLIST = {HOST}
[service]
DISABLE_REGISTRATION = true
[picture]
DISABLE_GRAVATAR = true
""")
        check(run("./gogs", "--version", cwd=d, env=self.env) == "Gogs version 0.13.3", "Unexpected Gogs version")
        server = stack.enter_context(process("./gogs", "web", cwd=d, env=self.env))
        wait("Gogs", lambda: ready(server, self.port))
        password = secrets.token_hex(24)
        run("./gogs", "admin", "create-user", "--name", "rhfixture", "--password", password,
            "--email", "rhfixture@example.test", cwd=d, env=self.env)
        basic = "Basic " + base64.b64encode(f"rhfixture:{password}".encode()).decode()
        self.headers["Authorization"] = basic
        self.token = self.api("/users/rhfixture/tokens", {"name": "fixture"}, expected=201)["sha1"]
        self.headers["Authorization"] = "token " + self.token
        self.repo = self.api("/user/repos", dict(name="sample", private=True), expected=201)
        self.env.update(GIT_CONFIG_COUNT="2", GIT_CONFIG_KEY_0="http.extraHeader",
                        GIT_CONFIG_VALUE_0="Authorization: " + basic,
                        GIT_CONFIG_KEY_1="http.followRedirects", GIT_CONFIG_VALUE_1="false")
        self.work = d / "work"
        self.work.mkdir()
        self.git("init", "-b", "master")

    def grant_read_only(self):
        password = secrets.token_hex(24)
        run("./gogs", "admin", "create-user", "--name", "rhreader", "--password", password,
            "--email", "rhreader@example.test", cwd=self.d, env=self.env)
        self.api(RP + "/collaborators/rhreader", dict(permission="read"), method="PUT", expected=204)
        reader = Client(self.port)
        reader.headers["Authorization"] = "Basic " + base64.b64encode(f"rhreader:{password}".encode()).decode()
        token = reader.api("/users/rhreader/tokens", {"name": "fixture"}, expected=201)["sha1"]
        reader.headers["Authorization"] = "token " + token
        check(not reader.api(RP)["permissions"]["admin"], "unexpected collaborator rights")
        return token

    def git(self, *args):
        return run("git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Test",
                   "-c", "user.email=rhfixture@example.test", *args, cwd=self.work, env=self.env)

    def commit(self, n):
        folder = self.work / "src"
        folder.mkdir(exist_ok=True)
        (folder / "text.txt").write_text(f"row {n}\n")
        if n == 0:
            (folder / "remove.txt").write_text("delete me")
        if n == 1:
            (folder / "remove.txt").unlink()
            (folder / "text.txt").chmod(0o755)
        self.git("add", ".")
        self.git("commit", "-m", f"fixture {n}")
        return self.git("rev-parse", "HEAD")

    def push(self, branch):
        self.git("push", self.url + "/" + REPO + ".git", "HEAD:refs/heads/" + branch)


class Receiver(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        size = int(self.headers["Content-Length"])
        check(0 < size <= 1024 * 1024, "unexpected request size")
        body = self.rfile.read(size)
        self.server.received.append((self.headers, body))
        if self.path == "/v1/chat/completions":
            request = json.loads(json.loads(body)["messages"][-1]["content"])
            self.server.diffs[request["sha"]] = request["diff"]
            result = dict(decision="PASS", summary=SUMMARY, recommendations=[],
                          evidence=[dict(source="demo", entry=request["sha"])])
            reply = dict(choices=[dict(message=dict(content=json.dumps(result)))],
                         usage=dict(prompt_tokens=0, completion_tokens=0, total_tokens=0))
            raw = json.dumps(reply).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
        else:
            self.send_response(204)
            self.end_headers()


def probe(g, receiver):
    user = g.api("/user")
    g.api("/version", expected=404)
    g.api(f"/repositories/{g.repo['id']}", expected=404)
    meta = g.api(RP)
    check(user["login"] == "rhfixture" and meta["permissions"]["admin"] and
          meta["id"] == g.api("/user/repos?page=2&limit=1")[0]["id"], "Gogs repository contract")
    secret = secrets.token_hex(32)
    payload = dict(type="gogs", active=True, events=["push"], config=dict(
        content_type="json", url=f"http://{HOST}:{receiver.server_port}/probe", secret=secret))
    hooks = RP + "/hooks"
    hook = g.api(hooks, payload, expected=201)
    path = hooks + "/" + str(hook["id"])
    check(g.api(hooks + "?page=2&limit=1")[0]["id"] == hook["id"]
          and "secret" not in hook["config"], "Gogs hook list or secret handling")
    g.api(path, expected=404)
    g.api(path + "/tests", {}, expected=404)
    g.api(path, dict(active=True, config=dict(secret=secrets.token_hex(32)), events=["push"]), "PATCH")
    sha = g.commit(0)
    g.push("probe")
    headers, body = wait("test push", lambda: receiver.received)[0]
    event = json.loads(body)
    check(headers.get("X-Gogs-Event") == "push" and headers.get("X-Gogs-Delivery") and
          hmac.compare_digest(headers["X-Gogs-Signature"], hmac.digest(secret.encode(), body, "sha256").hex())
          and event["repository"]["id"] == meta["id"] and event["sender"]["id"] == user["id"]
          and event["before"] == "0" * 40 and event["after"] == sha and event["ref"] == "refs/heads/probe",
          "Gogs push payload or signature mismatch after PATCH")
    g.api(path, method="DELETE", expected=204)
    check(not g.api(hooks), "probe hook still present")
    check(g.api(RP + "/commits/" + sha)["parents"] == [], "root commit contract")
    print("Gogs 0.13.3 private repository, hooks CRUD, PATCH retained secret, signed Push OK", flush=True)
    return sha


def docker(*args, env=None):
    return run("docker", *args, env=dict(HOME=os.environ["HOME"], PATH=os.environ["PATH"], **(env or {})))


def database(stack, image, port, env, *cmd):
    lock = re.search("image: (" + re.escape(image) + "@sha256:[a-f0-9]{64})", (ROOT / "compose.yaml").read_text())
    check(lock, f"No pinned image for {image}")
    flags = [arg for name in env for arg in ("-e", name)]
    cid = docker("run", "--rm", "-d", "-p", f"{HOST}::{port}", *flags, lock[1], *cmd, env=env)
    stack.callback(docker, "stop", "-t", "4", cid)
    return cid, docker("port", cid, str(port)).split(":")[-1]


def reviewhub(stack, d, receiver):
    check(docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}").startswith("unix://"),
          "A local Docker socket is required")
    pg = dict(POSTGRES_USER="rh", POSTGRES_DB="gogsverify", POSTGRES_PASSWORD=secrets.token_hex(24))
    redis = dict(REDIS_PASSWORD=secrets.token_hex(24))
    cid, pg_port = database(stack, "postgres:16-alpine", 5432, pg)
    _, redis_port = database(stack, "redis:7.2-alpine", 6379, redis, "sh", "-ec",
                             'umask 077; printf "requirepass %s\\n" "$REDIS_PASSWORD" >/tmp/redis.conf; '
                             'exec redis-server /tmp/redis.conf --maxmemory-policy noeviction')
    wait("database", lambda: "accepting connections" in docker(
        "exec", cid, "sh", "-c", "pg_isready -h 127.0.0.1 -U rh -d gogsverify || true"))
    hub = Client(unused_port())
    env = dict(**pg, **redis, DB_HOST=HOST, DB_PORT=pg_port, REDIS_HOST=HOST, REDIS_PORT=redis_port,
               REDIS_KEY_PREFIX="gogs_" + secrets.token_hex(8), APP_MASTER_KEY=secrets.token_hex(32),
               SESSION_SECRET=secrets.token_hex(32), APP_PROFILE="demo", PUBLIC_BASE_URL=hub.url,
               BIND_ADDR=f"{HOST}:{hub.port}", MODEL_NAME="gogs-demo",
               MODEL_BASE_URL=f"http://{HOST}:{receiver.server_port}/v1")
    email = "owner@example.test"
    password = secrets.token_hex(24)
    run(BIN, "migrate", cwd=d, env=env)
    check(docker("exec", cid, "psql", "-XAt", "-U", "rh", "-d", "gogsverify", "-c",
                 "SELECT count(*) FROM _sqlx_migrations WHERE version=6 AND success") == "1", "Migration 0006 missing")
    run(BIN, "init-admin", email, cwd=d, env=env, data=password + "\n")
    docker("exec", cid, "psql", "-XAt", "-U", "rh", "-d", "gogsverify", "-c",
           "UPDATE users SET is_admin=false WHERE email='owner@example.test'")
    api = stack.enter_context(process(BIN, "api", env=env, cwd=d))
    wait("ReviewHub", lambda: ready(api, hub.port))
    stack.enter_context(process(BIN, "worker", env=env, cwd=d))
    hub.api("/auth/login", dict(email=email, password=password))
    return hub


def bind(hub, g):
    caps = next(p for p in hub.api("/git-providers")["items"] if p["provider"] == "gogs")
    check(caps["enabled"] and not any(caps[k] for k in ["strict", "oauth", "personal",
                                                       "pull_requests", "remote_status"]), "Gogs capabilities")
    limited_space = hub.api("/spaces", dict(name="Gogs reader"))["id"]
    limited = hub.api("/git-instances", dict(provider="gogs", base_url=g.url, token=g.grant_read_only(),
                                              space_id=limited_space))["id"]
    denied = hub.api("/repos/preflight", dict(instance_id=limited, mode="team", external_id=str(g.repo["id"])))
    check(not denied["ready"] and not denied["permissions"]["hooks"], "read-only preflight accepted")
    print("Read-only collaborator cannot install hooks", flush=True)
    sid = hub.api("/spaces", dict(name="Gogs isolation"))["id"]
    iid = hub.api("/git-instances", dict(provider="gogs", base_url=g.url, token=g.token, space_id=sid))["id"]
    choices = hub.api(f"/git-instances/{iid}/repos")["items"]
    check(len(choices) == 1 and choices[0]["path"] == REPO and
          choices[0]["external_id"] == str(g.repo["id"]), "repository selection")
    selection = dict(instance_id=iid, external_id=choices[0]["external_id"], mode="team")
    hub.api("/repos/preflight", dict(selection, mode="personal"), expected=400)
    status = hub.api("/repos/preflight", selection)
    check(status["ready"] and status["permissions"]["hooks"] and not status["protection"]["strict"],
          "Gogs team preflight")
    repo = hub.api("/repos", selection)
    check(repo["status"] == "active" and not repo["strict"], "repository activation")
    base = "/repos/" + repo["id"]
    hook = hub.api(base + "/hook/ensure", {})
    remote = g.api(RP + "/hooks")
    check(len(remote) == 1 and remote[0]["type"] == "gogs" and remote[0]["active"] and
          remote[0]["events"] == ["push"] and remote[0]["id"] == hook["remote_id"]
          and remote[0]["config"]["url"] == hook["endpoint"]
          and hook["endpoint"].startswith(hub.url + "/hooks/gogs/"), "remote hook readback")
    hub.api(base + "/hook/test", {}, expected=400)
    agent = next(a["latest_version_id"] for a in hub.api("/agents?space_id=" + sid)["items"]
                 if a["builtin"] == "quality" and a["active"])
    config = dict(commit_mode="each", exceptions=False, approvers=[], branches=[],
                  bindings=[dict(agent_version_id=agent, commit="hint", pr="off", premerge="off")])
    hub.api(base + "/policies", dict(version=0, config=config), "PUT")
    print("ReviewHub team selection, preflight, single push hook, strict=false OK", flush=True)
    return base


def reports(hub, base, count, pushes):
    events = hub.api(base + "/deliveries")["items"]
    check(all(d["verified"] and d["accepted"] and d["kind"] == "push" and d["job_status"] != "dead"
              for d in events), "unexpected delivery")
    if len(events) < pushes or any(d["job_status"] != "done" for d in events):
        return False
    check(len(events) == pushes and hub.api(base + "/hook")["verified_at"], "signed delivery count")
    rows = hub.api(base + "/runs?page_size=100")["items"]
    if len(rows) < count or any(row["gate"] == "PENDING" or row["status"] == "PENDING" for row in rows):
        return False
    check(len(rows) == count and all(row["stage"] == "commit" and row["status"] == "DONE" and
          row["delivery_id"] in {d["id"] for d in events} for row in rows),
          "unexpected local reports")
    logs = hub.api(base + "/writebacks?page_size=100")["items"]
    if len(logs) < 2 * count or any(w["status"] == "PENDING" for w in logs):
        return False
    check(len(logs) == 2 * count and all(w["status"] == "LOCAL_ONLY" and w["remote_id"] is None and
          not w["attempts"] for w in logs), "unexpected remote attempt or writeback status")
    for row in rows:
        check(sorted(w["purpose"] for w in logs if w["snapshot_id"] == row["snapshot_id"])
              == ["pending", "summary"], "missing local writebacks")
    return {row["sha"]: row for row in rows}


def exercise(hub, g, receiver, root):
    base = bind(hub, g)
    shas = [root, g.commit(1)]
    g.push("master")
    rows = wait("first Push and reports", lambda: reports(hub, base, 2, 1))
    check(set(rows) == set(shas) and "+row 0\n" in receiver.diffs.get(root, "")
          and "new file mode 100644" in receiver.diffs[root], "root diff missing")
    diff = receiver.diffs.get(shas[1], "")
    check(all(s in diff for s in ["deleted file mode 100644", "-delete me", "\\ No newline at end of file",
          "old mode 100644\nnew mode 100755", "+++ b/src/text.txt", "-row 0\n+row 1\n"]), "parent diff mismatch")
    print("Verified real branch Push, root and parent diffs, nested file deletion and executable mode", flush=True)
    # A Gogs PATCH cannot rotate a secret. Retaining the old hook on detach
    # must trigger delete/recreate on rebind, followed by a new signed push.
    old = hub.api(base + "/hook")
    detached = hub.api(base, dict(version=old["version"], status="detached", confirm=True), "PATCH")
    hub.api(base, dict(version=detached["version"], status="pending", confirm=True), "PATCH")
    new = hub.api(base + "/hook/ensure", {})
    check(new["remote_id"] != old["remote_id"] and not new["verified_at"]
          and len(g.api(RP + "/hooks")) == 1, "Gogs rebind must replace the old hook")
    shas.extend(g.commit(n) for n in range(2, 27))
    g.push("master")
    rows = wait("25-commit Push", lambda: reports(hub, base, len(shas), 2))
    check(set(rows) == set(shas) and set(receiver.diffs) == set(shas), "incomplete SHA coverage")
    for n, sha in enumerate(shas):
        check(rows[sha]["input_digest"] and rows[sha]["decision"] == "PASS" and rows[sha]["summary"] == SUMMARY and
              rows[sha]["gate"] == "ALLOWED" and f"+row {n}\n" in receiver.diffs[sha], "demo evidence mismatch")
    print("Verified rebind, 25-commit Push, 27 local demo reports and 54 LOCAL_ONLY records with zero attempts",
          flush=True)

    # Diverge from the second commit and force-update *this fresh local* repository.
    g.git("switch", "--detach", shas[1])
    forced = g.commit(27)
    g.git("push", "--force", g.url + "/" + REPO + ".git", "HEAD:refs/heads/master")
    rows = wait("force push", lambda: reports(hub, base, 28, 3))
    check(set(rows) == set(shas + [forced]) and "-row 1\n+row 27\n" in receiver.diffs.get(forced, ""),
          "force-push coverage")

    g.git("switch", "-c", "side")
    (g.work / "side.txt").write_text("side\n")
    g.git("add", "side.txt")
    g.git("commit", "-m", "side")
    side = g.git("rev-parse", "HEAD")
    g.git("switch", "--detach", forced)
    direct = g.commit(28)
    g.git("merge", "--no-ff", "-m", "merge side", "side")
    merge = g.git("rev-parse", "HEAD")
    g.push("master")
    rows = wait("merge push", lambda: reports(hub, base, 31, 4))
    check(set(rows) == set(shas + [forced, side, direct, merge]) and
          "+side\n" in receiver.diffs.get(merge, "") and "row 28" not in receiver.diffs[merge],
          "merge parent coverage")
    print("Verified divergent force push, merge graph and first-parent patch", flush=True)

    # An incomplete archive and a binary blob must never be sent as text.
    (g.work / "binary").write_bytes(b"a\x00b")
    binary = g.commit(29)
    g.push("master")
    wait("binary report", lambda: reports(hub, base, 32, 5))
    g.git("switch", "--detach", merge)
    (g.work / ".gitattributes").write_text("src/text.txt export-ignore\n")
    omitted = g.commit(30)
    g.git("push", "--force", g.url + "/" + REPO + ".git", "HEAD:refs/heads/master")
    rows = wait("missing diff reports", lambda: reports(hub, base, 33, 6))
    for sha in (binary, omitted):
        check(rows[sha]["decision"] in {"ERROR", "REVIEW"} and not rows[sha]["usage"]["attempts"]
              and sha not in receiver.diffs, "incomplete patch sent to model")
    print("Rejected binary and export-ignore cases before model invocation", flush=True)

    g.git("switch", "--detach", merge)
    g.git("rm", "-r", "src", "side.txt")
    g.git("commit", "-m", "delete all")
    empty = g.git("rev-parse", "HEAD")
    restored = g.commit(31)
    (g.work / "src/text.txt").chmod(0o755)
    g.git("add", "src/text.txt")
    g.git("commit", "-m", "mode only")
    mode = g.git("rev-parse", "HEAD")
    (g.work / "link").symlink_to("src/text.txt")
    g.git("add", "link")
    g.git("commit", "-m", "symbolic link")
    link = g.git("rev-parse", "HEAD")
    g.git("push", "--force", g.url + "/" + REPO + ".git", "HEAD:refs/heads/master")
    rows = wait("file mode reports", lambda: reports(hub, base, 37, 7))
    check(receiver.diffs.get(empty, "").count("deleted file mode") == 2 and
          "new file mode 100644" in receiver.diffs.get(restored, "") and
          "old mode 100644\nnew mode 100755" in receiver.diffs.get(mode, ""), "empty tree or mode-only patch")
    check(rows[link]["decision"] in {"ERROR", "REVIEW"} and link not in receiver.diffs,
          "symbolic link sent as an ordinary file")
    check(len(receiver.diffs) == 34, "unexpected number of model inputs")
    print("Verified empty tree and mode-only changes, rejected symlink. 37 reports and 74 LOCAL_ONLY records",
          flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, help="Local official ZIP, must match pinned SHA-256")
    parser.add_argument("--protocol-only", action="store_true", help="Skip ReviewHub and Docker")
    args = parser.parse_args()
    if not args.protocol_only:
        check(BIN.is_file(), "Build backend with cargo build --locked --bin reviewhub first")
    os.umask(0o077)
    with contextlib.ExitStack() as stack:
        d = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="rh-gogs-", dir="/tmp")))
        install_binary(d, args.archive)
        receiver = stack.enter_context(http.server.HTTPServer((HOST, 0), Receiver))
        receiver.received, receiver.diffs = [], {}
        thread = threading.Thread(target=receiver.serve_forever, daemon=True)
        thread.start()
        stack.callback(thread.join)
        stack.callback(receiver.shutdown)
        g = Gogs(stack, d)
        root = probe(g, receiver)
        if not args.protocol_only:
            exercise(reviewhub(stack, d, receiver), g, receiver, root)
    print("Temporary services and repository removed", flush=True)


if __name__ == "__main__":
    def stop(*_):
        raise SystemExit(1)

    signal.signal(signal.SIGTERM, stop)
    main()
