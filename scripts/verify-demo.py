#!/usr/bin/env python3
"""Exercise a fresh demo through its published endpoints. Run from the project root."""
import base64
import contextlib
import http.client
import json
import os
import platform
import re
import secrets
import signal
import socket
import subprocess
import sys
import tempfile
import time
from collections import Counter
from email import message_from_string, policy
from html import unescape
from http.cookies import SimpleCookie
from pathlib import Path
from urllib.parse import urlencode, urlsplit

HOST = "127.0.0.1"
GITEA = "http://gitea:3000"
WARNING = "仅报告，未强制保护"
MODEL = "演示模型固定响应，未运行真实评审"
STREAMS = ("events", "reviews", "writebacks")


class Failure(Exception):
    """Only non-sensitive diagnostics are allowed here."""


def check(ok, message):
    if not ok:
        raise Failure(message)


def wait(label, probe, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(0.4)
    raise Failure(f"Timeout waiting for {label}")


def command(*args, data="", stderr=False, action=None):
    # No caller application variables, proxy settings, Compose overrides or Docker host.
    proc = subprocess.run(args, env={"HOME": os.environ["HOME"], "PATH": os.environ["PATH"]},
                          input=data, capture_output=True, text=True)
    # Commands can contain credentials and logs can contain OAuth redirects.
    check(proc.returncode == 0, f"{action or args[1]} failed ({proc.returncode}), output suppressed")
    return (proc.stdout + (proc.stderr if stderr else "")).strip()


def docker(*args, **kwargs):
    return command("docker", *args, **kwargs)


def ports():
    with contextlib.ExitStack() as stack:
        result = []
        for _ in range(3):
            sock = stack.enter_context(socket.socket())
            sock.bind((HOST, 0))
            result.append(sock.getsockname()[1])
        return result


class Demo:
    def __init__(self, directory):
        self.name = "rhverify-" + secrets.token_hex(12)
        self.file = Path(directory) / ".env.demo"
        self.web, self.git, self.mail = ports()
        self.url = f"http://{HOST}:{self.web}"
        self.prefix = "reviewhub:" + self.name
        self.images = [self.name + suffix for suffix in (":0.1.0", "-web:0.1.0")]
        command("bash", "scripts/init-demo.sh", str(self.file))
        overrides = dict(COMPOSE_PROJECT_NAME=self.name, REVIEWHUB_IMAGE=self.images[0],
                         REDIS_KEY_PREFIX=self.prefix, PUBLIC_BASE_URL=self.url,
                         WEB_PORT=self.web, GITEA_PORT=self.git, MAILPIT_PORT=self.mail)
        lines = self.file.read_text().splitlines()
        self.file.write_text("".join(f"{k}={overrides.get(k, v)}\n"
                                     for k, v in (line.split("=", 1) for line in lines if "=" in line)))

    def compose(self, *args, **kwargs):
        return docker("compose", "-p", self.name, "--env-file", str(self.file), "-f", "compose.yaml",
                      "-f", "deploy/demo.yaml", "--profile", "demo", *args, action=f"compose {args[0]}", **kwargs)

    def execute(self, *args, **kwargs):
        return self.compose("exec", "-T", *args, **kwargs)

    def isolated(self):
        config = json.loads(self.compose("config", "--format", "json"))
        services = config["services"]
        check(config["name"] == self.name and config["networks"]["default"]["internal"],
              "Expected private demo project")
        for group in ("volumes", "networks"):
            for key, entry in config[group].items():
                check(not entry.get("external") and entry["name"] == f"{self.name}_{key}",
                      "Refusing shared network or volume")
        for key, item in services.items():
            check(not item.get("container_name") and not item.get("network_mode"), "Unsafe service")
            for mount in item.get("volumes", []):
                if mount["type"] != "volume":
                    check(key == "mock-model" and mount["read_only"] and
                          Path(mount["source"]).resolve() == Path("deploy/mock.py").resolve(),
                          "Unexpected host mount")
        check({(k, p["host_ip"], int(p["published"])) for k, v in services.items()
               for p in v.get("ports", [])} == {("web", HOST, self.web), ("gitea", HOST, self.git),
                                                  ("mailpit", HOST, self.mail)}, "Unexpected ports")
        for name in ("api", "worker"):
            env = services[name]["environment"]
            check(env["APP_PROFILE"] == "demo" and env["DB_HOST"] == "postgres"
                  and env["REDIS_HOST"] == "redis" and env["REDIS_KEY_PREFIX"] == self.prefix
                  and env["SMTP_HOST"] == "mailpit" and env["PUBLIC_BASE_URL"] == self.url
                  and env["HOOK_BASE_URL"] == "http://web:8080"
                  and env["MODEL_BASE_URL"] == "http://mock-model:8000/v1", "Unsafe demo endpoints")
        check(services["api"]["environment"]["DEMO_GITEA_PORT"] == str(self.git),
              "Gitea OAuth browser port mismatch")
        check(all(services[k]["image"] == self.images[0] for k in ("api", "worker", "migrate"))
              and services["web"]["image"] == self.images[1], "Unexpected application image")
        check(not self.compose("ps", "-aq") and not self.tags(), "Project already exists")
        for kind in ("volume", "network"):
            check(not docker(kind, "ls", "-q", "--filter", "name=" + self.name),
                  "Resources already exist")

    def tags(self):
        return [tag for tag in self.images if docker("image", "ls", "-q", tag)]

    def workers(self):
        ids = self.compose("ps", "-q", "--status", "running", "worker").splitlines()
        check(len(set(ids)) == 2, "Expected two running worker containers")
        return ids

    def sql(self, query):
        return self.execute("postgres", "sh", "-ec",
                            'psql -XqAt -U "$POSTGRES_USER" -d "$POSTGRES_DB" -v ON_ERROR_STOP=1',
                            data="BEGIN READ ONLY; " + query + "; ROLLBACK;")

    def start(self):
        print(f"Building {self.name} with two workers", flush=True)
        self.compose("up", "-d", "--build", "--wait", "--wait-timeout", "180", "--scale", "worker=2")
        for service, target, port in (("web", 8080, self.web), ("gitea", 3000, self.git),
                                      ("mailpit", 8025, self.mail)):
            check(self.compose("port", service, str(target)) == f"{HOST}:{port}", "Port mismatch")
        self.workers()
        db = self.sql("SHOW server_version; SELECT version FROM _sqlx_migrations WHERE success ORDER BY 1")
        redis = self.execute("redis", "redis-server", "--version").split()[2]
        expected = sorted(int(p.name.split("_", 1)[0]) for p in Path("backend/migrations").glob("*.sql"))
        check(bool(expected) and db.splitlines()[1:] == list(map(str, expected)), "Migration history mismatch")
        print(f"PostgreSQL {db.splitlines()[0]}, migrations {db.splitlines()[1:]}, Redis {redis}", flush=True)

    def clean(self):
        self.compose("down", "-v", "--timeout", "10")
        for tag in self.tags():
            docker("image", "rm", tag)
        self.isolated()
        print(f"Removed {self.name} containers, volumes, networks and application tags", flush=True)


@contextlib.contextmanager
def project():
    check(len(sys.argv) == 1, "No external options are accepted")
    check(Path.cwd() == Path(__file__).resolve().parents[1], "Run from the repository root")
    check(docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}").startswith("unix://"),
          "A local Docker socket is required")
    print(platform.system(), platform.machine(), "Python", platform.python_version(),
          "Docker", docker("version", "--format", "{{.Server.Version}}"),
          "Compose", docker("compose", "version", "--short"), flush=True)
    with tempfile.TemporaryDirectory(prefix="rhverify-") as folder:
        demo = Demo(folder)
        demo.isolated()
        try:
            demo.start()
            yield demo
        finally:
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            demo.clean()


