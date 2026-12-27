#!/usr/bin/env python3
"""Isolated Alipay protocol and database regression. No real credentials or external calls."""
import base64
import concurrent.futures
import contextlib
from datetime import datetime, timedelta
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import http.client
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
import traceback
from urllib.parse import parse_qsl, urlsplit
from uuid import uuid4


ROOT = Path(__file__).resolve().parents[1]
BASE = runpy.run_path(str(ROOT / "scripts/verify-bridge.py"))
BIN, Fixture, Client, check, wait, Failure, HOST = (
    BASE[k] for k in ("BIN", "Fixture", "Client", "check", "wait", "Failure", "HOST"))
NOTIFY = "/api/v1/payments/alipay/notify"
CONFIG = "/system/alipay"
APP, SELLER = "0000000000000001", "0000000000000002"
SANDBOX = "https://openapi-sandbox.dl.alipaydev.com/gateway.do"


def test_binary():
    """Only the cfg(test) binary contains the loopback transport."""
    env = {k: os.environ[k] for k in ("PATH", "HOME", "RUSTUP_HOME", "CARGO_HOME") if k in os.environ}
    if "CARGO_HOME" not in env and (ROOT / ".local/cargo/bin/cargo").exists():
        env.update(RUSTUP_HOME=str(ROOT / ".local/rustup"), CARGO_HOME=str(ROOT / ".local/cargo"),
                   PATH=str(ROOT / ".local/cargo/bin") + os.pathsep + env["PATH"])
    proc = subprocess.run(["cargo", "test", "--offline", "--locked", "--no-run", "-p", "reviewhub",
                           "--message-format=json"], cwd=ROOT / "backend", env=env, text=True,
                          stdout=subprocess.PIPE, check=True)
    return next(item["executable"] for item in map(json.loads, proc.stdout.splitlines())
                if item.get("executable") and item["profile"]["test"] and item["target"]["name"] == "reviewhub")


def uid():
    return str(uuid4())


def canonical(fields):
    return "&".join(k + "=" + v for k, v in sorted(fields.items())).encode()


def pair(f, name):
    f.command("openssl", "genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048",
              "-out", name + ".pem")
    f.command("openssl", "pkey", "-in", name + ".pem", "-pubout", "-out", name + ".pub")


def sign(f, raw, key="platform"):
    res = subprocess.run(["openssl", "dgst", "-sha256", "-sign", key + ".pem"], cwd=f.root,
                         env=f.base_env, input=raw, capture_output=True, check=True)
    return base64.b64encode(res.stdout).decode()


def verify(f, raw, method):
    entries = parse_qsl(raw, strict_parsing=True, keep_blank_values=True)
    params = dict(entries)
    check(len(params) == len(entries) and params["method"] == method and params["app_id"] == APP
          and params["charset"] == "utf-8" and params["sign_type"] == "RSA2", "Wrong gateway parameters")
    with tempfile.NamedTemporaryFile(dir=f.root) as sig:
        sig.write(base64.b64decode(params.pop("sign"), validate=True))
        sig.flush()
        f.command("openssl", "dgst", "-sha256", "-verify", "merchant.pub", "-signature", sig.name,
                  data=canonical(params).decode())
    return params, json.loads(params["biz_content"])


