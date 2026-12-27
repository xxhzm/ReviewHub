#!/usr/bin/env python3
"""Company API regression in disposable local services. No arguments or deployment settings."""
import contextlib
import os
import re
import runpy
import secrets
import signal
import sys
import tempfile
import threading
import traceback
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from email import message_from_string, policy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BRIDGE = runpy.run_path(str(ROOT / "scripts/verify-bridge.py"))
Fixture, Client, check, wait, Failure = (BRIDGE[k] for k in ("Fixture", "Client", "check", "wait", "Failure"))
MAILPIT = "axllent/mailpit@sha256:6abc8e633df15eaf785cfcf38bae48e66f64beecdc03121e249d0f9ec15f0707"
HOST = "127.0.0.1"
SYSTEM = "/system/saas"
PLANS = "/system/plans"
COMPANIES = "/system/companies"
CONTACT = "隔离联系方式" + "🧪" * 144
REASON = "内部说明" + "🧪" * 496


def mailbox(f):
    cid = f.docker("run", "--pull=never", "--rm", "-d", "--name", f.name + "-mail",
                   "--network", f.name, "-p", HOST + "::1025", "-p", HOST + "::8025", MAILPIT)
    f.cleanup.callback(f.docker, "rm", "-fv", cid)

    def port(service):
        host, value = f.docker("port", cid, f"{service}/tcp").split(":")
        check(host == HOST, "Mailpit must be on loopback")
        return int(value)

    mail = Client(port(8025))

    def ready():
        try:
            return "messages" in mail.api("/messages")
        except OSError:
            return False

    wait("local Mailpit", ready)
    f.env.update(REGISTRATION_MODE="open", SMTP_HOST=HOST, SMTP_PORT=str(port(1025)),
                 SMTP_FROM="hub@example.test")
    return mail


def find_mail(mail, email, pattern):
    def search():
        for item in mail.api("/messages")["messages"]:
            if item["To"][0]["Address"] == email:
                raw, _ = mail.request("/api/v1/message/" + item["ID"] + "/raw")
                body = message_from_string(raw, policy=policy.default).get_body().get_content()
                match = re.search(pattern, body)
                if match:
                    return match[1]

    return wait("local registration or invitation mail", search, timeout=15)


def register(f, mail, name):
    user = Client(f.api_port)
    email = name + "@example.test"
    fields = dict(email=email, password=secrets.token_hex(24))
    user.api("/auth/register", fields)
    code = find_mail(mail, email, r"\b([0-9]{8})\b")
    user.api("/auth/verify", dict(email=email, code=code))
    account = user.api("/auth/login", fields)
    check(not account["is_admin"] and user.api("/me")["id"] == account["id"], "Role mismatch")
    return user


def invitation(mail, owner, sid, guest, role):
    email = guest.api("/me")["email"]
    entry = owner.api(f"/spaces/{sid}/invitations", dict(email=email, role=role))
    iid = entry["id"]
    token = find_mail(mail, email, rf"invite_id={iid}#invite_token=([a-f0-9]{{64}})")
    return f"/invitations/{iid}/accept", dict(token=token)


def reject(user, status, path, payload=None, method=None):
    error = user.api(path, payload, method, expected=(status,))
    check({"trace_id", "message", "code"} <= error.keys(), "Missing API error envelope")


def race(client, path, data, method="PUT"):
    # Only one of two requests sharing the same optimistic version may succeed.
    barrier = threading.Barrier(2, timeout=5)

    def submit(_):
        barrier.wait()
        return client.api(path, data, method, expected=(200, 409))

    with ThreadPoolExecutor(max_workers=2) as pool:
        rows = list(pool.map(submit, range(2)))
    check(sum("version" in row for row in rows) == 1 and sum(row.get("code") == "CONFLICT"
          for row in rows) == 1, "Expected exactly one 409")
    return next(row for row in rows if "version" in row)