class Client:
    """Use fixed loopback destinations. Never follow a redirect automatically."""
    def __init__(self, port, auth=None):
        self.port = port
        self.cookies = SimpleCookie()
        self.auth = auth

    def request(self, path, payload=None, method=None, expected=(200, 201, 204), form=False):
        method = method or ("GET" if payload is None else "POST")
        headers = {"Origin": f"http://{HOST}:{self.port}"}
        if self.cookies:
            headers["Cookie"] = self.cookies.output(header="", sep="; ").strip()
        if self.auth:
            headers["Authorization"] = self.auth
        data = None
        if payload is not None:
            headers["Content-Type"] = "application/x-www-form-urlencoded" if form else "application/json"
            data = (urlencode(payload) if form else json.dumps(payload)).encode()
        with contextlib.closing(http.client.HTTPConnection(HOST, self.port, timeout=30)) as conn:
            conn.request(method, path, data, headers)
            res = conn.getresponse()
            body = res.read()
            for name, value in res.getheaders():
                if name.lower() == "set-cookie":
                    self.cookies.load(value)
            check(res.status in expected, f"{method} {path.partition('?')[0]} HTTP {res.status}")
            return body.decode(), res.getheader("Location")

    def api(self, path, *args, **kwargs):
        body, _ = self.request("/api/v1" + path, *args, **kwargs)
        return json.loads(body or "null")

    def items(self, path):
        page = self.api(path)
        check(page["total"] == len(page["items"]), "Unexpected pagination")
        return page["items"]


