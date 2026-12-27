#!/usr/bin/env python3
"""Measure signed Push ingestion. No input URL, key, database or repository."""
import argparse
import contextlib
import hashlib
import hmac
import http.client
import http.server
import json
import math
import os
import platform
import re
import secrets
import signal
import socket
import subprocess
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import urlsplit

HOST = "127.0.0.1"
ROOT = Path(__file__).resolve().parents[1]
BACKEND = ROOT / "backend"
BIN = BACKEND / "target/release/reviewhub"


def docker(*args, **kwargs):
    return subprocess.check_output(["docker", *args], text=True, **kwargs).strip()


@contextlib.contextmanager
def dependency(image, port, env, *args):
    # Environment variable names only. Docker allocates a fresh anonymous data volume.
    config = (ROOT / "compose.yaml").read_text()
    lock = re.search(r"image: (" + re.escape(image) + r"@sha256:[0-9a-f]{64})", config)
    if not lock:
        raise RuntimeError(f"Missing image digest for {image}")
    flags = [item for name in env for item in ("-e", name)]
    cid = docker("run", "-d", "--rm", "-p", f"{HOST}::{port}", *flags, lock[1],
                 *args, env=dict(os.environ, **env))
    try:
        yield cid, docker("port", cid, str(port)).split(":")[-1]
    finally:
        docker("stop", "-t", "4", cid)


@contextlib.contextmanager
def process(command, env):
    child = subprocess.Popen([BIN, command], env=env, stderr=subprocess.DEVNULL)
    try:
        yield child
    finally:
        child.terminate()
        try:
            code = child.wait(timeout=25)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
            raise
        if code:
            raise RuntimeError(f"reviewhub {command} exited with status {code}")


def wait_for(label, check):
    for _ in range(100):
        if check():
            return
        time.sleep(0.25)
    raise RuntimeError(f"{label} did not become ready")


class Installation(http.server.BaseHTTPRequestHandler):
    """Local Gitea contract stub for installation only. ReviewHub generates the secret."""
    def log_message(self, *args):
        pass

    def respond(self, data):
        raw = json.dumps(data).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        routes = {
            "/api/v1/version": {"version": "1.25.3"},
            "/api/v1/user": {"id": 1},
            "/api/v1/repositories/5": {"id": 5, "full_name": "fixture/load",
                                       "default_branch": "main", "permissions": {"admin": True}},
            "/api/v1/repos/fixture/load/hooks": [],
            "/api/v1/repos/fixture/load/branch_protections": [],
        }
        path = urlsplit(self.path).path
        if path not in routes:
            return self.send_error(404)
        self.respond(routes[path])

    def do_POST(self):
        if self.path != "/api/v1/repos/fixture/load/hooks":
            return self.send_error(404)
        self.server.config = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["config"]
        self.respond({"id": 1})


def install(port, env, sql):
    email = "load@example.test"
    password = secrets.token_hex(24)
    subprocess.run([BIN, "init-admin", email], env=env, input=password + "\n", text=True, check=True)
    sql("UPDATE users SET is_admin=false WHERE email='load@example.test'")
    headers = {"Content-Type": "application/json"}

    def post(path, payload):
        with contextlib.closing(http.client.HTTPConnection(HOST, port, timeout=10)) as conn:
            conn.request("POST", "/api/v1/" + path, json.dumps(payload).encode(), headers)
            response = conn.getresponse()
            if response.status != 200:
                raise RuntimeError(f"setup {path} returned HTTP {response.status}")
            if cookie := response.getheader("Set-Cookie"):
                headers["Cookie"] = cookie.split(";")[0]
            return json.load(response)

    post("auth/login", dict(email=email, password=password))
    space = post("spaces", dict(name="Webhook test"))
    with http.server.HTTPServer((HOST, 0), Installation) as stub:
        thread = threading.Thread(target=stub.serve_forever, daemon=True)
        thread.start()
        try:
            instance = post("git-instances", dict(space_id=space["id"], provider="gitea",
                            token=secrets.token_hex(24), base_url=f"http://{HOST}:{stub.server_port}"))
            repo = post("repos", dict(instance_id=instance["id"], external_id="5", mode="team"))
            if repo["status"] != "active":
                raise RuntimeError("fixture hook was not installed")
            return urlsplit(stub.config["url"]).path, stub.config["secret"].encode()
        finally:
            stub.shutdown()
            thread.join()


def measure(port, path, key, sql, samples, concurrency):
    def send(index):
        body = json.dumps({"repository": {"id": 5}, "sender": {"id": 2},
                           "ref": "refs/heads/main", "before": f"{index:040x}",
                           "after": f"{index+1:040x}"}).encode()
        headers = {"Content-Type": "application/json", "X-Gitea-Event": "push",
                   "X-Gitea-Delivery": f"load-{index}",
                   "X-Gitea-Signature": hmac.digest(key, body, hashlib.sha256).hex()}
        start = time.perf_counter()
        try:
            with contextlib.closing(http.client.HTTPConnection(HOST, port, timeout=10)) as conn:
                conn.request("POST", path, body, headers)
                response = conn.getresponse()
                response.read()
                ok = response.status == 202
        except (OSError, http.client.HTTPException):
            ok = False
        return ok, (time.perf_counter() - start) * 1000

    with ThreadPoolExecutor(max_workers=concurrency) as pool:
        start = time.perf_counter()
        results = list(pool.map(send, range(1, samples + 1)))
        elapsed = time.perf_counter() - start
    success = sum(ok for ok, _ in results)
    p95 = sorted(ms for _, ms in results)[math.ceil(samples * 0.95) - 1]
    counts = sql("""
        SELECT count(*), count(DISTINCT o.id), (SELECT count(*) FROM outbox_events)
        FROM deliveries d LEFT JOIN outbox_events o ON o.id=d.job_id
            AND o.repo_id=d.repo_id AND o.kind='events' AND o.payload->>'delivery_id'=d.id::text
        WHERE d.verified AND d.accepted AND d.kind='push' AND d.duplicates=0
    """)
    deliveries, linked, outbox = map(int, counts.split("|"))
    print(f"Webhook concurrency={concurrency} samples={samples} HTTP_202={success} "
          f"errors={samples-success} p95_ms={p95:.2f} elapsed_s={elapsed:.3f} "
          f"accepted_per_s={success/elapsed:.2f} deliveries={deliveries} "
          f"linked={linked} outbox={outbox}", flush=True)
    if not (success == deliveries == linked == outbox == samples and p95 < 2000):
        raise RuntimeError("signed ingestion, database reconciliation or p95 target failed")


