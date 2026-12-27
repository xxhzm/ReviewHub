#!/usr/bin/env python3
"""ReviewHub generic v1. Read administrator-provisioned bare mirrors, never fetch."""
import argparse
import fcntl
import hmac
import http.client
import ipaddress
import json
import logging
import os
from pathlib import Path
import re
import selectors
import signal
import sqlite3
import stat
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, unquote, urlsplit
import uuid


PROTOCOL = "reviewhub-git-bridge/1"
MAX_DIFF = 256 * 1024
MAX_BLOBS = 8 * 1024 * 1024
MAX_COMMITS = 1500
MAX_REFS = 4096
MAX_PENDING = 16384
MAX_HOOKS = 64
REF = "refs/heads/"
GIT_ENV = {
    "PATH": os.environ.get("PATH") or os.defpath,
    "HOME": "/dev/null",
    "LC_ALL": "C",
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_ATTR_NOSYSTEM": "1",
    "GIT_TERMINAL_PROMPT": "0",
    "GIT_NO_REPLACE_OBJECTS": "1",
    "GIT_NO_LAZY_FETCH": "1",
    "GIT_OPTIONAL_LOCKS": "0",
    "GIT_ALLOW_PROTOCOL": "",
}


class Failure(Exception):
    """Never reflect user input, Git output, URLs, paths or secrets in responses."""

    def __init__(self, status=400):
        self.status = status


def require(condition, status=400):
    if not condition:
        raise Failure(status)