def message_text(demo, email):
    mail = Client(demo.mail)
    message = wait("account mail", lambda: next(
        (m for m in mail.api("/messages")["messages"] if m["To"][0]["Address"] == email), None))
    raw, _ = mail.request("/api/v1/message/" + message["ID"] + "/raw")
    return message_from_string(raw, policy=policy.default).get_body().get_content()


def account(demo, name):
    hub = Client(demo.web)
    admin = name == "platform"
    email = name + "@example.test"
    credentials = dict(email=email, password=secrets.token_hex(24))
    if admin:
        demo.execute("api", "reviewhub", "init-admin", email, data=credentials["password"] + "\n")
    else:
        hub.api("/auth/register", credentials)
        content = message_text(demo, email)
        code = re.search(r"\b[0-9]{8}\b", content)
        check(code, "Expected eight-digit verification code")
        hub.api("/auth/verify", dict(email=email, code=code[0]))
    user = hub.api("/auth/login", credentials)
    check(user["is_admin"] == admin and hub.api("/me")["id"] == user["id"], "Login mismatch")
    return hub


def gitea_user(demo, name):
    password = secrets.token_hex(24)
    demo.execute("gitea", "sh", "-ec", 'read -r pw; gitea admin user create --username "$1" '
                 '--email "$1@example.test" --password "$pw" --must-change-password=false',
                 "sh", name, data=password + "\n")
    basic = base64.b64encode(f"{name}:{password}".encode()).decode()
    return Client(demo.git, "Basic " + basic), password


def install(hub, git, iid, path, external):
    conf = dict(instance_id=iid, external_id=external, mode="team")
    probe = hub.api("/repos/preflight", conf)
    check(probe["ready"] and probe["protection"]["strict"] is False, "Gitea preflight failed")
    repo = hub.api("/repos", conf)
    rid = repo["id"]
    check(repo["path"] == path and repo["status"] == "active" and repo["strict"] is False
          and WARNING in repo["warning"], "Repository not active in report-only mode")
    root = f"/repos/{rid}"
    check(hub.api("/repos", conf)["id"] == rid, "Repository was duplicated")
    hub.api(root + "/hook/ensure", {})
    hook = hub.api(root + "/hook")
    hooks = git.api(f"/repos/{path}/hooks")
    check(len(hooks) == 1 and hooks[0]["id"] == hook["remote_id"] and hooks[0]["active"]
          and hooks[0]["config"]["url"] == hook["endpoint"]
          and hook["endpoint"].startswith("http://web:8080/hooks/gitea/")
          and {"push", "pull_request"} <= set(hooks[0]["events"]), "Webhook mismatch")
    hub.api(root + "/hook/test", {})
    wait("signed Gitea test delivery", lambda: hub.api(root + "/hook")["verified_at"] not in
         (None, hook["verified_at"]))
    check(all(d["verified"] and not d["accepted"] for d in hub.items(root + "/deliveries")),
          "Unexpected review triggered by hook test")
    return rid, hook["endpoint"]


def delivery(hub, repo, kind):
    def completed():
        accepted = [d for d in hub.items(repo + "/deliveries") if d["accepted"] and d["kind"] == kind]
        if not accepted:
            return None
        check(len(accepted) == 1 and accepted[0]["verified"] and accepted[0]["job_id"],
              f"Unexpected {kind} delivery count or signature")
        row = accepted[0]
        check(row["job_status"] != "dead", f"{kind} event reached dead letters")
        return row if row["job_status"] == "done" else None
    return wait(f"Gitea {kind} and worker", completed)


