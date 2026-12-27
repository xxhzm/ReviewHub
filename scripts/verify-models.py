#!/usr/bin/env python3
"""Isolated ReviewHub model billing checks. No real keys, remote model calls or payments."""
import contextlib
from concurrent.futures import ThreadPoolExecutor
import datetime
import json
import os
from pathlib import Path
import runpy
import secrets
import signal
import sys
import tempfile
import threading
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = Path(__file__).resolve().parents[1]
BRIDGE = runpy.run_path(str(ROOT / "scripts/verify-bridge.py"))
Fixture, Client, BIN, HOST, check, wait, Failure = (
    BRIDGE[k] for k in ("Fixture", "Client", "BIN", "HOST", "check", "wait", "Failure")
)
PLATFORM = "/system/platform-models"


class Gateway(BaseHTTPRequestHandler):
    """Local protocol fixture. Retain only model, SHA and credential match status."""
    def log_message(self, *args):
        pass

    def do_POST(self):
        size = int(self.headers.get("Content-Length", "0"))
        if self.path != "/v1/chat/completions" or not 0 < size <= 1048576:
            return self.send_error(400)
        body = json.loads(self.rfile.read(size))
        name = body["model"]
        text = body["messages"][-1]["content"]
        sha = "health" if text == "health" else json.loads(text)["sha"]
        server = self.server
        auth = name in server.keys and self.headers.get("Authorization") == "Bearer " + server.keys[name]
        with server.lock:
            server.calls.append((name, sha, auth))
            count = server.calls.count((name, sha, auth))
        if not auth:
            return self.send_error(401)
        if name == "redirect":
            self.send_response(307)
            self.send_header("Location", server.redirect)
            self.end_headers()
            return
        if server.block and count == 1:
            server.started.set()
            server.resume.wait(20)
        result = dict(decision="PASS", summary="local fixture " + name, recommendations=[],
                      evidence=[dict(source="test", entry=sha)])
        malformed = name == "invalid" or (name == "beta" and count == 1)
        raw = json.dumps(dict(choices=[dict(message=dict(content="{}" if malformed else json.dumps(result)))],
                              usage=dict(cost="99.987", currency="USD", total_tokens=17))).encode()
        with contextlib.suppress(BrokenPipeError, ConnectionResetError):
            self.send_response(200)
            self.send_header("Content-Length", str(len(raw)))
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(raw)