class Gateway(BaseHTTPRequestHandler):
    """Local cashier and independent query responder. Never follows the checkout URL."""
    def log_message(self, *args):
        pass

    def handle_one_request(self):
        try:
            super().handle_one_request()
        except Exception:
            self.close_connection = True
            self.server.error = True

    def reply(self, body):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        f = self.server.fixture
        check(self.path.startswith("/gateway.do?"), "Unknown checkout path")
        params, biz = verify(f, self.path.split("?", 1)[1], "alipay.trade.page.pay")
        check(params["notify_url"] == f.api_url + NOTIFY and params["return_url"] == f.api_url + "/company"
              and biz["product_code"] == "FAST_INSTANT_TRADE_PAY",
              "Wrong cashier parameters")
        self.reply(json.dumps(biz).encode())

    def do_POST(self):
        f = self.server.fixture
        check(self.path.startswith("/gateway.do?"), "Unrecognized query path")
        body = self.rfile.read(int(self.headers["Content-Length"])).decode()
        check(body.startswith("biz_content=") and "&" not in body, "Malformed query body")
        _, biz = verify(f, self.path.split("?", 1)[1] + "&" + body, "alipay.trade.query")
        response, mode = self.server.responses[biz["out_trade_no"]]
        self.server.queried.set()
        if mode == "redirect":
            self.send_response(307)
            self.send_header("Location", "/not-allowed")
            self.end_headers()
            return
        if mode == "race":
            check(self.server.release.wait(10), "Race timed out")
        # Preserve noncanonical spacing, escapes and nested objects when signing.
        raw = json.dumps(dict(code="10000", msg="成功", data=[{"id": "a}b"}], **response), indent=1)
        signature = sign(f, raw.encode())
        if mode == "alter":
            raw = raw.replace("{", "{ ", 1)
        self.reply(('{"alipay_trade_query_response":' + raw + ',"sign":"' + signature + '"}').encode())


def cashier(server, checkout):
    url = checkout["pay_url"]
    check(url.startswith(SANDBOX + "?"), "Expected fixed sandbox gateway")
    with contextlib.closing(http.client.HTTPConnection(HOST, server.server_port, timeout=10)) as conn:
        conn.request("GET", "/gateway.do?" + urlsplit(url).query)
        biz = json.loads(conn.getresponse().read())
    order = checkout["order"]
    amount = order["amount_fen"]
    check(biz["out_trade_no"] == order["out_trade_no"] and biz["subject"] == order["subject"]
          and biz["passback_params"] == passback(order)
          and biz["total_amount"] == f"{amount // 100}.{amount % 100:02d}", "Unsigned or incorrect price")
    return order


def passback(order):
    return APP + "_" + SELLER + "_" + order["id"].replace("-", "")


def trade(order, **changes):
    amount = order["amount_fen"]
    return dict(dict(out_trade_no=order["out_trade_no"], passback_params=passback(order),
                     total_amount=f"{amount // 100}.{amount % 100:02d}",
                     trade_no="20" + str(uuid4().int)[:26], trade_status="TRADE_SUCCESS"), **changes)


def notice(f, data, key="platform"):
    fields = dict(dict(app_id=APP, seller_id=SELLER, notify_type="trade_status_sync", subject="测试 + % 充值"), **data)
    return dict(fields, sign_type="RSA2", sign=sign(f, canonical(fields), key))


def notify(port, payload, expected="success"):
    body, _ = Client(port).request(NOTIFY, payload, form=True)
    check(body == expected, "Unexpected notification acknowledgement")


def start_api(f, args, env, port):
    log = f.cleanup.enter_context((f.root / f"{port}.log").open("wb"))
    child = subprocess.Popen(args, cwd=f.root, env=env, stdin=subprocess.DEVNULL,
                             stdout=log, stderr=log)
    def stop():
        child.terminate()
        try:
            child.wait(timeout=10)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
        if "--ignored" in args:
            check(child.returncode == 0, "Local query test did not shut down cleanly")
            # Export the actual libtest result for the acceptance counter, never raw process logs.
            text = (f.root / f"{port}.log").read_text()
            for line in text.splitlines():
                if line.startswith(("test alipay::tests::loopback_api ... ", "test result: ")):
                    print(line)
    f.cleanup.callback(stop)

    def ready():
        check(child.poll() is None, "API test process exited")
        try:
            return json.loads(Client(port).request("/health/ready", expected=(200, 503))[0])["ready"]
        except OSError:
            return False
    wait("local API", ready)


def sql_write(f, sql):
    return f.docker("exec", "-i", f.pg, "psql", "-XqAt", "-U", "rh", "-d", "rh",
                    "-v", "ON_ERROR_STOP=1", data="BEGIN; " + sql + "; COMMIT;")