def report(hub, repo, sha, agent, event=None, number=None, old=None, version=1):
    stages = ["commit", "pr"] if number else ["commit"]

    def ready():
        rows = [r for r in hub.items(repo + "/runs") if r["sha"] == sha and r["current"] and r["number"] == number
                and r["snapshot_id"] != old]
        if not rows or any(r["status"] == "PENDING" or r["gate"] == "PENDING" for r in rows):
            return None
        check(sorted(r["stage"] for r in rows) == stages, "Unexpected stages in snapshot")
        return rows

    rows = wait("completed reports and final writeback", ready)
    for row in rows:
        check(row["agent_version_id"] == agent and row["policy_version"] == version
              and row["snapshot_id"] == rows[0]["snapshot_id"]
              and row["mode"] == ("required" if row["stage"] == "pr" else "hint"),
              "Wrong SHA, agent or policy")
        if event:
            check(row["delivery_id"] == event["id"], "Report does not link to signed delivery")
        check(row["status"] == "DONE" and row["gate"] == "ALLOWED", "Unexpected task state or gate")
        check(row["decision"] == "PASS" and row["summary"] == MODEL and row["input_digest"]
              and row["usage"]["total_tokens"] == 0 and row["usage"]["attempts"] == 1
              and any(e["source"] == "demo" and e["entry"] == sha for e in row["evidence"]),
              f"Expected demo PASS and SHA evidence on {sha[:10]}")
    writes = [w for w in hub.items(repo + "/writebacks") if w["snapshot_id"] == rows[0]["snapshot_id"]]
    check(sorted(w["purpose"] for w in writes) == ["pending", "summary"] and
          all(w["status"] == "SENT" and w["attempts"][-1]["status"] == "SENT" for w in writes),
          "Expected pending and summary writebacks")
    summary = next(w for w in writes if w["purpose"] == "summary")
    if number:
        gate = hub.api(f"{repo}/pulls/{number}/gate")
        check(gate["strict"] is False and WARNING in gate["protection"] and gate["verified"]
              and gate["id"] == rows[0]["snapshot_id"] and gate["head"] == sha
              and gate["gate"] == "ALLOWED", "Expected verified local decision, strict=false")
    else:
        check(not summary["remote_id"] and "降级" in summary["last_error"], "Commit fallback missing")
    return rows, summary


def remote(demo, hub, git, path, sha, rows, summary, number=None):
    context = "reviewhub/" + (f"pr-{number}" if number else "commit")
    states = git.api(f"/repos/{path}/commits/{sha}/statuses?sort=recentupdate")
    statuses = [s for s in states if s["context"] == context]
    statuses.sort(key=lambda s: s["id"], reverse=True)
    check(len(statuses) >= 2 and [s.get("status", s.get("state")) for s in statuses[:2]]
          == ["error", "pending"] and "ALLOWED" in statuses[0]["description"]
          and WARNING in statuses[0]["description"], "Unexpected Gitea report-only checks")
    link = statuses[0]["target_url"]
    run = next((r for r in rows if link == demo.url + "/api/v1/runs/" + r["id"]), None)
    check(run and hub.api("/runs/" + run["id"])["snapshot"]["head"] == sha, "Bad report link")
    if number:
        comments = git.api(f"/repos/{path}/issues/{number}/comments")
        check(len(comments) == 1 and comments[0]["user"]["login"] == "rhbot"
              and str(comments[0]["id"]) == summary["remote_id"]
              and all(word in comments[0]["body"] for word in
                      (summary["marker"], sha, link, MODEL, "PASS", "ALLOWED", WARNING)),
              "Missing or duplicate Gitea summary")
    check(all(s["creator"]["login"] == "rhbot" for s in statuses), "Unexpected check author")
    return [s["id"] for s in statuses]


