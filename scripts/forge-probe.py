#!/usr/bin/env python3
"""Only creates new ephemeral test resources. No existing Git URL/credentials accepted."""
import base64
import contextlib
import hashlib
import hmac
import http.cookiejar
import http.server
import json
import os
import re
import secrets
import subprocess
import socket
import threading
import time
import urllib.error
import urllib.request

FORGEJO = os.getenv("FORGEJO_INTEGRATION") == "1"
PROVIDER = "forgejo" if FORGEJO else "gitea"
IMAGE = "codeberg.org/forgejo/forgejo:15.0.15-rootless" if FORGEJO else "gitea/gitea:1.25.3-rootless"
actor = "rhlab"
repo = "sample"
path = f"/repos/{actor}/{repo}"
secret = secrets.token_hex(32)
hooks = []
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())


def docker(*args):
    result = subprocess.run(["docker", *args], text=True, stdout=subprocess.PIPE)
    if result.returncode:
        raise RuntimeError("Docker command failed")
    return result.stdout.strip()


@contextlib.contextmanager
def container(image, port, env):
    name = "rh-forge-" + secrets.token_hex(6)
    flags = [arg for k, v in env.items() for arg in ("-e", f"{k}={v}")]
    ident = docker("run", "--rm", "--pull=never", "-d", "--name", name, "-p",
                   f"127.0.0.1::{port}", *flags, image)
    try:
        yield ident, docker("port", ident, str(port)).split(":")[-1]
    finally:
        docker("stop", "-t", "3", ident)


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        raw = self.rfile.read(int(self.headers["content-length"]))
        digest = hmac.digest(secret.encode(), raw, hashlib.sha256).hex()
        if not hmac.compare_digest(digest, self.headers.get(f"X-{PROVIDER}-Signature", "")):
            self.send_error(403)
            return
        body = json.loads(raw)
        event = self.headers.get(f"X-{PROVIDER}-Event")
        hooks.append((event, body))
        print("HMAC verified", event, self.headers.get(f"X-{PROVIDER}-Event-Type"),
              body.get("action"), "commits", len(body.get("commits", [])), flush=True)
        self.send_response(204)
        self.end_headers()


def api(endpoint, payload=None, method=None):
    data = None if payload is None else json.dumps(payload).encode()
    req = urllib.request.Request(url + "/api/v1" + endpoint, data,
                                 {"Authorization": auth, "Content-Type": "application/json"}, method=method)
    try:
        with opener.open(req, timeout=15) as r:
            return json.loads(r.read() or b"null")
    except urllib.error.HTTPError as exc:
        raise RuntimeError(f"{method or req.get_method()} {endpoint} HTTP {exc.code}") from None


def merge_box(password):
    browser = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                                          urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    page = browser.open(url + "/user/login").read().decode()
    csrf = re.search('name="_csrf" value="([^"]+)"', page)[1]
    data = urllib.parse.urlencode(dict(_csrf=csrf, user_name=actor, password=password))
    browser.open(url + "/user/login", data.encode())
    def box(number=1):
        for _ in range(35):
            raw = browser.open(url + f"/{actor}/{repo}/pulls/{number}/merge_box").read().decode()
            if "Checking for merge conflicts" not in raw:
                break
            time.sleep(0.4)
        clean = " ".join(re.sub("<[^>]+>", " ", raw).split())
        flag = re.search(r"'canMergeNow':\s*(true|false)", raw)[1]
        assert (flag == "true") == ("can be merged automatically" in clean)
        print("Merge box", clean.split("const ")[0][:220], flag,flush=True)
        return clean
    return box


def file(branch, name, start=None):
    obj = dict(branch=branch, content=base64.b64encode(name.encode()).decode(), message=name)
    if start:
        obj.update(branch=start, new_branch=branch)
    return api(path + "/contents/" + name, obj)["commit"]["sha"]


def prepare_roots(ident, token):
    # Use only this invocation's container, repository and one-use credentials.
    script = r"""cd /tmp
git clone --quiet http://127.0.0.1:3000/rhlab/sample.git roots
cd roots
git config user.name lab
git config user.email lab@example.invalid
for b in empty binary nested large; do
 git checkout -q --orphan "$b"
 git rm -q -rf --ignore-unmatch .
 if [ "$b" = binary ]; then printf "abc\000x" > blob; fi
 if [ "$b" = nested ]; then mkdir dir; printf "go" > dir/name; printf "text\r\n" > "test file"; fi
 if [ "$b" = large ]; then head -c 270000 /dev/zero | tr '\000' 'x' > huge; fi
 git add .
 git commit -q --allow-empty -m "$b"
done
git -c 'credential.helper=!f() { echo username=rhlab; echo password=$LAB_TOKEN; }; f' push --quiet origin empty binary nested large
"""
    subprocess.run(["docker", "exec", "-i", ident, "sh", "-eu"],
                   input=f"export LAB_TOKEN={token}\n" + script, text=True, check=True)