def check_schema(client):
    doc = client.api("/openapi.json")
    paths = {SYSTEM: ["get", "put"], COMPANIES: ["get"], COMPANIES + "/{sid}": ["put"],
             "/companies/{sid}": ["get"], "/companies/{sid}/apply": ["post"],
             "/companies/{sid}/ledger": ["get"], PLANS: ["get", "post"],
             PLANS + "/{id}": ["put"], "/plans": ["get"]}

    def verify(node, seen):
        if isinstance(node, list):
            for value in node:
                verify(value, seen)
        elif isinstance(node, dict):
            if "$ref" in node and node["$ref"] not in seen:
                seen.add(node["$ref"])
                verify(doc["components"]["schemas"][node["$ref"].split("/")[-1]], seen)
            for value in node.values():
                verify(value, seen)

    for path, methods in paths.items():
        for method in methods:
            op = doc["paths"]["/api/v1" + path][method]
            check("200" in op["responses"], "OpenAPI missing success response")
            verify(op, set())


def plans(admin, owner):
    base = dict(name="Starter", description="Fixture", price_fen=101, days=10, repo_limit=1,
                member_limit=2, allow_byok=False, billing_mode="fixed", enabled=True)
    for url in (SYSTEM, PLANS, COMPANIES):
        reject(owner, 403, url)
    reject(owner, 403, SYSTEM, dict(enabled=True, version=1), "PUT")
    reject(owner, 403, PLANS, base)
    for invalid in (dict(days=0), dict(name="  "), dict(price_fen=0), dict(price_fen=100000001),
                    dict(repo_limit=-1), dict(member_limit=0), dict(billing_mode="other")):
        reject(admin, 400, PLANS, base | invalid)
    reject(admin, 422, PLANS, base | dict(price_fen=1.01))
    reject(admin, 400, PLANS, base | dict(version=1))
    starter = admin.api(PLANS, base)
    plus = admin.api(PLANS, base | dict(name="Plus", price_fen=222, days=30, repo_limit=5,
                                       member_limit=5, allow_byok=True, billing_mode="metered"))
    private = admin.api(PLANS, base | dict(name="Hidden", enabled=False))
    reject(owner, 403, PLANS + "/" + starter["id"], starter, "PUT")
    reject(admin, 400, PLANS + "/" + starter["id"], starter | dict(status="paid"), "PUT")
    check(admin.api(PLANS + "?page_size=1")["total"] == 3 and owner.items("/plans") == [starter, plus],
          "Unpublished plan returned or incorrect plan total")
    check(owner.api("/plans?page=2&page_size=1") == dict(total=2, items=[plus]), "Bad plan page")
    check(owner.api("/plans?page=4&page_size=1") == dict(total=2, items=[]), "Bad empty page")
    solo = dict(base, audience="personal", name="Solo", member_limit=1, repo_limit=0,
                billing_mode="fixed", allow_byok=True)
    for invalid in (dict(member_limit=2), dict(allow_byok=False), dict(audience="unknown")):
        reject(admin, 400, PLANS, solo | invalid)
    personal = admin.api(PLANS, solo)
    check(starter["audience"] == "enterprise" and owner.items("/plans?audience=personal") == [personal]
          and owner.items("/plans?audience=enterprise") == [starter, plus], "Mixed catalog")
    reject(admin, 409, PLANS + "/" + personal["id"], dict(personal, audience="enterprise"), "PUT")
    reject(owner, 400, "/plans?audience=invalid")
    admin.api(PLANS + "/" + personal["id"], dict(personal, enabled=False), "PUT")
    check(not owner.items("/plans?audience=personal"), "Unpublished personal plan")
    return starter, plus, private