def bind(demo, admin, hub, git, password, iid):
    callback = f"/api/v1/auth/oauth/{iid}/callback"
    app = git.api("/user/applications/oauth2", dict(name="ReviewHub", confidential_client=True,
                                                   redirect_uris=[demo.url + callback]))
    admin.api(f"/git-instances/{iid}/oauth", dict(client_id=app["client_id"],
                                               client_secret=app["client_secret"]), "PUT")
    browser = Client(demo.git)
    login, _ = browser.request("/user/login")
    csrf = re.search('name="_csrf" value="([^"]+)"', login)[1]
    browser.request("/user/login", dict(_csrf=csrf, user_name="author", password=password),
                    form=True, expected=(302, 303))
    url = hub.api(f"/auth/oauth/{iid}/bind", {})["authorization_url"]
    target = urlsplit(url)
    check(target.scheme == "http" and target.netloc == f"{HOST}:{demo.git}"
          and target.path == "/login/oauth/authorize" and not target.fragment, "Unexpected OAuth URL")
    page, _ = browser.request(target.path + "?" + target.query)
    fields = dict(re.findall(r'<input[^>]*name="([^"]+)"[^>]*value="([^"]*)"', page))
    fields = {key: unescape(value) for key, value in fields.items()}
    check(fields.get("redirect_uri") == demo.url + callback, "Unexpected OAuth redirect URI")
    fields["granted"] = "true"
    _, redirect = browser.request("/login/oauth/grant", fields, form=True, expected=(302, 303))
    check(redirect.startswith(demo.url + callback + "?"), "Gitea did not return to this demo")
    hub.request(redirect[len(demo.url):], expected=(303,))
    identities = hub.items("/me/identities")
    check(len(identities) == 1 and identities[0]["instance_id"] == iid
          and identities[0]["external_id"] == str(git.api("/user")["id"]), "Wrong OAuth identity")
    print("Gitea OAuth binding verified by immutable author ID", flush=True)


def push_commit(demo, password, name):
    # Git runs in the disposable Gitea container. No host config, keychain or working tree.
    return demo.execute("gitea", "sh", "-ec", """
        read -r GIT_PASSWORD
        export GIT_PASSWORD GIT_TERMINAL_PROMPT=0
        export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=credential.helper
        export GIT_CONFIG_VALUE_0='!f() { echo username=author; echo "password=$GIT_PASSWORD"; }; f'
        dir=$(mktemp -d)
        git clone -q http://127.0.0.1:3000/author/$1.git "$dir"
        cd "$dir"
        git checkout -qb topic
        echo "ReviewHub demo" > demo.txt
        git add demo.txt
        git -c user.email=author@example.test -c user.name=author commit -qm demo
        git push -q origin topic
        git rev-parse HEAD
    """, "sh", name, data=password + "\n")


