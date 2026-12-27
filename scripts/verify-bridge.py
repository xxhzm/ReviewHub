#!/usr/bin/env python3
"""Local generic-provider regression. No arguments, deployed endpoints or real credentials."""
import contextlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import runpy
import secrets
import signal
import subprocess
import sys
import tempfile
import threading
import time
import traceback


ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "backend/target/debug/reviewhub"
PG = "postgres@sha256:e7642ac3e515e24afb33f63eb6a21f3326e4c0ae6110129f5ef206ee48502c93"
REDIS = "redis@sha256:2f66de68111e64c3927859f158f8e666066dae2b97d9f82770a6f37a5aa1c335"
BASE = runpy.run_path(str(ROOT / "scripts/verify-demo.py"))
Client, check, wait, Failure = (BASE[k] for k in ("Client", "check", "wait", "Failure"))
HOST = "127.0.0.1"
NAME = "team/example"
DEMO = "演示模型固定响应，未运行真实评审"


class DemoModel(BaseHTTPRequestHandler):
    """Record only local fixture inputs. No external gateway or API key."""

    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.path != "/v1/chat/completions":
            return self.send_error(404)
        size = int(self.headers.get("Content-Length", 0))
        if not 0 < size <= 1048576:
            return self.send_error(413)
        request = json.loads(self.rfile.read(size))
        data = json.loads(request["messages"][-1]["content"])
        self.server.changes[data["sha"]] = data["diff"]
        result = dict(decision="PASS", summary=DEMO, recommendations=[],
                      evidence=[dict(source="demo", entry=data["sha"])])
        raw = json.dumps(dict(choices=[dict(message=dict(content=json.dumps(result)))],
                              usage=dict(prompt_tokens=0, completion_tokens=0, total_tokens=0))).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)