def git(directory, *args, limit=4096, data=b"", objects=None):
    """Bound both live pipe usage and runtime. Treat warnings as incomplete reads."""
    command = [
        "git", "--no-pager", "--git-dir=" + str(directory),
        "-c", "safe.directory=" + str(directory),
        "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false",
        "-c", "core.attributesFile=/dev/null", "-c", "protocol.allow=never",
        "-c", "core.deltaBaseCacheLimit=16m", "-c", "core.packedGitLimit=64m",
        "-c", "core.packedGitWindowSize=8m",
        *args,
    ]
    env = GIT_ENV if objects is None else dict(GIT_ENV, GIT_OBJECT_DIRECTORY=str(objects))
    deadline = time.monotonic() + 6
    result = bytearray()
    with tempfile.TemporaryFile() as source, selectors.DefaultSelector() as pipes:
        source.write(data)
        source.seek(0)
        with subprocess.Popen(command, cwd="/", env=env, stdin=source,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            pipes.register(child.stdout, selectors.EVENT_READ)
            pipes.register(child.stderr, selectors.EVENT_READ)
            try:
                while pipes.get_map():
                    remaining = deadline - time.monotonic()
                    require(remaining > 0, 503)
                    for key, _ in pipes.select(remaining):
                        chunk = os.read(key.fd, 65536)
                        if not chunk:
                            pipes.unregister(key.fd)
                            continue
                        require(key.fileobj is child.stdout, 422)
                        require(len(result) + len(chunk) <= limit, 413)
                        result.extend(chunk)
                require(child.wait(timeout=deadline - time.monotonic()) == 0, 422)
            except subprocess.TimeoutExpired:
                raise Failure(503) from None
            finally:
                if child.poll() is None:
                    child.kill()
    return bytes(result)


class Repository:
    def __init__(self, config, scratch, state):
        self.id = config["id"]
        self.path = config["path"]
        self.default = config["default_branch"]
        self.directory = Path(config["git_dir"])
        require(type(self.id) is int and 0 < self.id < 2**63)
        require(re.fullmatch(r"[\w.-]{1,100}/[\w.-]{1,100}", self.path)
                and not set(self.path.split("/")) & {".", ".."})
        require(self.directory.is_absolute() and self.directory.is_dir())
        self.directory = self.directory.resolve(strict=True)
        require(not state.is_relative_to(self.directory) and not self.directory.is_relative_to(state))
        require(git(self.directory, "rev-parse", "--is-bare-repository") == b"true\n")
        require(0 < len(self.default.encode()) <= 512)
        git(self.directory, "check-ref-format", REF + self.default)
        fmt = git(self.directory, "rev-parse", "--show-object-format").strip()
        require(fmt in (b"sha1", b"sha256"))
        self.zero = "0" * (40 if fmt == b"sha1" else 64)
        self.oid = re.compile("[0-9a-f]{%d}" % len(self.zero))
        self.identity = json.dumps([str(self.directory), self.path, fmt.decode()])
        # Only enumerate refs against the mirror. Object commands use a sterile
        # Git directory, so no local diff drivers, attributes, grafts or remotes.
        self.reader = scratch / str(self.id)
        git(self.reader, "init", "--bare", "--quiet", "--template=", "--object-format=" + fmt.decode())
        self.refs()

    def check_source(self):
        require(self.directory.is_dir() and not (self.directory / "objects").is_symlink(), 422)
        for name in ("shallow", "commondir", "info/grafts", "objects/info/alternates",
                     "objects/info/http-alternates"):
            require(not os.path.lexists(self.directory / name), 422)
        require(not any((self.directory / "objects/pack").glob("*.promisor")), 422)

    def read(self, *args, **kwargs):
        self.check_source()
        return git(self.reader, *args, objects=self.directory / "objects", **kwargs)

    def metadata(self):
        return {"id": self.id, "full_name": self.path, "default_branch": self.default,
                "has_pull_requests": False, "permissions": {"admin": True, "push": False}}

    def refs(self):
        self.check_source()
        output = git(self.directory, "for-each-ref", f"--count={MAX_REFS + 1}",
                     "--format=%(objectname) %(objecttype) %(refname)", REF, limit=1024 * 1024)
        refs = {}
        for row in output.splitlines():
            sha, kind, name = row.decode().split(" ", 2)
            require(kind == "commit" and self.oid.fullmatch(sha) and name.startswith(REF), 422)
            require(name not in refs and len(name.encode()) <= 524 and len(refs) < MAX_REFS, 413)
            refs[name] = sha
        return refs

    def commit(self, sha):
        require(sha and self.oid.fullmatch(sha))
        require(self.read("cat-file", "-t", sha) == b"commit\n", 404)
        return sha

    def history(self, after, before):
        args = [self.commit(after)]
        if before is not None:
            args.append("^" + self.commit(before))
        rows = self.read("rev-list", "--topo-order", f"--max-count={MAX_COMMITS + 1}",
                         *args, "--", limit=128 * 1024).decode().splitlines()
        require(len(rows) <= MAX_COMMITS, 413)
        require(all(self.oid.fullmatch(row) for row in rows), 422)
        return [{"sha": row} for row in rows]

    def check_files(self, revisions):
        # Check complete old and new blobs, even bytes outside unified diff context.
        raw = self.read("diff-tree", *revisions, "--raw", "-z", "--no-abbrev",
                        limit=256 * 1024)
        rows = raw.split(b"\0")
        require(len(rows) > 1 and len(rows) % 2 == 1 and not rows[-1], 422)
        require(len(rows) <= 513, 413)
        blobs = set()
        for index in range(0, len(rows) - 1, 2):
            old_mode, new_mode, left, right, change = rows[index].decode().split()
            require(change in ("M", "A", "D") and "160000" not in (old_mode[1:], new_mode), 422)
            require(rows[index + 1].decode() and self.oid.fullmatch(left)
                    and self.oid.fullmatch(right), 422)
            blobs.update((left, right))
        blobs.discard(self.zero)
        ids = sorted(blobs)
        batch = ("\n".join(ids) + "\n").encode()
        sizes = self.read("cat-file", "--batch-check", data=batch, limit=65536).decode().splitlines()
        require(len(sizes) == len(ids), 422)
        total = 0
        for oid, row in zip(ids, sizes):
            actual, kind, size = row.split()
            require(oid == actual and kind == "blob" and size.isdecimal(), 422)
            total += int(size) + len(row) + 2
            require(total <= MAX_BLOBS, 413)
        output = self.read("cat-file", "--batch", data=batch, limit=MAX_BLOBS)
        offset = 0
        for oid in ids:
            end = output.index(b"\n", offset)
            actual, kind, size = output[offset:end].decode().split()
            require(oid == actual and kind == "blob" and size.isdecimal(), 422)
            offset = end + 1 + int(size)
            blob = output[end + 1:offset]
            require(output[offset:offset + 1] == b"\n" and b"\0" not in blob, 422)
            require(not blob.startswith(b"version https://git-lfs.github.com/spec/"), 422)
            blob.decode("utf-8")
            offset += 1
        require(offset == len(output), 422)
        return len(rows) // 2

    def diff(self, sha):
        parents = self.read("rev-list", "--parents", "-1", self.commit(sha), "--").decode().split()
        require(parents and parents[0] == sha and all(self.oid.fullmatch(p) for p in parents), 422)
        # Explicit first-parent delta also covers merges. A root is compared to the empty tree.
        revisions = ["--no-commit-id", "--no-renames", "--no-textconv", "--no-ext-diff",
                     "--ignore-submodules=none", "-r"]
        revisions.extend([parents[1], sha] if len(parents) > 1 else ["--root", sha])
        try:
            files = self.check_files(revisions)
            patch = self.read("diff-tree", *revisions, "-p", "--no-color", "--full-index",
                              limit=MAX_DIFF)
            patch.decode("utf-8")
        except ValueError:
            raise Failure(422) from None
        require(patch.startswith(b"diff --git ") and patch.endswith(b"\n")
                and patch.count(b"\ndiff --git ") + 1 == files
                and b"\nBinary files " not in patch and b"\nGIT binary patch" not in patch, 422)
        return patch


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def hook_view(row):
    return {"id": row["id"], "active": bool(row["active"]), "type": "gitea",
            "config": {"url": row["url"]}, "events": ["push"]}


class Bridge:
    def __init__(self, config, state, scratch):
        token = config["token"]
        require(re.fullmatch(r"[!-~]{32,512}", token))
        self.authorization = ("token " + token).encode()
        self.interval = config["poll_seconds"]
        require(type(self.interval) is int and 1 <= self.interval <= 3600)
        self.base = config["callback_base"].removesuffix("/")
        require(re.fullmatch(r"https://[A-Za-z0-9.-]+(?::[0-9]{1,5})?|http://127\.0\.0\.1:[0-9]{1,5}",
                             self.base))
        self.origin = urlsplit(self.base)
        require(self.origin.port != 0 and len(self.base) <= 320)
        self.callback = re.compile(re.escape(self.base) +
                                   r"/hooks/generic/[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")
        self.by_id = {}
        self.by_path = {}
        require(1 <= len(config["repositories"]) <= 128)
        for item in config["repositories"]:
            repo = Repository(item, scratch, state)
            require(repo.id not in self.by_id and repo.path not in self.by_path)
            self.by_id[repo.id] = self.by_path[repo.path] = repo

        self.lock = threading.Lock()
        self.notify = threading.Event()
        self.db = sqlite3.connect(state / "bridge.sqlite", check_same_thread=False)
        self.db.row_factory = sqlite3.Row
        self.db.executescript("""
            PRAGMA foreign_keys=ON;
            PRAGMA secure_delete=ON;
            PRAGMA synchronous=FULL;
            PRAGMA max_page_count=131072;
            CREATE TABLE IF NOT EXISTS hooks (
                id INTEGER PRIMARY KEY AUTOINCREMENT, repo INTEGER NOT NULL,
                source TEXT NOT NULL, url TEXT UNIQUE NOT NULL,
                secret TEXT NOT NULL, active INTEGER NOT NULL, baseline TEXT NOT NULL,
                generation INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS pending (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                hook INTEGER NOT NULL REFERENCES hooks(id) ON DELETE CASCADE,
                delivery TEXT UNIQUE NOT NULL, body BLOB NOT NULL,
                failures INTEGER NOT NULL DEFAULT 0, due REAL NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS queue_order ON pending(hook,seq);
        """)
        # A stale subscription must never follow a reused repository ID or new origin.
        for row in self.db.execute("SELECT repo,source,url FROM hooks"):
            repo = self.by_id.get(row["repo"])
            require(repo and repo.identity == row["source"] and self.callback.fullmatch(row["url"]))

    def hooks(self, repo):
        with self.lock:
            rows = self.db.execute("SELECT * FROM hooks WHERE repo=? ORDER BY id", (repo.id,))
            return [hook_view(row) for row in rows]

    def get_hook(self, repo, number):
        row = self.db.execute("SELECT * FROM hooks WHERE repo=? AND id=?", (repo.id, number)).fetchone()
        require(row, 404)
        return row

    def save(self, repo, number, body):
        require(body.keys() <= {"config", "active", "type", "events", "branch_filter"})
        require(body.get("type", "gitea" if number else None) == "gitea")
        require(body.get("events", ["push"] if number else None) == ["push"])
        require(body.get("branch_filter", "*") == "*")
        config = body.get("config", {})
        require(isinstance(config, dict) and config.keys() <= {"url", "secret", "content_type", "http_method"})
        require(config.get("content_type", "json") == "json" and config.get("http_method", "post") == "post")
        with self.lock, self.db:
            old = self.get_hook(repo, number) if number else None
            url = config.get("url", old["url"] if old else "")
            require(isinstance(url, str) and self.callback.fullmatch(url))
            secret = config.get("secret", old["secret"] if old else "")
            require(isinstance(secret, str) and 1 <= len(secret.encode()) <= 512)
            active = body.get("active", bool(old["active"]) if old else True)
            require(type(active) is bool)
            if not number:
                prior = self.db.execute("SELECT * FROM hooks WHERE url=?", (url,)).fetchone()
                if prior:
                    require(prior["repo"] == repo.id and prior["secret"] == secret
                            and prior["active"] == active, 409)
                    return hook_view(prior)
                require(self.db.execute("SELECT count(*) FROM hooks").fetchone()[0] < MAX_HOOKS, 503)
                number = self.db.execute(
                    "INSERT INTO hooks(repo,source,url,secret,active,baseline) VALUES(?,?,?,?,?,?)",
                    (repo.id, repo.identity, url, secret, active, json.dumps(repo.refs()))).lastrowid
            else:
                require(old["url"] == url, 409)
                # Resume from a fresh baseline. Pre-pause queued events keep their IDs.
                baseline = json.dumps(repo.refs()) if active and not old["active"] else old["baseline"]
                self.db.execute("""UPDATE hooks SET secret=?, active=?, baseline=?,
                                   generation=generation+1 WHERE id=?""", (secret, active, baseline, number))
            return hook_view(self.get_hook(repo, number))

    def remove(self, repo, number):
        with self.lock, self.db:
            self.db.execute("DELETE FROM hooks WHERE repo=? AND id=?", (repo.id, number))

    def enqueue(self, repo, number, changes):
        count = self.db.execute("SELECT count(*) FROM pending").fetchone()[0]
        require(count + len(changes) <= MAX_PENDING, 503)
        for ref, before, after in changes:
            body = encode({"repository": {"id": repo.id}, "sender": {"id": 1},
                           "ref": ref, "before": before, "after": after})
            self.db.execute("INSERT INTO pending(hook,delivery,body) VALUES(?,?,?)",
                            (number, str(uuid.uuid4()), body))
        self.notify.set()

    def test(self, repo, number):
        with self.lock, self.db:
            require(self.get_hook(repo, number)["active"], 409)
            refs = repo.refs()
            name = REF + repo.default
            sha = refs.get(name, repo.zero)
            self.enqueue(repo, number, [(name, sha, sha)])

    def scan(self, repo):
        with self.lock:
            hooks = list(self.db.execute("SELECT id,generation FROM hooks WHERE repo=? AND active", (repo.id,)))
        if not hooks:
            return
        current = repo.refs()
        for hook in hooks:
            with self.lock, self.db:
                row = self.db.execute("SELECT baseline FROM hooks WHERE id=? AND generation=? AND active",
                                      tuple(hook)).fetchone()
                if row is None:
                    continue
                previous = json.loads(row["baseline"])
                if previous == current:
                    continue
                changes = [(name, previous.get(name, repo.zero), current.get(name, repo.zero))
                           for name in sorted(previous.keys() | current.keys())
                           if previous.get(name) != current.get(name)]
                self.enqueue(repo, hook["id"], changes)
                self.db.execute("UPDATE hooks SET baseline=? WHERE id=?", (json.dumps(current), hook["id"]))

    def watch(self):
        while True:
            for repo in self.by_id.values():
                try:
                    self.scan(repo)
                except Exception as exc:
                    logging.error("repo=%d scan failed (%s), baseline retained", repo.id, type(exc).__name__)
            time.sleep(self.interval)

    def post(self, row):
        # Build the connection exclusively from the administrator's origin. No
        # proxy environment, redirect handling, cookies or HTTP credentials.
        require(self.callback.fullmatch(row["url"]), 403)
        transport = http.client.HTTPSConnection if self.origin.scheme == "https" else http.client.HTTPConnection
        connection = transport(self.origin.hostname, self.origin.port, timeout=5)
        try:
            signature = hmac.digest(row["secret"].encode(), row["body"], "sha256").hex()
            connection.request("POST", row["url"][len(self.base):], row["body"], {
                "Content-Type": "application/json", "X-Gitea-Event": "push",
                "X-Gitea-Delivery": row["delivery"], "X-Gitea-Signature": signature,
            })
            with connection.getresponse() as response:
                return 200 <= response.status < 300
        finally:
            connection.close()

    def dispatch(self):
        with self.lock:
            row = self.db.execute("""
                SELECT p.*, h.url, h.secret FROM hooks h JOIN pending p ON p.hook=h.id
                WHERE h.active AND p.due<=? AND p.seq=(SELECT min(seq) FROM pending WHERE hook=h.id)
                ORDER BY p.seq LIMIT 1""", (time.time(),)).fetchone()
        if not row:
            return False
        try:
            success = self.post(row)
        except (Failure, OSError, http.client.HTTPException):
            success = False
        with self.lock, self.db:
            if success:
                self.db.execute("DELETE FROM pending WHERE seq=?", (row["seq"],))
            else:
                delay = min(300, 2 ** min(row["failures"] + 1, 9))
                self.db.execute("UPDATE pending SET failures=failures+1,due=? WHERE seq=?",
                                (time.time() + delay, row["seq"]))
                logging.warning("hook=%d delivery failed, retry in %ds", row["hook"], delay)
        return True

    def deliver(self):
        while True:
            try:
                if not self.dispatch():
                    self.notify.wait(1)
                    self.notify.clear()
            except Exception as exc:
                logging.error("queue unavailable (%s)", type(exc).__name__)
                time.sleep(2)


def page(rows, query):
    number, size = query.get("page", "1"), query.get("limit", "30")
    require(re.fullmatch(r"[1-9][0-9]{0,17}", number) and re.fullmatch(r"[1-9][0-9]{0,2}", size))
    require(int(size) <= 100)
    start = (int(number) - 1) * int(size)
    return rows[start:start + int(size)]


class API(BaseHTTPRequestHandler):
    server_version = PROTOCOL
    sys_version = ""

    def log_message(self, *args):
        pass  # URLs and headers must not enter logs.

    def parse_request(self):
        if not super().parse_request():
            return False
        if len(self.raw_requestline) > 4096:
            self.send_error(414)
            return False
        if self.raw_requestline.split()[1].startswith(b"//"):
            self.send_error(400)
            return False
        return True

    def respond(self, status, data=None):
        is_patch = isinstance(data, bytes)
        payload = data if is_patch else encode(data) if data is not None else b""
        self.send_response(status)
        self.send_header("Content-Type", "text/plain; charset=utf-8" if is_patch else "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def handle_api(self):
        try:
            status, data = self.route(self.server.bridge)
        except Failure as exc:
            status, data = exc.status, {"error": "request refused"}
        except (ValueError, RecursionError, TypeError):
            status, data = 400, {"error": "invalid request"}
        except Exception as exc:
            logging.error("API unavailable (%s)", type(exc).__name__)
            status, data = 503, {"error": "bridge unavailable"}
        self.respond(status, data)

    do_GET = do_POST = do_PATCH = do_DELETE = handle_api

    def route(self, bridge):
        auth = self.headers.get_all("Authorization", [])
        require(len(auth) == 1 and hmac.compare_digest(auth[0].encode(), bridge.authorization), 401)
        require(self.path.startswith("/api/v1/") and "#" not in self.path, 404)
        path, _, search = self.path[len("/api/v1"):].partition("?")
        require(not re.search(r"%2f|%5c|%00", path, re.I))
        path = unquote(path, errors="strict")
        fields = parse_qsl(search, keep_blank_values=True, max_num_fields=16, errors="strict")
        query = dict(fields)
        require(len(query) == len(fields))
        require("Transfer-Encoding" not in self.headers)
        lengths = self.headers.get_all("Content-Length", ["0"])
        require(len(lengths) == 1 and re.fullmatch("[0-9]{1,10}", lengths[0]))
        length = int(lengths[0])
        require(length <= 16384, 413)
        method = self.command
        require(not length or method in ("POST", "PATCH"))
        if method == "GET":
            if path == "/version":
                return 200, {"version": PROTOCOL, "protocol": PROTOCOL}
            if path == "/user":
                return 200, {"id": 1, "login": "reviewhub-bridge"}
            if path == "/user/repos":
                return 200, page([repo.metadata() for repo in bridge.by_id.values()], query)
            if item := re.fullmatch(r"/repositories/([1-9][0-9]{0,18})", path):
                repo = bridge.by_id.get(int(item[1]))
                require(repo, 404)
                return 200, repo.metadata()

        route = re.fullmatch(r"/repos/([^/]+/[^/]+)(/.*)", path)
        require(route, 404)
        repo = bridge.by_path.get(route[1])
        require(repo, 404)
        suffix = route[2]
        if method == "GET":
            if suffix == "/commits":
                history = repo.history(query.get("sha"), query.get("not"))
                return 200, page(history, query)
            if item := re.fullmatch(r"/git/commits/([0-9a-f]+)(\.diff)?", suffix):
                return 200, repo.diff(item[1]) if item[2] else {"sha": repo.commit(item[1])}
            if suffix == "/hooks":
                return 200, page(bridge.hooks(repo), query)
        hook = re.fullmatch(r"/hooks(?:/([1-9][0-9]{0,17})(/tests)?)?", suffix)
        require(hook and not search, 404)
        number = int(hook[1]) if hook[1] else None
        if hook[2]:
            require(method == "POST" and not length, 405)
            bridge.test(repo, number)
            return 202, None
        if method == "DELETE" and number:
            bridge.remove(repo, number)
            return 204, None
        require(method == ("PATCH" if number else "POST"), 405)
        require(length and self.headers.get_content_type() == "application/json", 415)
        payload = self.rfile.read(length)
        require(len(payload) == length)
        body = json.loads(payload.decode())
        require(isinstance(body, dict) and body)
        return (200 if number else 201), bridge.save(repo, number, body)


class Server(ThreadingHTTPServer):
    request_queue_size = 16
    slots = threading.BoundedSemaphore(8)

    def process_request(self, request, address):
        if not self.slots.acquire(blocking=False):
            self.shutdown_request(request)
            return
        request.settimeout(5)
        super().process_request(request, address)

    def process_request_thread(self, request, address):
        try:
            super().process_request_thread(request, address)
        finally:
            self.slots.release()

    def handle_error(self, request, address):
        logging.warning("connection aborted")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    signal.signal(signal.SIGTERM, exit_on_signal)
    require(not args.config.is_symlink())
    with args.config.open("rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and stat.S_IMODE(info.st_mode) == 0o600
                and info.st_uid == os.geteuid() and info.st_size <= 128 * 1024)
        config = json.load(stream)
    require(set(config) == {"listen", "port", "token", "state_dir",
                            "callback_base", "poll_seconds", "repositories"})
    host = ipaddress.IPv4Address(config["listen"])
    port = config["port"]
    require(type(port) is int and 1 <= port <= 65535)
    state = Path(config["state_dir"])
    require(state.is_absolute() and not state.is_symlink())
    state = state.resolve()
    for item in config["repositories"]:
        require(set(item) == {"id", "path", "git_dir", "default_branch"})
        require(not state.is_relative_to(Path(item["git_dir"]).resolve()))
    state.mkdir(mode=0o700, exist_ok=True, parents=True)
    require(state.stat().st_uid == os.geteuid() and stat.S_IMODE(state.stat().st_mode) == 0o700)
    with (state / ".lock").open("a") as lock, tempfile.TemporaryDirectory() as scratch:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        with Server((str(host), port), API) as server:
            server.bridge = Bridge(config, state, Path(scratch))
            for target in (server.bridge.watch, server.bridge.deliver):
                threading.Thread(target=target, daemon=True).start()
            server.serve_forever()


def exit_on_signal(*_):
    raise SystemExit(0)


if __name__ == "__main__":
    try:
        main()
    except (Failure, ValueError, KeyError, TypeError, AttributeError, OSError, sqlite3.Error) as exc:
        raise SystemExit(f"bridge startup failed ({type(exc).__name__}), check configuration, permissions, "
                         "state lock, callback origin and bare mirrors") from None