def run():
    callback = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=callback.serve_forever, daemon=True).start()
    cfg = {"GITEA__security__INSTALL_LOCK": "true",
           "GITEA__server__DISABLE_SSH": "true", "GITEA__database__DB_TYPE": "sqlite3",
           "GITEA__service__DISABLE_REGISTRATION": "true",
           "GITEA__webhook__ALLOWED_HOST_LIST": "host.docker.internal",
           "GITEA__webhook__DELIVER_TIMEOUT": "4", "GITEA__repository__DEFAULT_BRANCH": "main"}
    if FORGEJO:
        cfg = {k.replace("GITEA__", "FORGEJO__"): v for k, v in cfg.items()}
    with container(IMAGE, 3000, cfg) as (ident, port):
        global url, auth
        url, auth = "http://127.0.0.1:" + port, ""
        for _ in range(80):
            try:
                print("Version", api("/version"), flush=True)
                break
            except (OSError, RuntimeError):
                time.sleep(0.5)
        else:
            raise RuntimeError("Gitea startup failed")
        password = secrets.token_hex(20)
        docker("exec", ident, PROVIDER, "admin", "user", "create", "--username", actor,
               "--email", "lab@example.invalid", "--password", password, "--must-change-password=false")
        auth = "Basic " + base64.b64encode(f"{actor}:{password}".encode()).decode()
        restricted = api(f"/users/{actor}/tokens", {"name": "limited", "scopes": ["read:user", "read:repository"]})["sha1"]
        token = api(f"/users/{actor}/tokens", {"name": "lab", "scopes": ["all"]})["sha1"]
        human_pass = secrets.token_hex(20)
        docker("exec", ident, PROVIDER, "admin", "user", "create", "--username", "human",
               "--email", "human@example.invalid", "--password", human_pass, "--must-change-password=false")
        auth = "Basic " + base64.b64encode(f"human:{human_pass}".encode()).decode()
        human = api("/users/human/tokens", {"name": "human", "scopes": ["all"]})["sha1"]
        auth = "token " + token
        project = api("/user/repos", dict(name=repo, auto_init=True, default_branch="main"))
        if FORGEJO or os.getenv("FORGE_INTEGRATION"):
            prepare_roots(ident, token)
        permission = api(path + "/collaborators/" + actor + "/permission")
        print("Temporary repo", project["full_name"], project["permissions"], "owner permission",
              permission.get("permission"), "owner id", permission.get("user", {}).get("id"), flush=True)
        hook = api(path + "/hooks", {"type": PROVIDER, "active": True,
                   "config": {"url": f"http://host.docker.internal:{callback.server_port}/test",
                              "content_type": "json", "secret": secret},
                   "events": ["push", "pull_request", "issue_comment", "pull_request_comment"]})
        print("Hook", hook["id"], hook["events"], flush=True)
        api(path + "/hooks/1/tests", method="POST")
        base = api(path + "/branches/main")["commit"]["id"]
        head = file("topic", "change", "main")
        api(path + "/pulls", dict(title="test", base="main", head="topic"))
        c = api(path + "/issues/1/comments", {"body": "v1"})
        c = api(path + f"/issues/comments/{c['id']}", {"body": "v2"}, "PATCH")
        print("Edited", c["id"], c["body"], "base", base[:10], "head", head[:10], flush=True)
        api(path + "/branches", dict(old_branch_name="main", new_branch_name="release"))
        api(path + "/pulls", dict(title="test2", base="release", head="topic"))
        api(path + "/branch_protections", {"rule_name": "main", "branch_name": "main",
            "enable_push": True, "enable_status_check": True, "status_check_contexts": ["reviewhub/gate"],
            "block_on_outdated_branch": True, "block_admin_merge_override": True})
        if FORGEJO:
            file("main", "newbase")
            time.sleep(2)
            integration(ident, port, token, restricted, human)
            return
        box = merge_box(password)
        time.sleep(1)
        for state in ("failure", "success"):
            api(path + "/statuses/" + head, dict(context="reviewhub/gate", state=state))
            print("State", state, flush=True)
            text = box()
            assert ("Some required checks" if state == "failure" else "can be merged automatically") in text
        assert "All checks were successful" in box(2)
        new = file("main", "newbase")
        time.sleep(5)
        print("Target moved", new[:10], flush=True)
        assert "outdated" in box()
        assert "can be merged automatically" in box(2)
        print("Recorded", len(hooks), "verified deliveries", flush=True)
        assert any(e == "issue_comment" and b.get("action") == "created" for e, b in hooks)
        if FORGEJO or os.getenv("FORGE_INTEGRATION"):
            integration(ident, port, token, restricted, human)


def integration(gitea, port, token, restricted, human):
    with container("postgres:16-alpine", 5432,
                   {"POSTGRES_PASSWORD": (dbpass := secrets.token_hex(24)), "POSTGRES_DB": "forge"}) as (pg, dbport):
        docker("exec", pg, "sh", "-c", "for i in $(seq 1 90); do pg_isready -U postgres -d forge -h 127.0.0.1 >/dev/null && exit 0; sleep 0.3; done; exit 1")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            callback = sock.getsockname()[1]
        env = dict(os.environ, APP_PROFILE="demo", HOOK_BASE_URL="",
                   PUBLIC_BASE_URL=f"http://host.docker.internal:{callback}",
                   APP_MASTER_KEY=secrets.token_hex(32), SESSION_SECRET=secrets.token_hex(32),
                   FORGE_TEST_PG_PORT=dbport, FORGE_TEST_DB_PASSWORD=dbpass, FORGE_TEST_TOKEN=token, FORGE_TEST_READ=restricted,
                   FORGE_TEST_PORT=port, FORGE_TEST_CONTAINER=gitea, FORGE_TEST_HUMAN=human)
        env["RUSTUP_HOME"] = os.path.abspath(".local/rustup")
        env["CARGO_HOME"] = os.path.abspath(".local/cargo")
        env["PATH"] = env["CARGO_HOME"] + "/bin:" + env["PATH"]
        subprocess.run(["cargo","test","--locked","-p","forge","live_gitea","--","--ignored","--nocapture"],
                       env=env, cwd="backend", check=True)
        if FORGEJO:
            assert any(event == "push" for event, _ in hooks)
            return
        pushes = [b for event,b in hooks if event=="push" and b.get("total_commits")==25]
        assert len(pushes)==1 and len(pushes[0]["commits"]) < 25
        print("Push total=25, payload count", len(pushes[0]["commits"]))


if __name__ == "__main__":
    run()
