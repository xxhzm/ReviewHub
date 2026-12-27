#!/usr/bin/env python3
"""Exercise production defaults and a phone-only company owner in separate disposable databases."""
import contextlib
import json
import os
from pathlib import Path
import runpy
import secrets
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlsplit


ROOT = Path(__file__).resolve().parents[1]
bridge = runpy.run_path(str(ROOT / "scripts/verify-bridge.py"))
BIN, Fixture, check = bridge["BIN"], bridge["Fixture"], bridge["check"]


class Sms(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.headers.get("x-acs-action") != "SendSms":
            self.send_error(400)
            return
        params = parse_qs(urlsplit(self.path).query)
        self.server.pin = json.loads(params["TemplateParam"][0])["code"]
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"Code":"OK"}')


def boot(f):
    email, password = "owner@example.test", secrets.token_hex(20)
    f.command(BIN, "init-admin", email, env=f.env, data=password + "\n")
    api = f.start(BIN, "api", env=f.env)
    worker = f.start(BIN, "worker", env=f.env)

    def ready():
        check(api.poll() is None and worker.poll() is None, "Service exited")
        try:
            return json.loads(f.hub.request("/health/ready", expected=(200, 503))[0])["ready"]
        except OSError:
            return False

    bridge["wait"]("ReviewHub", ready)
    flags = f.hub.api("/auth/config")
    check(all(flags[k] is False for k in ("sms_enabled", "sms_registration", "github_enabled",
                                          "github_registration")), "Login options should be off")
    check(f.sql("SELECT count(*) FROM saas_settings WHERE enabled") == "0", "Unexpected SaaS mode")
    check(f.sql("SELECT count(*) FROM saas_alipay WHERE enabled") == "0", "Unexpected payment mode")
    if f.env["APP_PROFILE"] == "demo":
        admin = bridge["Client"](f.api_port)
        check(admin.api("/auth/login", dict(email=email, password=password))["is_admin"], "Login failed")
        return admin


def defaults(f):
    # Local storage and loopback only. No SMTP or model requests are issued.
    f.env.update(APP_PROFILE="prod", PUBLIC_BASE_URL="https://hub.example.invalid", HOOK_BASE_URL="",
                 SMTP_HOST="smtp.example.invalid", SMTP_USER="fixture", SMTP_PASSWORD=secrets.token_hex(32),
                 SMTP_FROM="hub@example.invalid", MODEL_BASE_URL="", MODEL_API_KEY="", MODEL_NAME="",
                 MODEL_ALLOWED_URLS="https://one.example.invalid/v1,https://two.example.invalid/v1")
    result = subprocess.run([BIN, "api"], env=dict(f.env, MODEL_NAME="only"), cwd=f.root,
                            timeout=10, capture_output=True)
    check(result.returncode and b"MODEL_BASE_URL" in result.stdout + result.stderr, "Incomplete fallback")
    boot(f)
    print("Production profile started without fallback. Partial fallback rejected. New options disabled.")


def phone_owner(f):
    sms = f.cleanup.enter_context(HTTPServer(("127.0.0.1", 0), Sms))
    threading.Thread(target=sms.serve_forever, daemon=True).start()
    f.cleanup.callback(sms.shutdown)
    f.env.update(REGISTRATION_MODE="open", RH_TEST_SMS_URL=f"http://127.0.0.1:{sms.server_port}")
    check(f.env["APP_PROFILE"] == "demo", "Expected demo profile")
    admin = boot(f)
    quick = "/system/quick-login"
    admin.api(quick, dict(version=1, sms_enabled=True, sms_registration=True, sms_sign_name="本机测试",
                         sms_template_code="SMS_100001", sms_code_param="code",
                         sms_access_key_id=secrets.token_hex(24), sms_access_key_secret=secrets.token_hex(24)),
              "PUT")
    plan = admin.api("/system/plans", dict(name="Starter", description="Fixture", price_fen=101,
                     days=10, repo_limit=3, member_limit=2, allow_byok=True, billing_mode="fixed", enabled=True))
    admin.api("/system/saas", dict(version=1, enabled=True), "PUT")
    phone = "13900000001"
    f.hub.api("/auth/sms/send", dict(phone=phone))
    f.hub.api("/auth/sms/login", dict(phone=phone, code=sms.pin))
    owner = f.hub.api("/me")
    check(not owner["email"] and not owner["is_admin"] and not owner["has_password"], "Wrong owner")
    sid = f.hub.api("/spaces", dict(name="无邮箱测试团队"))["id"]
    path = "/companies/" + sid
    pending = f.hub.api(path + "/apply", dict(version=1, company_name="手机入驻测试企业", contact="测试联系人"))
    check(pending["status"] == "pending" and not pending["entitled"], "Granted before approval")
    admin.api("/system" + path, dict(version=pending["version"], status="active", plan_id=plan["id"]), "PUT")
    company = f.hub.api(path)
    check(company["entitled"] and company["member_count"] == 1 and company["repo_count"] == 0
          and company["repo_limit"] == 3 and company["allow_byok"], "Incorrect company benefits")
    check(len(f.hub.items(path + "/ledger")) == 1, "Expected one administrative grant")
    admin.api(quick, dict(version=2, sms_enabled=False, sms_registration=False), "PUT")
    check(not f.hub.api("/auth/config")["sms_enabled"], "SMS still enabled")
    check(f.hub.api("/me")["id"] == owner["id"] and f.hub.api(path)["entitled"], "Owner changed")
    print("Phone-only registration, application, approval, package, quota and existing session verified.")


if __name__ == "__main__":
    os.umask(0o077)
    check(BIN.is_file(), "Build the debug backend first")
    for run in (defaults, phone_owner):
        with tempfile.TemporaryDirectory(prefix="rh-enroll-") as folder, contextlib.ExitStack() as cleanup:
            fixture = Fixture(Path(folder), cleanup)
            fixture.databases()
            run(fixture)