class Models(Fixture):
    def gateway(self, *names):
        server = ThreadingHTTPServer((HOST, 0), Gateway)
        server.keys = {k: secrets.token_hex(24) for k in names}
        server.calls = []
        server.lock = threading.Lock()
        server.started = threading.Event()
        server.resume = threading.Event()
        server.block = False
        server.url = f"http://{HOST}:{server.server_port}/v1"
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.cleanup.callback(server.server_close)
        self.cleanup.callback(server.shutdown)
        self.cleanup.callback(server.resume.set)
        return server

    def start(self, *args, env=None):
        child = super().start(*args, env=env)
        if args == (BIN, "worker"):
            self.worker = child
        return child

    def setup(self):
        self.databases()
        self.a = self.gateway("alpha", "invalid", "redirect")
        self.b = self.gateway("beta", "own")
        self.a.redirect = self.b.url + "/chat/completions"
        self.env["MODEL_ALLOWED_URLS"] = self.a.url + ", " + self.b.url
        self.boot()
        self.install()
        self.review("baseline", "unmanaged")
        self.sid = self.sql("SELECT space_id FROM repositories")
        self.company = "/companies/" + self.sid
        self.catalogue = self.company + "/platform-models"
        check(not self.hub.api(self.catalogue)["managed"] and self.sql(
            "SELECT count(*) FROM model_reservations") == "0", "Legacy deployment was billed")

        self.hub.api(PLATFORM, expected=(403,))
        self.hub.api(PLATFORM, {}, expected=(403,))
        self.admin.api(self.catalogue, expected=(403,))
        self.admin.api(self.repo + "/runs", expected=(403,))
        paths = self.admin.api("/openapi.json")["paths"]
        check(all("/api/v1" + p in paths for p in (
            PLATFORM, PLATFORM + "/{id}", "/companies/{sid}/platform-models")), "OpenAPI paths missing")
        self.admin.api("/system/saas", dict(version=1, enabled=True), "PUT")
        self.enroll(self.hub, self.sid)
        self.other_owner = self.tenant(self.fixture_password)
        self.other = self.other_owner.api("/spaces", dict(name="Other tenant"))["id"]
        self.enroll(self.other_owner, self.other)
        self.hub.api("/companies/" + self.other + "/platform-models", expected=(403,))
        self.hub.api("/companies/" + self.other + "/ledger", expected=(403,))
        self.admin.api("/system/saas", dict(version=2, enabled=False), "PUT")
        check(self.hub.api(self.catalogue)["managed"], "Enrolled tenant escaped after global disable")
        self.default = next(row for row in self.hub.items("/agents?space_id=" + self.sid)
                            if row["builtin"] == "quality")
        self.test_path = "/agents/" + self.default["id"] + "/test"
        self.hub.api(self.test_path, dict(sample="no fallback"), expected=(400,))
        print("Legacy behavior, admin boundaries, OpenAPI, enrollment and no environment fallback passed", flush=True)

    def execute(self, query):
        return self.docker("exec", "-i", self.pg, "psql", "-XqAt", "-U", "rh", "-d", "rh",
                           "-v", "ON_ERROR_STOP=1", data=query + ";")

    def enroll(self, client, sid):
        company = "/companies/" + sid
        pending = client.api(company + "/apply", dict(version=client.api(company)["version"],
                                                      company_name="Fixture", contact="fixture@example.test"))
        expiry = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(days=2)
        self.admin.api("/system" + company, dict(version=pending["version"], status="active",
                       repo_limit=3, member_limit=2, billing_mode="metered", expires_at=expiry.isoformat()), "PUT")

    def grant(self, **kwargs):
        self.admin.api("/system" + self.company, dict(version=self.hub.api(self.company)["version"], **kwargs), "PUT")

    def fund(self, amount):
        # Fixture credit in the private database only. No payment endpoint or simulated payment event.
        check(self.execute(f"SELECT saas_post('{self.sid}','topup',gen_random_uuid()::text,{amount},'{{}}')")
              == "t", "Fixture credit failed")

    def balance(self):
        return self.hub.api(self.company)["balance_fen"]

    def calls(self):
        return len(self.a.calls) + len(self.b.calls) + len(self.model.changes)

    def model_spec(self, server, name, price, default=False):
        return dict(name=name, model=name, base_url=server.url, unit_price_fen=price, allow_private=True,
                    is_default=default, enabled=True, api_key=server.keys[name])

    def update(self, row, expected=(200,), **changes):
        data = {k: v for k, v in row.items() if k not in ("configured", "id")}
        data.update(changes)
        return self.admin.api(PLATFORM + "/" + row["id"], data, "PUT", expected=expected)

    def agent(self, name, **draft):
        return self.hub.api("/agents", dict(space_id=self.sid, name=name, draft=draft))

    def publish(self, agent, expected=(200,)):
        return self.hub.api("/agents/" + agent["id"] + "/publish", dict(version=agent["version"]),
                            expected=expected)

    def bind(self, *versions, expected=(200,)):
        path = self.repo + "/policies"
        cfg = dict(commit_mode="latest", exceptions=False, approvers=[], branches=[],
                   bindings=[dict(agent_version_id=v, commit="hint", pr="off", premerge="off") for v in versions])
        self.hub.api(path, dict(version=self.hub.api(path)["version"], config=cfg), "PUT", expected=expected)

    def runs(self, sha, count=1):
        def done():
            rows = [r for r in self.hub.items(self.repo + "/runs") if r["sha"] == sha]
            if len(rows) == count and all(r["status"] == "DONE" for r in rows):
                return {r["agent_version_id"]: r for r in rows}
        return wait("worker review", done)

    def billed(self, row, kind, amount, model_id):
        entries = [e for e in self.hub.items(self.company + "/ledger?page_size=100")
                   if e["reference"] == row["id"]]
        check(len(entries) == 1 and entries[0]["kind"] == kind and entries[0]["amount_fen"] == amount
              and entries[0]["detail"]["model_id"] == model_id and entries[0]["detail"]["trial"] is False,
              "Incorrect review settlement")

    def personal_billing(self):
        # This user also owns a suspended team. Neither permissions nor credit should cross spaces.
        current = self.admin.api("/system/saas")
        self.admin.api("/system/saas", dict(version=current["version"], enabled=True), "PUT")
        sid = next(s["id"] for s in self.hub.items("/spaces") if s["kind"] == "personal")
        wallet = "/companies/" + sid
        agent = next(a for a in self.hub.items("/agents?space_id=" + sid) if a["builtin"] == "quality")
        path = "/agents/" + agent["id"] + "/test"
        before = self.calls()
        team_funds = self.balance()
        self.hub.api(path, dict(sample="empty wallet"), expected=(409,))
        check(self.calls() == before, "Unfunded personal request reached the gateway")
        self.execute(f"SELECT saas_post('{sid}','topup',gen_random_uuid()::text,11,'{{}}')")
        result = self.hub.api(path, dict(sample="personal trial"))
        rows = self.hub.items(wallet + "/ledger")
        check(result["decision"] == "PASS" and self.hub.api(wallet)["balance_fen"] == 0
              and len(rows) == 2 and rows[0]["amount_fen"] == -11 and rows[0]["detail"]["trial"]
              and self.balance() == team_funds, "Incorrect personal settlement")
        # Install a paid snapshot in this disposable DB. verify-alipay.py exercises payment itself.
        plan = self.admin.api("/system/plans", dict(audience="personal", name="Solo", price_fen=2900,
                              days=30, repo_limit=0, member_limit=1, allow_byok=True,
                              billing_mode="fixed", enabled=True))
        self.execute(f"""UPDATE saas_companies SET plan_id='{plan["id"]}', plan_name='Solo',
                     billing_mode='fixed', expires_at=now()+interval '1 day' WHERE space_id='{sid}'""")
        result = self.hub.api(path, dict(sample="included personal trial"))
        row = self.hub.items(wallet + "/ledger")[0]
        check(result["decision"] == "PASS" and row["kind"] == "fixed" and row["amount_fen"] == 0
              and self.hub.api(wallet)["balance_fen"] == 0 and self.balance() == team_funds,
              "Personal subscription did not cover the trial")
        self.execute(f"UPDATE saas_companies SET expires_at=now()-interval '1 second' WHERE space_id='{sid}'")
        before = self.calls()
        self.hub.api(path, dict(sample="expired personal trial"), expected=(409,))
        check(self.calls() == before and self.hub.api(wallet + "/platform-models")["billing_mode"] == "metered",
              "Expired subscription still covered a trial")
        print("Personal metered, subscription, expiry and separate team balance passed", flush=True)

    def routing(self):
        first = self.model_spec(self.a, "alpha", 7, True)
        for bad in (dict(base_url=self.a.url + "/other"), dict(base_url=self.a.url + "?secret=bad"),
                    dict(unit_price_fen=1.25), dict(unit_price_fen=0)):
            self.admin.api(PLATFORM, dict(first, **bad), expected=(400,))
        self.alpha = self.admin.api(PLATFORM, first)
        self.beta = self.admin.api(PLATFORM, self.model_spec(self.b, "beta", 11))
        check(self.alpha["configured"] and "api_key" not in self.alpha and "secret_ref" not in self.alpha,
              "Credential projection")
        self.update(self.alpha, version=0, expected=(409,))
        self.update(self.alpha, base_url=self.b.url, expected=(400,))
        self.alpha = self.update(self.alpha, api_key="")
        check(self.alpha["version"] == 2 and self.alpha["configured"], "Lost saved credential")
        page = self.hub.api(self.catalogue + "?page_size=1")
        check(page["total"] == 2 and page["entitled"] and page["billing_mode"] == "metered"
              and set(page["items"][0]) == {"id", "name", "model", "unit_price_fen", "allow_private", "is_default"},
              "Unsafe catalogue")
        self.hub.api("/agents", dict(name="both", space_id=self.sid,
                     draft=dict(model_id=self.alpha["id"], platform_model_id=self.beta["id"])), expected=(400,))
        self.va = self.default["latest_version_id"]
        self.vb = self.publish(self.agent("routed", platform_model_id=self.beta["id"]))["id"]
        self.bind(self.va, self.vb)
        before = self.calls()
        self.hub.api(self.test_path, dict(sample="insufficient"), expected=(409,))
        failed = self.runs(self.push("no credit"), 2)
        check(self.calls() == before and all(r["decision"] == "ERROR" for r in failed.values()), "Unfunded calls")
        self.fund(18)
        sha = self.push("metered")
        rows = self.runs(sha, 2)
        check(self.a.calls == [("alpha", sha, True)] and self.b.calls == [("beta", sha, True)] * 2,
              "Routing or retry mismatch")
        check(rows[self.vb]["usage"]["model_costs"] == [dict(amount="99.987", currency="USD")] * 2
              and self.balance() == 0, "Transport cost affected balance")
        self.billed(rows[self.va], "model", -7, self.alpha["id"])
        self.billed(rows[self.vb], "model", -11, self.beta["id"])
        self.grant(billing_mode="fixed")
        self.bind(self.va)
        row = self.runs(self.push("fixed"))[self.va]
        self.billed(row, "fixed", 0, self.alpha["id"])
        check(self.balance() == 0, "Fixed billing changed funds")
        self.alpha = self.update(self.alpha, allow_private=False)
        before = self.calls()
        check(self.runs(self.push("private"))[self.va]["decision"] == "ERROR" and self.calls() == before,
              "Private code sent without permission")
        self.alpha = self.update(self.alpha, allow_private=True)
        print("Pricing, dual routing, retry accounting, fixed, metered, privacy and insufficient funds passed", flush=True)

    def own(self):
        body = dict(space_id=self.sid, name="Enterprise", config=dict(model="own", allow_private=True,
                    base_url=self.b.url), api_key=self.b.keys["own"])
        self.hub.api("/models", body, expected=(403,))
        self.grant(allow_byok=True, billing_mode="metered")
        self.hub.api("/models", dict(body, api_key=""), expected=(400,))
        self.hub.api("/models", dict(body, config=dict(body["config"], base_url=self.b.url + "/x")), expected=(400,))
        custom = self.hub.api("/models", body)
        mid = custom["id"]
        health = "/models/" + mid + "/test"
        check(self.hub.api(health, {})["ok"] and "secret_ref" not in custom, "BYOK test")
        self.admin.api(health, {}, expected=(403,))
        self.admin.api("/models?space_id=" + self.sid, expected=(403,))
        other = self.other_owner.api("/agents", dict(space_id=self.other, name="Isolation", draft=dict(model_id=mid)))
        self.other_owner.api("/agents/" + other["id"] + "/publish", dict(version=1), expected=(400, 403, 404))
        self.other_owner.api("/agents/" + other["id"] + "/test", dict(sample="other"), expected=(400, 403, 404))
        agent = self.agent("own", model_id=mid)
        version = self.publish(agent)["id"]
        self.bind(version)
        sha = self.push("enterprise")
        row = self.runs(sha)[version]
        self.billed(row, "byok", 0, mid)
        check(self.b.calls[-1] == ("own", sha, True) and self.balance() == 0, "BYOK routing")
        self.grant(allow_byok=False)
        before = self.calls()
        self.hub.api(health, {}, expected=(403,))
        self.hub.api("/agents/" + agent["id"] + "/test", dict(sample="revoked"), expected=(403,))
        self.publish(dict(agent, version=2), expected=(403,))
        self.bind(version, expected=(403,))
        check(self.runs(self.push("revoked"))[version]["decision"] == "ERROR" and self.calls() == before,
              "Revoked enterprise entitlement used")
        print("BYOK gateway, tenant isolation and revoked publication, test, policy and execution passed", flush=True)

    def failures(self):
        self.fund(7)
        for name in ("invalid", "redirect"):
            model = self.admin.api(PLATFORM, self.model_spec(self.a, name, 7))
            version = self.publish(self.agent(name, platform_model_id=model["id"]))["id"]
            self.bind(version)
            before = self.calls()
            row = self.runs(self.push(name))[version]
            check(row["decision"] == "ERROR" and self.calls() - before == (2 if name == "invalid" else 1)
                  and self.balance() == 7 and self.sql(
                      f"SELECT state FROM model_reservations WHERE id='{row['id']}'") == "released",
                  "Invalid retry limit, redirect or release")
        self.bind(self.va)
        # Simulate a lost trial response and advance only this isolated reservation clock.
        self.a.block = True
        with ThreadPoolExecutor(max_workers=1) as executor:
            trial = executor.submit(self.hub.api, self.test_path, dict(sample="expired hold"), expected=(409,))
            try:
                check(self.a.started.wait(15), "Missing trial dispatch")
                self.execute("UPDATE model_reservations SET expires_at=now()-interval '1 second' "
                             "WHERE state='held' AND run_id IS NULL; UPDATE rh_runtime SET next_reconcile=now()")
                wait("expired hold reconciliation", lambda: self.sql(
                    "SELECT count(*) FROM model_reservations WHERE state='released' AND run_id IS NULL") == "1",
                    timeout=12)
            finally:
                self.a.resume.set()
            trial.result(timeout=5)
        check(self.balance() == 7, "Expired trial charged")
        self.a.started.clear()
        self.a.resume.clear()
        sha = self.push("crash")
        check(self.a.started.wait(20), "Worker did not dispatch")
        before = self.calls()
        self.hub.api(self.test_path, dict(sample="concurrent"), expected=(409,))
        check(self.calls() == before and self.balance() == 7, "Concurrent credit reservation failed")
        self.worker.kill()
        self.worker.wait(timeout=10)
        self.a.block = False
        self.a.resume.set()
        self.alpha = self.update(self.alpha, unit_price_fen=17)
        self.beta = self.update(self.beta, is_default=True)
        self.update(self.alpha, expected=(409,))
        check(sum(row["is_default"] for row in self.admin.items(PLATFORM)) == 1, "Multiple defaults")
        # Accelerate time for the abandoned fixture lease only. Redelivery uses the real dispatcher.
        self.execute("UPDATE outbox_events SET lease_until=now()-interval '1 second' WHERE status='running'")
        self.start(BIN, "worker", env=self.env)
        row = self.runs(sha)[self.va]
        self.billed(row, "model", -7, self.alpha["id"])
        check(self.balance() == 0 and self.a.calls.count(("alpha", sha, True)) == 2 and self.sql(
            f"SELECT attempts FROM model_reservations WHERE id='{row['id']}'") == "2", "Worker recovery")
        # Replay an already completed outbox delivery with ample new credit.
        self.fund(11)
        job = f"kind='reviews' AND payload->>'run_id'='{row['id']}'"
        status = f"SELECT status FROM outbox_events WHERE {job}"
        wait("completed review acknowledgement", lambda: self.sql(status) == "done")
        before = self.calls()
        self.execute(f"UPDATE outbox_events SET status='pending',available_at=now() WHERE {job}")
        wait("replayed delivery", lambda: self.sql(status) == "done")
        self.billed(row, "model", -7, self.alpha["id"])
        check(self.calls() == before and self.balance() == 11, "Completed run charged again")
        trial = self.hub.api(self.test_path, dict(sample="trial"))
        check(trial["decision"] == "PASS" and self.balance() == 0 and self.sql(
            "SELECT count(*) FROM saas_ledger WHERE amount_fen=-11 AND detail->>'trial'='true'") == "1",
              "Unbilled trial")
        self.beta = self.update(self.beta, is_default=False, enabled=False)
        self.hub.api(self.test_path, dict(sample="disabled"), expected=(400,))
        self.publish(self.agent("disabled", platform_model_id=self.beta["id"]), expected=(400,))
        self.beta = self.update(self.beta, is_default=True, enabled=True)
        self.grant(expires_at="2020-01-01T00:00:00Z")
        self.hub.api(self.test_path, dict(sample="expired"), expected=(403,))
        expiry = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(days=2)
        self.grant(status="suspended", expires_at=expiry.isoformat())
        before = self.calls()
        self.hub.api(self.test_path, dict(sample="suspended"), expected=(403,))
        check(self.runs(self.push("suspended"))[self.va]["decision"] == "ERROR" and self.calls() == before,
              "Suspended tenant invoked model")
        check(self.sql("SELECT count(*) FROM model_reservations WHERE state='held'") == "0", "Stranded hold")
        check(self.sql("SELECT count(*) FROM platform_models WHERE secret_ref LIKE 'v1.%'; "
                       "SELECT count(*) FROM review_resources WHERE kind='models' AND secret_ref LIKE 'v1.%'") == "4\n1",
              "Credentials not encrypted")
        public = json.dumps([self.admin.items(PLATFORM), self.hub.items("/models?space_id=" + self.sid),
                             self.hub.items(self.company + "/ledger?page_size=100")])
        saved = self.sql("SELECT detail FROM audit_events; SELECT detail FROM saas_ledger; "
                         "SELECT secret_ref FROM platform_models; SELECT secret_ref FROM review_resources")
        check(all(k not in public + saved for k in (*self.a.keys.values(), *self.b.keys.values())),
              "Credential exposed")
        check(len(self.model.changes) == 1 and all(ok for _, _, ok in self.a.calls + self.b.calls),
              "Unexpected fallback or wrong credential")
        print("Failure and expiry release, redirects, concurrent holds, Worker recovery, price lock and paid trial passed",
              flush=True)


def main():
    check(len(sys.argv) == 1 and Path.cwd() == ROOT and BIN.is_file(),
          "Build reviewhub, then run python3 scripts/verify-models.py from the project root")
    signal.signal(signal.SIGTERM, BRIDGE["stop"])
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="rh-models-") as directory, contextlib.ExitStack() as cleanup:
        fixture = Models(Path(directory), cleanup)
        try:
            fixture.setup()
            fixture.routing()
            fixture.own()
            fixture.failures()
            fixture.personal_billing()
        finally:
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
    print("PASS local model protocol fixtures, real Git, PostgreSQL, Redis, API and Worker. Resources removed.")


if __name__ == "__main__":
    try:
        main()
    except Failure as exc:
        sys.exit(f"FAIL {exc}")
    except Exception as exc:
        where = next(f.lineno for f in reversed(traceback.extract_tb(exc.__traceback__)) if f.filename == __file__)
        sys.exit(f"FAIL {type(exc).__name__} at verify-models.py:{where}")