def boot(f, binary, server):
    email, password = "admin@example.test", secrets.token_hex(24)
    f.command(BIN, "init-admin", email, env=f.env, data=password + "\n")
    sql_write(f, """WITH u AS (
      INSERT INTO users(email,password_hash,verified_at)
        SELECT 'owner@example.test',password_hash,now() FROM users WHERE is_admin RETURNING id
      ), s AS (INSERT INTO spaces(name,kind,owner_id) SELECT 'Owner','personal',id FROM u RETURNING *)
      INSERT INTO memberships(space_id,user_id,role) SELECT id,owner_id,'owner' FROM s""")
    start_api(f, [BIN, "api"], f.env, f.api_port)
    env = dict(f.env, LOCAL_TEST_GATEWAY_PORT=str(server.server_port),
               BIND_ADDR=f"{HOST}:{f.bridge_port}", PUBLIC_BASE_URL=f"http://{HOST}:{f.bridge_port}")
    start_api(f, [binary, "--exact", "alipay::tests::loopback_api", "--ignored", "--format=pretty"], env, f.bridge_port)
    prod = dict(f.env, APP_PROFILE="prod", PUBLIC_BASE_URL="https://127.0.0.1",
                BIND_ADDR=f"{HOST}:{f.model_port}", HOOK_BASE_URL="", SMTP_HOST=HOST, SMTP_PORT="1",
                SMTP_USER="unused", SMTP_PASSWORD=secrets.token_hex(24), SMTP_FROM="test@example.invalid",
                MODEL_BASE_URL="", MODEL_NAME="", MODEL_API_KEY="")
    start_api(f, [BIN, "api"], prod, f.model_port)
    admin, owner = f.hub, Client(f.api_port)
    admin.api("/auth/login", dict(email=email, password=password))
    owner.api("/auth/login", dict(email="owner@example.test", password=password))
    sid = owner.api("/spaces", dict(name="Local payment test"))["id"]
    other_owner = f.tenant(password)
    other = other_owner.api("/spaces", dict(name="Different tenant"))["id"]
    check(not admin.api("/system/saas")["enabled"], "SaaS must default off")
    admin.api("/system/saas", dict(enabled=True, version=1), "PUT")
    company = owner.api(f"/companies/{sid}/apply", dict(company_name="Local", contact="local", version=1))
    admin.api(f"/system/companies/{sid}", dict(status="active", version=company["version"]), "PUT")
    return owner, sid, other, other_owner


def topup(amount=102):
    return dict(kind="topup", amount_fen=amount, request_id=uid())


def package(plan):
    return dict(kind="package", plan_id=plan["id"], plan_version=plan["version"], request_id=uid())