class Fixture:
    def __init__(self, root, cleanup):
        self.root = root
        self.cleanup = cleanup
        self.name = "rhbridge-" + secrets.token_hex(10)
        self.pg_password = secrets.token_hex(32)
        self.redis_password = secrets.token_hex(32)
        self.token = secrets.token_hex(32)
        self.base_env = {"HOME": str(root), "PATH": os.environ["PATH"], "TMPDIR": str(root)}
        self.api_port, self.bridge_port, self.model_port = BASE["ports"]()
        self.api_url = f"http://{HOST}:{self.api_port}"
        self.bridge_url = f"http://{HOST}:{self.bridge_port}"
        self.hub = Client(self.api_port)
        self.bridge = Client(self.bridge_port, "token " + self.token)
        self.bare = root / "example.git"

    def command(self, *args, env=None, data="", optional=False):
        output = subprocess.run(args, input=data, env=env or self.base_env, cwd=self.root,
                                text=True, capture_output=True, timeout=45)
        if optional and output.returncode:
            return ""
        check(output.returncode == 0, f"{Path(args[0]).name} {args[1]} failed, output suppressed")
        return output.stdout.strip()

    def docker(self, *args, **kwargs):
        env = dict(HOME=os.environ["HOME"], PATH=os.environ["PATH"],
                   POSTGRES_PASSWORD=self.pg_password, REDIS_PASSWORD=self.redis_password)
        return self.command("docker", *args, env=env, **kwargs)

    def databases(self):
        check(self.docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}").startswith("unix://"),
              "Local Docker engine required")
        self.docker("network", "create", self.name)
        self.cleanup.callback(self.docker, "network", "rm", self.name)

        def launch(suffix, port, *args):
            name = self.name + suffix
            cid = self.docker("run", "--pull=never", "--rm", "-d", "--network", self.name,
                              "--name", name, "-p", f"{HOST}::{port}", *args)
            self.cleanup.callback(self.docker, "rm", "-fv", cid)
            address = self.docker("port", cid, f"{port}/tcp")
            check(address.startswith(HOST + ":"), "Container port must be local")
            return cid, address.split(":")[1]

        self.pg, db_port = launch("-pg", 5432, "--tmpfs", "/var/lib/postgresql/data",
                                  "-e", "POSTGRES_USER=rh", "-e", "POSTGRES_DB=rh",
                                  "-e", "POSTGRES_PASSWORD", PG)
        redis, redis_port = launch("-redis", 6379, "--tmpfs", "/data", "-e", "REDIS_PASSWORD",
                                   REDIS, "sh", "-ec", 'exec redis-server --requirepass "$REDIS_PASSWORD"')
        wait("fresh PostgreSQL", lambda: self.docker("exec", self.pg, "pg_isready", "-U", "rh",
                                                    "-h", HOST, "-d", "rh", optional=True))
        wait("fresh Redis", lambda: self.docker("exec", redis, "sh", "-ec",
                                               'REDISCLI_AUTH="$REDIS_PASSWORD" redis-cli ping',
                                               optional=True) == "PONG")
        self.env = dict(self.base_env, APP_PROFILE="demo", APP_MASTER_KEY=secrets.token_hex(32),
                        SESSION_SECRET=secrets.token_hex(32), DB_HOST=HOST, DB_PORT=db_port,
                        POSTGRES_PASSWORD=self.pg_password, POSTGRES_USER="rh", POSTGRES_DB="rh",
                        REDIS_HOST=HOST, REDIS_PORT=redis_port, REDIS_PASSWORD=self.redis_password,
                        REDIS_KEY_PREFIX=self.name, BIND_ADDR=f"{HOST}:{self.api_port}",
                        MODEL_BASE_URL=f"http://{HOST}:{self.model_port}/v1", MODEL_NAME="demo",
                        HOOK_BASE_URL=self.api_url, PUBLIC_BASE_URL=self.api_url)
        self.command(BIN, "migrate", env=self.env)
        expected = [str(int(p.name.split("_")[0])) for p in sorted((ROOT / "backend/migrations").glob("*.sql"))]
        check(self.sql("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version").splitlines()
              == expected, "Rebuild the debug backend with the current migrations")
        print("Isolated PostgreSQL, migrations", ",".join(expected), "and Redis ready", flush=True)

    def sql(self, query):
        return self.docker("exec", "-i", self.pg, "psql", "-XqAt", "-U", "rh", "-d", "rh",
                           "-v", "ON_ERROR_STOP=1", data="BEGIN READ ONLY; " + query + "; ROLLBACK;")

    def tenant(self, password):
        # Provision a separate verified tenant in the disposable test database.
        email = secrets.token_hex(8) + "@example.test"
        self.docker("exec", "-i", self.pg, "psql", "-XqAt", "-U", "rh", "-d", "rh",
                    "-v", "ON_ERROR_STOP=1", "-v", "email=" + email, data="""
          WITH u AS (
            INSERT INTO users(email,password_hash,verified_at)
              SELECT :'email',password_hash,now() FROM users WHERE is_admin RETURNING id
          ), s AS (INSERT INTO spaces(name,kind,owner_id) SELECT 'Owner','personal',id FROM u RETURNING *)
          INSERT INTO memberships(space_id,user_id,role) SELECT id,owner_id,'owner' FROM s;
        """)
        client = Client(self.api_port)
        check(not client.api("/auth/login", dict(email=email, password=password))["is_admin"], "Tenant login")
        return client

    def start(self, *args, env=None):
        child = subprocess.Popen(args, cwd=self.root, env=env or self.base_env, stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

        def stop():
            child.terminate()
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()

        self.cleanup.callback(stop)
        return child

    def git(self, *args):
        env = dict(self.base_env, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
                   GIT_ALLOW_PROTOCOL="file", GIT_TERMINAL_PROMPT="0", GIT_ATTR_NOSYSTEM="1",
                   GIT_AUTHOR_NAME="Fixture", GIT_COMMITTER_NAME="Fixture",
                   GIT_AUTHOR_EMAIL="test@example.invalid", GIT_COMMITTER_EMAIL="test@example.invalid")
        return self.command("git", "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false",
                            *args, env=env)

    def push(self, line):
        (self.root / "source/note.txt").write_text(line + "\n")
        self.git("-C", "source", "add", "--", "note.txt")
        self.git("-C", "source", "commit", "--quiet", "--no-verify", "-m", "fixture")
        self.git("-C", "source", "push", "--no-verify", "--quiet", str(self.bare), "main")
        return self.git("-C", "source", "rev-parse", "HEAD")

    def boot(self):
        self.git("init", "--bare", "--template=", "-b", "main", str(self.bare))
        self.git("init", "--template=", "-b", "main", "source")
        self.push("baseline")
        self.model = HTTPServer((HOST, self.model_port), DemoModel)
        self.model.changes = {}
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.cleanup.callback(self.model.server_close)
        self.cleanup.callback(self.model.shutdown)
        config = self.root / "bridge.json"
        config.write_text(json.dumps(dict(listen=HOST, port=self.bridge_port, token=self.token,
                                          callback_base=self.api_url, poll_seconds=1,
                                          state_dir=str(self.root / "state"),
                                          repositories=[dict(id=1, path=NAME, git_dir=str(self.bare),
                                                             default_branch="main")])))
        config.chmod(0o600)
        bridge = self.start(sys.executable, ROOT / "scripts/git-bridge.py", "--config", config)
        email, password = "bridge@example.test", secrets.token_hex(24)
        self.command(BIN, "init-admin", email, env=self.env, data=password + "\n")
        api = self.start(BIN, "api", env=self.env)
        worker = self.start(BIN, "worker", env=self.env)

        def ready():
            check(all(child.poll() is None for child in (bridge, api, worker)), "Service exited")
            try:
                return (self.bridge.api("/version")["protocol"] == "reviewhub-git-bridge/1"
                        and json.loads(self.hub.request("/health/ready", expected=(200, 503))[0])["ready"])
            except OSError:
                return False

        wait("bridge and API", ready)
        self.admin = self.hub
        check(self.admin.api("/auth/login", dict(email=email, password=password))["is_admin"], "Login failed")
        self.hub = self.tenant(password)
        self.fixture_password = password

    def install(self):
        hub = self.hub
        generic = next(x for x in hub.items("/git-providers") if x["provider"] == "generic")
        check(generic["enabled"] and all(generic[key] is False for key in
              ("strict", "personal", "oauth", "remote_status", "pull_requests")), "Capability mismatch")
        sid = hub.api("/spaces", dict(name="Bridge test"))["id"]
        instance = hub.api("/git-instances", dict(space_id=sid, provider="generic",
                                                  base_url=self.bridge_url, token=self.token))
        iid = instance["id"]
        check(instance["api_version"] == "reviewhub-git-bridge/1", "Version mismatch")
        choices = hub.items(f"/git-instances/{iid}/repos")
        check([(row["path"], row["external_id"]) for row in choices] == [(NAME, "1")], "Repository mismatch")
        conf = dict(instance_id=iid, external_id="1", mode="team")
        pre = hub.api("/repos/preflight", conf)
        check(pre["ready"] and pre["protection"]["strict"] is False and not pre["permissions"]["status"]
              and not pre["permissions"]["pull_requests"], "Preflight mismatch")
        repo = hub.api("/repos", conf)
        check(repo["status"] == "active" and repo["strict"] is False, "Inactive or strict repository")
        self.repo = "/repos/" + repo["id"]
        hub.api(self.repo + "/hook/ensure", {})
        self.hooks = "/repos/" + NAME + "/hooks"
        hooks = self.bridge.api(self.hooks)
        hook = hub.api(self.repo + "/hook")
        check(len(hooks) == 1 and hooks[0]["events"] == ["push"] and hooks[0]["active"]
              and hooks[0]["config"] == {"url": hook["endpoint"]} and hooks[0]["id"] == hook["remote_id"]
              and hook["endpoint"].startswith(self.api_url + "/hooks/generic/"), "Hook mismatch")
        agent = next(a["latest_version_id"] for a in hub.items("/agents?space_id=" + sid)
                     if a["builtin"] == "quality" and a["active"])
        cfg = dict(commit_mode="latest", exceptions=False, approvers=[], branches=[],
                   bindings=[dict(agent_version_id=agent, commit="hint", pr="off", premerge="off")])
        hub.api(self.repo + "/policies", dict(version=0, config=cfg), "PUT")
        hub.api(self.repo + "/hook/test", {})
        wait("test signature", lambda: hub.api(self.repo + "/hook")["verified_at"])
        deliveries = hub.items(self.repo + "/deliveries")
        check(len(deliveries) == 1 and deliveries[0]["verified"] and not deliveries[0]["accepted"]
              and not deliveries[0]["job_id"] and not hub.items(self.repo + "/runs"),
              "Test hook generated work")
        Client(self.api_port).request(hook["endpoint"].removeprefix(self.api_url),
                                      {"repository": {"id": 1}}, expected=(403,))
        check(any(not d["verified"] and not d["accepted"] and not d["job_id"]
                  for d in hub.items(self.repo + "/deliveries")), "Unsigned callback was not rejected")
        print("Generic v1 connected, push-only hook reused, signed test ignored", flush=True)

    def review(self, previous, line):
        sha = self.push(line)
        hub = self.hub
        repo = self.repo

        def completed():
            deliveries = hub.items(repo + "/deliveries")
            check(all(row["job_status"] != "dead" for row in deliveries), "Dead push job")
            rows = [r for r in hub.items(repo + "/runs") if r["sha"] == sha]
            if not rows or rows[0]["status"] == "PENDING" or rows[0]["gate"] == "PENDING":
                return None
            check(len(rows) == 1, "Unexpected extra report")
            row = rows[0]
            check(any(d["id"] == row["delivery_id"] and d["verified"] and d["accepted"]
                      and d["kind"] == "push" for d in deliveries), "Missing signed push")
            return row

        row = wait("review and final local writeback", completed)
        check(row["stage"] == "commit" and row["number"] is None and row["status"] == "DONE"
              and row["decision"] == "PASS" and row["summary"] == DEMO and row["gate"] == "ALLOWED"
              and row["input_digest"] and row["evidence"][0]["entry"] == sha, "Invalid demo report")
        patch = self.model.changes[sha]
        check(patch.startswith("diff --git a/note.txt b/note.txt\n")
              and f"-{previous}\n+{line}" in patch, "Wrong diff received by demo model")
        writes = [w for w in hub.items(repo + "/writebacks") if w["snapshot_id"] == row["snapshot_id"]]
        check(sorted(w["purpose"] for w in writes) == ["pending", "summary"]
              and all(w["status"] == "LOCAL_ONLY" and w["remote_id"] is None and w["last_error"] is None
                      and w["attempts"] == [] for w in writes), "Unexpected remote attempt")
        hub.api(repo + "/pulls/1/gate", expected=(404,))
        hub.api(repo + "/pulls/1/exceptions", dict(snapshot_id=row["snapshot_id"], sha=sha, reason="test"),
                expected=(403, 409))
        print(sha[:12], "verified push, diff, demo PASS, pending+summary LOCAL_ONLY, no PR approval", flush=True)

    def lifecycle(self):
        hub = self.hub
        repo = self.repo
        self.review("baseline", "first change")
        check(hub.api(repo + "/hook/pause", {})["status"] == "paused", "Pause failed")
        paused = self.push("paused")
        if self.bridge.api(self.hooks)[0]["active"]:
            wait("paused push ignored", lambda: any(d["kind"] == "push" and d["verified"]
                 and not d["accepted"] and not d["job_id"] for d in hub.items(repo + "/deliveries")))
        check(hub.api(repo + "/hook/repair", {})["status"] == "active", "Repair failed")
        self.review("paused", "resumed")
        check(paused not in self.model.changes and len(self.model.changes) == 2, "Unexpected model input")
        check(self.sql("""SELECT count(*) FROM review_runs;
            SELECT purpose,status,count(*) FROM writebacks WHERE remote_id IS NULL AND last_error IS NULL
            GROUP BY purpose,status ORDER BY purpose;
            SELECT count(*) FROM writebacks; SELECT count(*) FROM writeback_attempts;
            SELECT count(*) FROM exceptions; SELECT count(*) FROM manual_reviews""").splitlines()
              == ["2", "pending|LOCAL_ONLY|2", "summary|LOCAL_ONLY|2", "4", "0", "0", "0"],
              "Unexpected PostgreSQL report, remote attempt, approval or writeback state")
        version = hub.api(repo)["version"]
        detached = hub.api(repo, dict(confirm=True, status="detached", version=version, delete_hook=True), "PATCH")
        check(detached["status"] == "detached" and self.bridge.api(self.hooks) == [], "Detach failed")
        print("Pause, repair, PostgreSQL cross-check and hook removal passed", flush=True)


def stop(*_):
    raise SystemExit(143)


def main():
    check(len(sys.argv) == 1 and Path.cwd() == ROOT, "Run python3 scripts/verify-bridge.py from root")
    check(BIN.is_file(), "First build backend/target/debug/reviewhub")
    signal.signal(signal.SIGTERM, stop)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="rh-bridge-") as directory, contextlib.ExitStack() as cleanup:
        fixture = Fixture(Path(directory), cleanup)
        try:
            fixture.databases()
            fixture.boot()
            fixture.install()
            fixture.lifecycle()
        finally:
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
    print("PASS generic bridge, strict=false, demo model. Temporary resources removed.")


if __name__ == "__main__":
    try:
        main()
    except Failure as exc:
        sys.exit(f"FAIL {exc}")
    except Exception as exc:
        where = next(f.lineno for f in reversed(traceback.extract_tb(exc.__traceback__)) if f.filename == __file__)
        sys.exit(f"FAIL {type(exc).__name__} at verify-bridge.py:{where}")