def run(samples, concurrency):
    if os.getenv("DOCKER_HOST") or not docker(
            "context", "inspect", "--format", "{{.Endpoints.docker.Host}}").startswith("unix://"):
        raise RuntimeError("Use a local Docker socket with no DOCKER_HOST override")
    local = ROOT / ".local"
    if (local / "cargo/bin/cargo").is_file():
        os.environ.update(RUSTUP_HOME=str(local / "rustup"), CARGO_HOME=str(local / "cargo"),
                          PATH=str(local / "cargo/bin") + os.pathsep + os.environ["PATH"])
    subprocess.run(["cargo", "build", "--locked", "--release", "--bin", "reviewhub"],
                   cwd=BACKEND, check=True, env=dict(os.environ, CARGO_TARGET_DIR=str(BACKEND / "target")))
    pg_env = dict(POSTGRES_USER="rh", POSTGRES_DB="load", POSTGRES_PASSWORD=secrets.token_hex(24))
    redis_env = dict(REDIS_PASSWORD=secrets.token_hex(24))
    with contextlib.ExitStack() as stack:
        pg, pg_port = stack.enter_context(dependency("postgres:16-alpine", 5432, pg_env))
        redis, redis_port = stack.enter_context(dependency(
            "redis:7.2-alpine", 6379, redis_env, "sh", "-ec",
            'umask 077; printf "requirepass %s\\n" "$REDIS_PASSWORD" >/tmp/test.conf; '
            'exec redis-server /tmp/test.conf --appendonly yes --maxmemory-policy noeviction'))
        wait_for("PostgreSQL", lambda: subprocess.call(
            ["docker", "exec", pg, "pg_isready", "-q", "-h", HOST, "-U", "rh", "-d", "load"]) == 0)

        def sql(query):
            return docker("exec", pg, "psql", "-XqAt", "-v", "ON_ERROR_STOP=1",
                          "-U", "rh", "-d", "load", "-c", query)

        with socket.socket() as sock:
            sock.bind((HOST, 0))
            port = sock.getsockname()[1]
        prefix = "rh_load_" + secrets.token_hex(8)
        env = dict(**pg_env, **redis_env, DB_HOST=HOST, DB_PORT=pg_port,
                   REDIS_HOST=HOST, REDIS_PORT=redis_port, REDIS_KEY_PREFIX=prefix,
                   APP_PROFILE="demo", APP_MASTER_KEY=secrets.token_hex(32),
                   SESSION_SECRET=secrets.token_hex(32), BIND_ADDR=f"{HOST}:{port}",
                   PUBLIC_BASE_URL=f"http://{HOST}:{port}")
        versions = "SELECT version,checksum,installed_on FROM _sqlx_migrations ORDER BY version"
        subprocess.run([BIN, "migrate"], env=env, check=True)
        before = sql(versions)
        subprocess.run([BIN, "migrate"], env=env, check=True)
        if not before or before != sql(versions):
            raise RuntimeError("migration history changed on second migrate")
        api = stack.enter_context(process("api", env))

        def ready():
            if api.poll() is not None:
                raise RuntimeError("API exited during startup")
            try:
                with contextlib.closing(http.client.HTTPConnection(HOST, port, timeout=4)) as conn:
                    conn.request("GET", "/health/ready")
                    result = json.load(conn.getresponse())
                    return all(result[k] for k in ["ready", "postgres", "redis", "migrations"])
            except OSError:
                return False

        wait_for("API", ready)
        with process("worker", env):
            wait_for("worker consumer", lambda: "name" in docker(
                "exec", redis, "sh", "-ec",
                'REDISCLI_AUTH="$REDIS_PASSWORD" redis-cli --raw XINFO CONSUMERS "$1" reviewhub-v1',
                "sh", prefix + ":stream:events").splitlines())
        path, key = install(port, env, sql)
        print(platform.system(), platform.release(), platform.machine(),
              "Docker", docker("version", "--format", "{{.Server.Version}}"),
              "PostgreSQL", sql("SHOW server_version"), docker("exec", redis, "redis-server", "--version"),
              "ReviewHub", subprocess.check_output([BIN, "--version"], text=True).strip(), "release")
        measure(port, path, key, sql, samples, concurrency)
        if not ready():
            raise RuntimeError("API unhealthy after load")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--samples", type=int, default=200)
    parser.add_argument("--concurrency", type=int, default=8)
    args = parser.parse_args()
    if not 1 <= args.concurrency <= min(64, args.samples) or args.samples > 1200:
        parser.error("require 1 <= concurrency <= 64, concurrency <= samples <= 1200")
    def terminate(*_):
        raise SystemExit(143)

    signal.signal(signal.SIGTERM, terminate)
    run(args.samples, args.concurrency)