def exercise(f, binary, server):
    owner, sid, other, other_owner = boot(f, binary, server)
    admin = f.hub
    # Same session against an isolated test build of the router for query calls only.
    query = Client(f.bridge_port)
    query.cookies = owner.cookies
    company = f"/companies/{sid}"
    orders = company + "/orders"
    def sync(order):
        return orders + "/" + order["id"] + "/sync"

    def buy(body):
        return cashier(server, owner.api(orders, body))

    def status(order):
        return next(o["status"] for o in owner.api(orders + "?page_size=100")["items"] if o["id"] == order["id"])

    def configure(version, **fields):
        return admin.api(CONFIG, dict(version=version, **fields), "PUT")

    def pem(file):
        return (f.root / file).read_text()

    owner.api(CONFIG, expected=(403,))
    owner.api(CONFIG, {"version": 1}, "PUT", expected=(403,))
    owner.api("/system/orders", expected=(403,))
    owner.api(f"/companies/{other}/orders?space_id={sid}", expected=(403,))
    owner.api(orders, topup(), expected=(403,))
    check(not admin.api(CONFIG)["configured"], "Fresh database unexpectedly configured")
    admin.api(CONFIG, dict(version=1, sandbox=False), "PUT", expected=(400,))
    admin.api(CONFIG, dict(version=1, app_private_key="not-a-key", alipay_public_key="bad"), "PUT", expected=(400,))
    cfg = configure(1, enabled=True, sandbox=True, app_id=APP, seller_id=SELLER,
                    app_private_key=pem("merchant.pem"), alipay_public_key=pem("platform.pub"))
    check(cfg["configured"] and cfg["enabled"] and cfg["sandbox"] and cfg == admin.api(CONFIG)
          and cfg["notify_url"] == f.api_url + NOTIFY and cfg["return_url"] == f.api_url + "/company"
          and "key" not in str(cfg), "Configuration response exposed secrets or wrong metadata")
    admin.api(CONFIG, dict(version=1, clear=True), "PUT", expected=(409,))
    cfg = configure(cfg["version"], app_private_key="", alipay_public_key="")
    check(cfg["configured"] and owner.api(orders)["payment_enabled"], "Blank keys not preserved")
    admin.api(orders, topup(), expected=(403,))
    for invalid in (topup(-1), topup(100000001), topup(1.5), dict(topup(), pay_url="https://invalid.invalid/"),
                    dict(topup(), status="paid")):
        owner.api(orders, invalid, expected=(400, 422))
    request = topup()
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        results = list(pool.map(lambda _: owner.api(orders, request), range(6)))
    check(len({r["order"]["id"] for r in results}) == 1 and owner.api(orders)["total"] == 1, "Order retry race")
    order = cashier(server, results[0])
    owner.api(orders, dict(request, amount_fen=103), expected=(409,))
    owner.api(f"/companies/{other}/orders/{order['id']}/sync", {}, expected=(403,))
    admin.api(f"/companies/{other}/orders/{order['id']}/sync", {}, expected=(404,))
    data = trade(order)
    valid = notice(f, data)
    for bad in (dict(valid, total_amount="0.01"), dict(valid, sign_type="RSA"),
                list(valid.items()) + [("seller_id", SELLER)], notice(f, data, "merchant")):
        notify(f.api_port, bad, "failure")
    notify(f.model_port, valid, "failure")
    check(status(order) == "pending", "Untrusted or sandbox-to-production payment accepted")
    print("Roles, tenant isolation, config, checkout, idempotency and invalid signatures passed", flush=True)

    # Force one signed query to finish after the callback commits.
    key = order["out_trade_no"]
    for mode in ("alter", "redirect"):
        server.responses[key] = data, mode
        query.api(sync(order), {}, expected=(503,))
        check(status(order) == "pending", "Accepted untrusted gateway response")
    server.responses[key] = {k: v for k, v in data.items() if k != "passback_params"}, "ok"
    query.api(sync(order), {}, expected=(503,))
    check(status(order) == "pending", "Missing signed query merchant evidence")
    server.queried.clear()
    server.responses[key] = data, "race"
    with concurrent.futures.ThreadPoolExecutor(max_workers=10) as pool:
        pending = pool.submit(query.api, sync(order), {})
        check(server.queried.wait(10), "Did not receive signed trade query")
        list(pool.map(lambda _: notify(f.api_port, valid), range(9)))
        server.release.set()
        check(pending.result()["status"] == "paid", "Overlapping query failed")
    check(owner.api(company)["balance_fen"] == 102 and owner.api(orders, request)["pay_url"] is None,
          "Top-up lost or duplicated")
    notify(f.api_port, notice(f, dict(data, trade_status="TRADE_FINISHED")))
    # Signed ownership, status, business number and amount conflicts never grant.
    for changes in (dict(trade_no=data["trade_no"]), dict(total_amount="0.01"), dict(total_amount="1.020"),
                    dict(app_id="777"), dict(seller_id="888"), dict(trade_status="INVALID")):
        bad_order = buy(topup())
        notify(f.api_port, notice(f, trade(bad_order, **changes)))
        check(status(bad_order) == "review", "Conflict did not enter review")
    for changes in (dict(out_trade_no=uid()), dict(seller_id="555"), dict(total_amount="9.99"),
                    dict(passback_params="other_merchant")):
        bad_order = buy(topup())
        server.responses[bad_order["out_trade_no"]] = trade(bad_order, **changes), "ok"
        check(query.api(sync(bad_order), {})["status"] == "review", "Query ownership or price mismatch")
    closed = buy(topup())
    closing = trade(closed, trade_status="TRADE_CLOSED")
    notify(f.api_port, notice(f, closing))
    check(status(closed) == "closed", "Trade not closed")
    notify(f.api_port, notice(f, dict(closing, trade_status="TRADE_SUCCESS")))
    check(status(closed) == "review" and owner.api(company)["balance_fen"] == 102, "Paid closed order")
    printed = admin.api(f"/system/orders?space_id={sid}&status=review&page_size=2")
    check(printed["total"] == 11 and len(printed["items"]) == 2, "Management filter or pagination")
    print("Signed query, raw JSON verification, concurrent replay and reconciliation passed", flush=True)

    plan = admin.api("/system/plans", dict(name="月度", description="", price_fen=12345, days=30,
                     repo_limit=3, member_limit=5, allow_byok=True, billing_mode="metered", enabled=True))
    owner.api(orders, dict(package(plan), amount_fen=1), expected=(400,))
    first = buy(package(plan))
    # Simulate an enterprise order created before 0014. Its pending snapshot has no audience.
    sql_write(f, f"UPDATE saas_orders SET plan_snapshot=plan_snapshot-'audience' WHERE id='{first['id']}'")
    renewal = buy(package(plan))
    conflict = buy(package(plan))
    edited = admin.api("/system/plans/" + plan["id"], dict(plan, price_fen=50000, days=15, repo_limit=1), "PUT")
    owner.api(orders, package(plan), expected=(409,))
    bill = trade(first)
    # Inject a transactional failure after ledger and company writes. Retry must recover.
    sql_write(f, """ALTER TABLE audit_events ADD CONSTRAINT fixture_failure
                   CHECK (action<>'alipay.paid') NOT VALID""")
    notify(f.api_port, notice(f, bill), "failure")
    check(status(first) == "pending" and owner.api(company)["expires_at"] is None, "Payment rollback failed")
    sql_write(f, "ALTER TABLE audit_events DROP CONSTRAINT fixture_failure")
    notify(f.api_port, notice(f, bill))
    initial = owner.api(company)
    check(initial["repo_limit"] == 3 and initial["member_limit"] == 5 and initial["allow_byok"]
          and initial["billing_mode"] == "metered" and initial["balance_fen"] == 102
          and first["amount_fen"] == 12345, "Snapshot was repriced or changed")
    owner.api(orders, package(edited), expected=(409,))
    renewed = notice(f, trade(renewal))
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        list(pool.map(lambda _: notify(f.api_port, renewed), range(6)))
    after = owner.api(company)
    check(datetime.fromisoformat(after["expires_at"]) - datetime.fromisoformat(initial["expires_at"])
          == timedelta(days=30), "Renewal did not extend by exactly one term")
    admin.api("/system/companies/" + sid, dict(version=after["version"], repo_limit=10), "PUT")
    notify(f.api_port, notice(f, trade(conflict)))
    check(status(conflict) == "review" and owner.api(company)["repo_limit"] == 10,
          "Paid order displaced a manual grant")
    print("Plan snapshots, atomic rollback, renewal and protection of current benefits passed", flush=True)

    # Force two different company locks to contend on one gateway trade number.
    other_company = f"/companies/{other}"
    application = other_owner.api(other_company + "/apply", dict(company_name="Other", contact="test", version=1))
    admin.api("/system/companies/" + other, dict(status="active", version=application["version"]), "PUT")
    common = topup(9)
    a, b = buy(common), cashier(server, other_owner.api(other_company + "/orders", common))
    shared_trade = trade(a)["trade_no"]
    payloads = [notice(f, trade(item, trade_no=shared_trade)) for item in (a, b)]
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(lambda payload: notify(f.api_port, payload), payloads))
    other_status = other_owner.api(other_company + "/orders")["items"][0]["status"]
    check(sorted([status(a), other_status]) == ["paid", "review"], "Trade claimed by two tenants")
    check(owner.api(company)["balance_fen"] + other_owner.api(other_company)["balance_fen"] == 111,
          "Cross-company trade posted twice")
    extra = 9 if status(a) == "paid" else 0
    check(all(o["space_id"] == sid for o in owner.api(orders + "?space_id=" + other)["items"]),
          "Tenant filter escaped the authorized company")
    personal = "/companies/" + next(s["id"] for s in owner.items("/spaces") if s["kind"] == "personal")
    owner.api(personal + "/orders", package(edited), expected=(403,))
    other_owner.api(personal + "/orders", expected=(403,))
    deposit = cashier(server, owner.api(personal + "/orders", topup(37)))
    receipt = notice(f, trade(deposit))
    notify(f.api_port, receipt)
    notify(f.api_port, receipt)
    check(owner.api(personal)["balance_fen"] == 37 and owner.api(personal + "/ledger")["total"] == 1,
          "Personal wallet must settle once and stay separate from team orders")
    solo = admin.api("/system/plans", dict(audience="personal", name="Solo", price_fen=2900,
                     days=30, repo_limit=0, member_limit=1, allow_byok=True, billing_mode="fixed", enabled=True))
    owner.api(orders, package(solo), expected=(403,))
    admin.api("/system" + company, dict(version=owner.api(company)["version"], plan_id=solo["id"]),
              "PUT", expected=(409,))
    personal_orders = personal + "/orders"
    first_solo = cashier(server, owner.api(personal_orders, package(solo)))
    check(not owner.api(personal)["plan_active"], "Personal plan active before payment")
    paid = notice(f, trade(first_solo))
    notify(f.api_port, paid)
    notify(f.api_port, paid)
    info = owner.api(personal)
    check(info["plan_active"] and info["plan_id"] == solo["id"] and info["billing_mode"] == "fixed"
          and info["balance_fen"] == 37 and info["status"] == "personal", "Wrong personal activation")
    renewal_solo = cashier(server, owner.api(personal_orders, package(solo)))
    admin.api("/system/plans/" + solo["id"], dict(solo, days=3, enabled=False), "PUT")
    owner.api(personal_orders, package(solo), expected=(409,))
    notify(f.api_port, notice(f, trade(renewal_solo)))
    current = admin.api("/system/saas")
    paused = admin.api("/system/saas", dict(enabled=False, version=current["version"]), "PUT")
    renewed_solo = owner.api(personal)
    check(renewed_solo["managed"] and renewed_solo["entitled"] and renewed_solo["plan_active"],
          "Global sales pause interrupted a paid personal plan")
    admin.api("/system/saas", dict(enabled=True, version=paused["version"]), "PUT")
    check(datetime.fromisoformat(renewed_solo["expires_at"]) - datetime.fromisoformat(info["expires_at"])
          == timedelta(days=30) and owner.api(personal + "/ledger")["total"] == 3, "Personal renewal snapshot")
    sql_write(f, f"UPDATE saas_companies SET expires_at=now()-interval '1 day' WHERE space_id='{info['space_id']}'")
    expired = owner.api(personal)
    check(not expired["plan_active"] and expired["billing_mode"] == "metered" and expired["entitled"]
          and expired["balance_fen"] == 37 and expired["allow_byok"], "Personal expiry fallback")
    print("Personal activation, renewal, audience checks, snapshot, balance and expiry passed", flush=True)
    inflight, second = buy(topup(1001)), buy(topup(77))
    before = trade(inflight, trade_status="WAIT_BUYER_PAY")
    server.responses[inflight["out_trade_no"]] = before, "ok"
    check(query.api(sync(inflight), {})["status"] == "pending", "Premature payment")
    cfg = configure(cfg["version"], app_private_key=pem("rotated.pem"), alipay_public_key=pem("new.pub"),
                    app_id="333", seller_id="444")
    cfg = configure(cfg["version"], clear=True)
    check(not cfg["enabled"] and not cfg["configured"] and not cfg["app_id"], "Configuration not cleared")
    owner.api(orders, topup(), expected=(403,))
    notify(f.api_port, notice(f, trade(second), "new"), "failure")
    notify(f.api_port, notice(f, trade(second)))
    server.responses[inflight["out_trade_no"]] = dict(before, trade_status="TRADE_FINISHED"), "ok"
    check(query.api(sync(inflight), {})["status"] == "paid", "Old query credentials lost")
    check(owner.api(company)["balance_fen"] == 1180 + extra, "Old callback credentials lost")
    ledger = owner.api(company + "/ledger")["items"]
    expected = ([9] if extra else []) + [77, 102, 1001]
    check(sorted(entry["amount_fen"] for entry in ledger if entry["kind"] == "topup") == expected
          and [entry["amount_fen"] for entry in ledger if entry["kind"] == "package"
               and entry["reference"] in (first["out_trade_no"], renewal["out_trade_no"])] == [0, 0],
          "Wrong aggregate postings")
    counts = f.sql("""SELECT count(*) FROM saas_orders WHERE private_cipher IS NOT NULL;
         SELECT count(*) FROM audit_events WHERE action='alipay.paid';
         SELECT count(*) FROM saas_orders WHERE status='paid' AND paid_at IS NOT NULL;
         SELECT count(*) FROM saas_alipay WHERE private_cipher IS NOT NULL OR public_cipher IS NOT NULL""")
    check(counts.splitlines() == ["0", "9", "9", "0"] and not server.error, "Database or mock mismatch")
    output = f.sql("SELECT detail FROM audit_events; SELECT detail FROM saas_ledger; SELECT public_cipher FROM saas_orders")
    output += "".join(p.read_text() for p in f.root.glob("*.log"))
    for marker in [pem(k).splitlines()[1] for k in ("merchant.pem", "platform.pub", "new.pub", "rotated.pem")] + [
            valid["sign"], "BEGIN PRIVATE KEY", "BEGIN PUBLIC KEY", "biz_content="]:
        check(marker not in output, "Unexpected credential or payment payload in logs or database")
    print("Rotation, clear, in-flight settlement, audit, ledger and redaction passed", flush=True)