def run(demo):
    public = Client(demo.web)
    check("<html" in public.request("/")[0].lower() and json.loads(public.request("/health/live")[0])["live"],
          "Web entry point or liveness failed")
    check(public.api("/auth/config")["registration_mode"] == "open", "Demo registration disabled")
    public.api("/me", expected=(401,))
    check('name="user_name"' in Client(demo.git).request("/user/sign_up")[0], "Gitea registration disabled")
    ready = json.loads(public.request("/health/ready")[0])
    check(all(ready[k] for k in ("ready", "postgres", "migrations", "redis")) and not ready["paused"],
          "Readiness failed")
    admin, hub, guest = (account(demo, name) for name in ("platform", "owner", "guest"))
    git, password = gitea_user(demo, "author")
    bot, _ = gitea_user(demo, "rhbot")
    print("Three ReviewHub sessions, Gitea", git.api("/version")["version"], flush=True)
    projects = {}
    for name in ("alpha", "beta"):
        r = git.api("/user/repos", dict(name=name, auto_init=True, private=True, default_branch="main"))
        path = r["full_name"]
        projects[path] = str(r["id"])
        git.api(f"/repos/{path}/collaborators/rhbot", dict(permission="admin"), "PUT")
    demo.execute("gitea", "gitea", "manager", "flush-queues")
    token = bot.api("/users/rhbot/tokens", dict(name="demo", scopes=[
        "read:user", "write:repository", "write:issue"]))["sha1"]
    sid = hub.api("/spaces", dict(name="Demo team"))["id"]
    iid = hub.api("/git-instances", dict(space_id=sid, provider="gitea", base_url=GITEA, token=token))["id"]
    check(projects == {r["path"]: r["external_id"] for r in hub.items(f"/git-instances/{iid}/repos")},
          "Expected both private repositories to be selectable")
    email = "platform@example.test"
    invite = hub.api(f"/spaces/{sid}/invitations", dict(email=email, role="observer"))
    token = re.search(r"invite_token=([a-f0-9]{64})", message_text(demo, email))[1]
    admin.api("/invitations/" + invite["id"] + "/accept", dict(token=token))
    admin.api(f"/repos?space_id={sid}", expected=(403,))
    bind(demo, admin, hub, git, password, iid)
    agent = next(a["latest_version_id"] for a in hub.items("/agents?space_id=" + sid)
                 if a["builtin"] == "quality" and a["active"])
    path = "author/alpha"
    a, hook_a = install(hub, git, iid, path, projects[path])
    repo = "/repos/" + a
    cfg = dict(commit_mode="latest", exceptions=False, approvers=[], branches=[],
               bindings=[dict(agent_version_id=agent, commit="hint", pr="required", premerge="off")])
    hub.api(repo + "/policies", dict(version=0, config=cfg), "PUT")
    original = hub.api(repo + "/policies")
    b, hook_b = install(hub, git, iid, "author/beta", projects["author/beta"])
    other = "/repos/" + b
    copied = hub.api(other + "/policies/copy", dict(source_repo_id=a, version=0))
    check(a != b and hook_a != hook_b and copied["config"] == original["config"], "Copy failed")
    cfg["commit_mode"] = "each"
    hub.api(other + "/policies", dict(version=1, config=cfg), "PUT")
    check(hub.api(other + "/policies")["config"]["commit_mode"] == "each"
          and hub.api(repo + "/policies") == original, "Policies were not isolated")
    guest.api(repo + "/policies", expected=(403,))
    print("Two private repositories, signed hook tests and independent policies", flush=True)

    head = push_commit(demo, password, "alpha")
    check(git.api(f"/repos/{path}/branches/topic")["commit"]["id"] == head, "Wrong Git tip")
    push = delivery(hub, repo, "push")
    rows, summary = report(hub, repo, head, agent, push)
    check(len(remote(demo, hub, git, path, head, rows, summary)) == 2, "Extra commit checks")
    print("Push", head[:10], "commit check and report verified", flush=True)

    pull = git.api(f"/repos/{path}/pulls", dict(title="Demo change", base="main", head="topic"))
    number = pull["number"]
    event = delivery(hub, repo, "pull")
    rows, summary = report(hub, repo, head, agent, event, number)
    ids = remote(demo, hub, git, path, head, rows, summary, number)
    check(len(ids) == 2, "Unexpected PR checks")
    guest.api("/runs/" + rows[0]["id"], expected=(403,))
    print("PR", number, "comment", summary["remote_id"], "cross-space 403, strict=false", flush=True)
    hub.api(repo + "/deliveries/" + event["id"] + "/replay", dict(replays=0))
    replay = delivery(hub, repo, "pull")
    check(replay["replays"] == 1 and replay["job_id"] != event["job_id"], "Replay was not processed")
    check(len(hub.items(repo + "/runs")) == 3 and len(hub.items(repo + "/writebacks")) == 4
          and ids == remote(demo, hub, git, path, head, rows, summary, number), "Replay duplicated work")

    hub.api("/runs/" + rows[0]["id"] + "/retry", {})
    new, updated = report(hub, repo, head, agent, number=number, old=rows[0]["snapshot_id"])
    check(updated["id"] != summary["id"] and updated["remote_id"] == summary["remote_id"],
          "New summary did not reuse the existing comment ID")
    checks = remote(demo, hub, git, path, head, new, updated, number)
    check(checks[2:] == ids, "Unexpected repeated Gitea checks")
    check(not hub.items(other + "/runs") and not hub.items(other + "/writebacks"),
          "Reports or writes leaked into second repository")
    print("Replay deduplicated, new review reused PR comment", flush=True)
    first = git.api("/repos/author/beta/branches/main")["commit"]["id"]
    last = push_commit(demo, password, "beta")
    event_b = delivery(hub, other, "push")
    counterparts = hub.items(other + "/runs")
    check(first != last and len(counterparts) == 2 and {r["sha"] for r in counterparts} == {first, last},
          "Expected old and new SHA in beta's single new-branch delivery")
    meta = git.api(f"/repos/author/beta/git/commits/{first}")
    tree = git.api("/repos/author/beta/git/trees/" + meta["commit"]["tree"]["sha"])
    check(not meta["parents"] and len(tree["tree"]) == 1 and tree["tree"][0]["size"] > 0
          and tree["tree"][0]["path"].lower().startswith("readme"), "Expected nonempty root commit")
    diff, _ = git.request(f"/api/v1/repos/author/beta/git/commits/{first}.diff", expected=(200,))
    check("\ndiff --git " in diff and "\n@@ " in diff, "Expected root patch after Gitea commit header")
    print(f"beta root diff HTTP 200, {len(diff.encode())} bytes, patch offset {diff.index('diff --git ')}")
    for sha in (first, last):
        runs, writeback = report(hub, other, sha, agent, event_b, version=2)
        check(len(remote(demo, hub, git, "author/beta", sha, runs, writeback)) == 2, "Extra beta checks")
        print("beta", sha[:10], runs[0]["decision"], runs[0]["gate"], flush=True)
    all_runs = hub.items(repo + "/runs") + hub.items(other + "/runs")
    check(len(all_runs) == 7 and all(r["decision"] == "PASS" for r in all_runs)
          and sum(not r["current"] for r in all_runs) == 2, "Missing history or unexpected reports")
    print("7 reports, 7 demo PASS, 2 historical, 0 tokens, duration_ms =",
          sum(r["duration_ms"] for r in all_runs), flush=True)
    queue(demo, admin, hub, [repo, other], event["job_id"])