def exercise(f, mail):
    admin = f.admin
    check_schema(admin)
    reject(Client(f.api_port), 401, "/plans")
    check(admin.api(SYSTEM) == dict(enabled=False, version=1), "SaaS unexpectedly enabled")
    owner = register(f, mail, "owner")
    manager = register(f, mail, "manager")
    guest = register(f, mail, "guest")
    personal_id = owner.items("/spaces")[0]["id"]
    personal = "/companies/" + personal_id
    sid = owner.api("/spaces", dict(name="Original A"))["id"]
    untouched = "/companies/" + owner.api("/spaces", dict(name="Untouched"))["id"]
    company = "/companies/" + sid
    change = COMPANIES + "/" + sid
    ledger = company + "/ledger"
    apply = company + "/apply"
    form = dict(company_name="Acme", contact=CONTACT, version=1)
    check(owner.api(personal) == dict(status="personal", entitled=False, saas_enabled=False,
          managed=False, space_id=personal_id, balance_fen=0, repo_count=0, allow_byok=True,
          billing_mode="metered", plan_id=None, plan_name=None, expires_at=None, plan_active=False), "Unexpected personal profile")
    check(not owner.api(company)["managed"], "New team must remain self-hosted by default")
    reject(owner, 403, apply, form)
    reject(guest, 403, company)
    reject(admin, 403, company)
    reject(admin, 403, apply, form)
    reject(owner, 403, change, dict(version=1, status="active"), "PUT")
    reject(admin, 404, COMPANIES + "/" + personal_id, dict(version=1, status="active"), "PUT")
    starter, plus, private = plans(admin, owner)
    # Join while self-hosted. Changing global mode must preserve existing members.
    manager.api(*invitation(mail, owner, sid, manager, "admin"))
    check(owner.api(company)["member_count"] == 2, "Self-hosted invitation failed")
    enabled = race(admin, SYSTEM, dict(enabled=True, version=1))
    check(enabled == dict(enabled=True, version=2), "Invalid settings version")
    check(owner.api(personal)["managed"] and owner.api(untouched)["managed"], "Flag ignored")
    profile = owner.api(personal)
    check(profile["entitled"] and profile["allow_byok"] and profile["billing_mode"] == "metered",
          "Personal space needs independent access")
    check(owner.items(personal + "/ledger") == [], "Unexpected personal ledger")
    reject(guest, 403, personal)
    reject(guest, 403, personal + "/ledger")
    reject(admin, 403, personal + "/ledger")
    reject(owner, 403, personal + "/apply", form)
    reject(manager, 403, apply, form)
    reject(manager, 403, change, dict(version=1, status="active"), "PUT")
    reject(owner, 400, apply, form | dict(contact=CONTACT + "!"))
    reject(owner, 422, apply, form | dict(status="active"))
    pending = race(owner, apply, form, "POST")
    check(pending["status"] == "pending" and not pending["entitled"], "Invalid pending company")
    reject(owner, 409, apply, form | dict(version=2))
    reject(admin, 409, change, dict(version=1, status="active"), "PUT")
    reject(admin, 400, change, dict(version=2, status="rejected", reason=REASON + "!"), "PUT")
    rejected = admin.api(change, dict(version=2, status="rejected", reason=REASON), "PUT")
    check(rejected == owner.api(company) and rejected["reason"] == REASON and rejected["contact"] == CONTACT,
          "Application not recoverable")
    stored = f.sql(f"SELECT contact,reason FROM saas_companies WHERE space_id='{sid}'")
    check(all(value.startswith("v1.") for value in stored.split("|"))
          and "隔离联系方式" not in stored and "内部说明" not in stored, "Private fields not sealed")
    pending = owner.api(apply, form | dict(version=3, company_name="Acme Inc"))
    check(pending["reason"] == "" and pending["status"] == "pending", "Reapplication retained reason")
    check(admin.items(COMPANIES + "?q=ACME&status=pending") == [pending], "Company filter failed")
    check(admin.items(COMPANIES + "?q=%25") == [], "Literal search expected")
    check(admin.api(COMPANIES + "?page_size=1&page=2")["total"] == 2, "Bad company count")
    second = "/companies/" + guest.api("/spaces", dict(name="Team B"))["id"]
    guest.api(second + "/apply", form | dict(company_name="Beta", contact="B"))
    admin.api("/system" + second, dict(version=2, status="active", plan_id=plus["id"]), "PUT")
    reject(owner, 403, second)
    reject(owner, 403, second + "/ledger")
    reject(guest, 403, ledger)
    check(not admin.items(ledger), "Unexpected ledger item in tenant A")
    # A transferred owner loses the ability to apply, even with a live session.
    transferred = owner.api("/spaces", dict(name="Transferred team"))["id"]
    pending_invite = invitation(mail, owner, transferred, manager, "admin")
    reject(manager, 403, *pending_invite)
    trial = "/companies/" + transferred
    owner.api(trial + "/apply", form)
    future = (datetime.now(timezone.utc) + timedelta(days=1)).isoformat()
    grant = admin.api("/system" + trial, dict(version=2, status="active", member_limit=2,
                      repo_limit=8, allow_byok=True, expires_at=future, billing_mode="metered"), "PUT")
    check(grant["entitled"] and grant["plan_id"] is None and grant["repo_limit"] == 8,
          "Direct trial grant without plan failed")
    manager.api(*pending_invite)
    owner.api(f"/spaces/{transferred}/transfer", dict(user_id=manager.api("/me")["id"]))
    reject(owner, 403, trial + "/apply", form)
    reject(manager, 409, trial + "/apply", form | dict(version=grant["version"]))
    print("Registration, disabled defaults, authority checks, encryption, approval and isolation passed", flush=True)

    def change_to(**values):
        previous = owner.api(company)
        row = admin.api(change, {"version": previous["version"], **values}, "PUT")
        check(row["version"] == previous["version"] + 1 and row == owner.api(company),
              "Inconsistent company after write")
        return row

    active = change_to(status="active")
    reject(owner, 409, apply, form | dict(version=active["version"]))
    reject(admin, 409, change, dict(version=active["version"], status="draft"), "PUT")
    reject(admin, 409, change, dict(version=active["version"], plan_id=private["id"]), "PUT")
    reject(admin, 422, change, dict(version=active["version"], balance_fen=999), "PUT")
    reject(admin, 400, change, dict(version=active["version"], member_limit=0), "PUT")
    check(not active["entitled"] and not admin.items(ledger), "Approval credited a package")
    invite = invitation(mail, owner, sid, guest, "observer")
    reject(guest, 403, *invite)
    instance = owner.api("/git-instances", dict(space_id=sid, provider="generic",
                         base_url=f.bridge_url, token=f.token))
    repo_input = dict(instance_id=instance["id"], external_id="1", mode="team")
    reject(owner, 403, "/repos", repo_input)
    starter_company = race(admin, change, dict(version=active["version"], plan_id=starter["id"]))
    check(starter_company["entitled"] and starter_company["repo_limit"] == 1
          and starter_company["member_limit"] == 2 and len(owner.items(ledger)) == 1,
          "Grant failed or duplicate package")
    reject(guest, 409, *invite)
    old_expiry = datetime.fromisoformat(starter_company["expires_at"])
    renewed = change_to(plan_id=starter["id"])
    check(datetime.fromisoformat(renewed["expires_at"]) == old_expiry + timedelta(days=10),
          "Renewal lost time")
    edited = race(admin, PLANS + "/" + starter["id"],
                  starter | dict(name="Different", repo_limit=99, enabled=False))
    check(edited["version"] == 2 and owner.items("/plans") == [plus] and owner.api(company) == renewed,
          "Plan edit changed an existing grant")
    upgraded = change_to(plan_id=plus["id"], repo_limit=0, reason=REASON)
    check(upgraded["allow_byok"] and upgraded["billing_mode"] == "metered"
          and upgraded["repo_limit"] == 0 and upgraded["member_limit"] == 5
          and abs((datetime.fromisoformat(upgraded["expires_at"]) - datetime.now(timezone.utc)
                   - timedelta(days=30)).total_seconds()) < 60, "Plan change or overrides failed")
    reject(owner, 409, "/repos", repo_input)
    guest.api(*invite)
    member = guest.api(company)
    check(member["member_count"] == 3 and not {"contact", "reason", "balance_fen"} & member.keys(),
          "Ordinary member received private fields")
    reject(guest, 403, ledger)
    reject(guest, 403, apply, form)
    check(manager.api(company) == owner.api(company) and manager.items(ledger) == admin.items(ledger),
          "Company admin account visibility mismatch")
    change_to(repo_limit=1)
    repo = owner.api("/repos", repo_input)
    check(repo["status"] == "active" and owner.api(company)["repo_count"] == 1, "Repository not counted")
    reject(admin, 403, "/repos/" + repo["id"])
    small = change_to(repo_limit=0, member_limit=1, billing_mode="fixed", allow_byok=False)
    check(small["repo_count"] == 1 and small["member_count"] == 3 and not small["allow_byok"]
          and small["billing_mode"] == "fixed" and owner.api("/repos/" + repo["id"])["status"] == "active",
          "Quota reduction modified existing resources")
    member_path = f"/spaces/{sid}/members/" + guest.api("/me")["id"]
    enable = dict(role="observer", active=True)
    owner.api(member_path, enable | dict(active=False), "PUT")
    reject(guest, 403, company)
    reject(owner, 409, member_path, enable, "PUT")
    repo_path = "/repos/" + repo["id"]
    detached = owner.api(repo_path, dict(confirm=True, status="detached", delete_hook=True,
                         version=owner.api(repo_path)["version"]), "PATCH")
    check(owner.api(company)["repo_count"] == 0, "Detached repository still counted")
    reconnect = dict(confirm=True, status="pending", version=detached["version"])
    reject(owner, 409, repo_path, reconnect, "PATCH")
    change_to(member_limit=3)
    owner.api(member_path, enable, "PUT")
    print("Concurrent grants, renewals, snapshots, repository and member limits passed", flush=True)

    suspended = change_to(status="suspended", reason=REASON)
    check(not suspended["entitled"] and suspended["reason"] == REASON, "Suspension failed")
    owner.api(member_path, enable | dict(active=False), "PUT")
    reject(owner, 403, member_path, enable, "PUT")
    reject(admin, 409, change, dict(version=suspended["version"], status="rejected"), "PUT")
    admin.api(SYSTEM, dict(version=2, enabled=False), "PUT")
    check(owner.api(company)["managed"] and not owner.api(company)["saas_enabled"]
          and not owner.api(personal)["managed"] and not owner.api(untouched)["managed"]
          and guest.api(second)["managed"] and guest.api(second)["entitled"],
          "Managed company escaped enforcement or global flag leaked")
    reject(owner, 403, member_path, enable, "PUT")
    reject(owner, 403, untouched + "/apply", form)
    reject(owner, 409, repo_path, reconnect, "PATCH")
    restored = change_to(status="active")
    check(restored["entitled"] and restored["expires_at"] == suspended["expires_at"]
          and restored["reason"] == "", "Resume altered expiry or retained stale reason")
    owner.api(member_path, enable, "PUT")
    check(change_to(expires_at=None)["expires_at"] is None, "Explicit expiry clear ignored")
    expiry = "2000-01-01T00:00:00+08:00"
    check(not change_to(expires_at=expiry)["entitled"], "Expired grant still active")
    owner.api(member_path, enable | dict(active=False), "PUT")
    reject(owner, 403, member_path, enable, "PUT")
    result = change_to(plan_id=plus["id"])
    check(result["entitled"] and result["balance_fen"] == 0 and abs(
          (datetime.fromisoformat(result["expires_at"]) - datetime.now(timezone.utc)
           - timedelta(days=30)).total_seconds()) < 60, "Expired same-plan renewal must restart now")
    owner.api(member_path, enable, "PUT")
    check(owner.api(repo_path, reconnect, "PATCH")["status"] == "pending"
          and owner.api(company)["repo_count"] == 1, "Repository reactivation failed")
    manager_path = f"/spaces/{sid}/members/" + manager.api("/me")["id"]
    owner.api(manager_path, enable, "PUT")
    reject(manager, 403, ledger)
    check("contact" not in manager.api(company), "Demotion ignored")
    rows = owner.items(ledger)
    check(len(rows) == 9 and all(r["space_id"] == sid and r["amount_fen"] == 0 and r["balance_fen"] == 0
          and r["kind"] == "package" and r["detail"]["source"] == "admin" for r in rows),
          "Unexpected ledger count, money movement or cross-tenant entry")
    check(admin.api(ledger + "?page_size=2&page=2") == dict(total=len(rows), items=rows[2:4])
          and len(guest.items(second + "/ledger")) == 1, "Ledger pagination leaked another tenant")
    check(f.sql("SELECT count(*) FROM saas_orders") == "0", "Manual grant created a payment")
    actions = set(f.sql("SELECT DISTINCT action FROM audit_events WHERE action LIKE 'saas.%'").splitlines())
    check({"saas.settings.changed", "saas.company.changed", "saas.company.applied",
           "saas.plan.created", "saas.plan.changed"} <= actions, "Missing audits")
    check(f.sql("SELECT count(*) FROM audit_events WHERE detail::text LIKE '%隔离联系方式%' "
                "OR detail::text LIKE '%内部说明%'") == "0", "Private audit data")
    # Revoke privileges in the disposable database without replacing the existing session.
    f.docker("exec", "-i", f.pg, "psql", "-XqAt", "-U", "rh", "-d", "rh", "-v", "ON_ERROR_STOP=1",
             data="UPDATE users SET is_admin=false WHERE is_admin;")
    reject(admin, 403, SYSTEM)
    reject(admin, 403, SYSTEM, dict(version=3, enabled=True), "PUT")
    reject(admin, 403, change, dict(version=result["version"], status="suspended"), "PUT")
    reject(admin, 403, ledger)
    f.docker("exec", "-i", f.pg, "psql", "-XqAt", "-U", "rh", "-d", "rh", "-v", "ON_ERROR_STOP=1",
             data="UPDATE users SET active=false WHERE email='owner@example.test';")
    reject(owner, 401, company)
    reject(owner, 401, ledger)
    print("Suspension, recovery, expiry, tenant ledger, audits and DB role revocation passed", flush=True)


def main():
    check(len(sys.argv) == 1 and Path.cwd() == ROOT, "Run python3 scripts/verify-companies.py from root")
    check(BRIDGE["BIN"].is_file(), "Build backend/target/debug/reviewhub first")
    os.umask(0o077)
    signal.signal(signal.SIGTERM, BRIDGE["stop"])
    with tempfile.TemporaryDirectory(prefix="rh-companies-") as directory, contextlib.ExitStack() as cleanup:
        f = Fixture(Path(directory), cleanup)
        try:
            f.databases()
            mail = mailbox(f)
            f.boot()
            exercise(f, mail)
        finally:
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
    print("PASS company APIs. Disposable local services removed. No payment or cloud provider used.")


if __name__ == "__main__":
    try:
        main()
    except Failure as exc:
        sys.exit(f"FAIL {exc}")
    except Exception as exc:
        line = next(f.lineno for f in reversed(traceback.extract_tb(exc.__traceback__)) if f.filename == __file__)
        sys.exit(f"FAIL {type(exc).__name__} at verify-companies.py:{line}")