def main():
    check(len(sys.argv) == 1 and Path.cwd() == ROOT, "Run python3 scripts/verify-alipay.py from root")
    check(BIN.is_file(), "First build backend/target/debug/reviewhub")
    binary = test_binary()
    os.umask(0o077)
    signal.signal(signal.SIGTERM, BASE["stop"])
    with tempfile.TemporaryDirectory(prefix="rh-alipay-") as tmp, contextlib.ExitStack() as cleanup:
        f = Fixture(Path(tmp), cleanup)
        try:
            f.databases()
            for name in ("merchant", "platform", "rotated", "new"):
                pair(f, name)
            server = cleanup.enter_context(ThreadingHTTPServer((HOST, 0), Gateway))
            server.fixture, server.responses, server.error = f, {}, False
            server.queried, server.release = threading.Event(), threading.Event()
            threading.Thread(target=server.serve_forever, daemon=True).start()
            cleanup.callback(server.shutdown)
            exercise(f, binary, server)
        finally:
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
    print("PASS local Alipay simulator only. Temporary resources removed.")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        where = next(f.lineno for f in reversed(traceback.extract_tb(exc.__traceback__)) if f.filename == __file__)
        message = str(exc) if isinstance(exc, Failure) else type(exc).__name__
        sys.exit(f"FAIL verify-alipay.py:{where} {message}")