def queue(demo, admin, hub, repos, original_job):
    def drained():
        metrics = admin.api("/metrics")
        check(metrics["streams"] is not None and not metrics["streams"]["dead"], "Dead letters")
        return not metrics["queue"] and not any(metrics["streams"].values())

    wait("empty Outbox and Redis Streams", drained)
    jobs = {}
    counts = []
    for worker in demo.workers():
        before = len(jobs)
        for line in docker("logs", worker, stderr=True).splitlines():
            fields = json.loads(line)["fields"]
            if fields.get("message") == "task finished" and fields["status"] == "done":
                check(fields["task_id"] not in jobs, "Duplicate completion")
                jobs[fields["task_id"]] = fields["stage"]
        counts.append(len(jobs) - before)
    check(min(counts) > 0, "Both worker processes must finish real jobs")
    stored = demo.sql("SELECT id,kind FROM outbox_events WHERE status='done'")
    check(dict(line.split("|") for line in stored.splitlines()) == jobs,
          "Worker task IDs differ from completed Outbox rows")
    stages = Counter(jobs.values())
    check(stages["reviews"] == 7 and stages["writebacks"] == 10 and stages["events"] >= 5,
          "Unexpected task counts")
    check(jobs.get(original_job) == "events", "Original PR event missing")
    for repo in repos:
        for item in hub.items(repo + "/deliveries"):
            if item["accepted"]:
                check(jobs.get(item["job_id"]) == "events", "Missing event worker")
        for w in hub.items(repo + "/writebacks"):
            check(jobs.get(w["attempts"][-1]["job_id"]) == "writebacks", "Missing writeback worker")
    for kind in STREAMS:
        key = demo.prefix + ":stream:" + kind
        info = demo.execute("redis", "sh", "-ec",
                            'export REDISCLI_AUTH="$REDIS_PASSWORD"; redis-cli --json XINFO GROUPS "$1"; '
                            'redis-cli --json XINFO STREAM "$1"', "sh", key)
        groups, stream = map(json.loads, info.splitlines())
        group = groups[0]
        check(group["name"] == "reviewhub-v1" and group["consumers"] >= 2
              and group["pending"] == group["lag"] == stream["length"] == 0
              and stream["entries-added"] >= stages[kind], f"Redis {kind} group mismatch")
        print(f"{kind}: entries={stream['entries-added']} consumers={group['consumers']} pending=lag=0")
    print(f"Completed tasks per worker: {counts}, by stage: {dict(stages)}", flush=True)


if __name__ == "__main__":
    def stop(*_):
        raise SystemExit(143)

    signal.signal(signal.SIGTERM, stop)
    start = time.monotonic()
    try:
        with project() as deployment:
            run(deployment)
    except Failure as error:
        sys.exit(f"FAIL: {error}")
    except Exception as error:
        # Avoid leaking credentials in tracebacks or third-party error responses.
        import traceback
        line = traceback.extract_tb(error.__traceback__)
        where = next(f.lineno for f in reversed(line) if f.filename == __file__)
        sys.exit(f"FAIL: {type(error).__name__} at verify-demo.py:{where}")
    print(f"PASS in {time.monotonic() - start:.1f}s (demo model, strict=false)")
