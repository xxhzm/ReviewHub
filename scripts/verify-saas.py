#!/usr/bin/env python3
"""Connect the local Alipay, model, and real Git fixtures in one disposable tenant."""
import contextlib
import os
import runpy
import signal
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
payment = runpy.run_path(str(ROOT / "scripts/verify-alipay.py"))
models = runpy.run_path(str(ROOT / "scripts/verify-models.py"))
check = models["check"]


class CompanyFlow(models["Models"]):
    def checkout(self, body):
        # The sandbox URL is never followed. Only the local test service sees our disposable order.
        path = self.company + "/orders"
        start = self.hub.api(path, body)
        order = payment["cashier"](self.sandbox, start)
        receipt = payment["notice"](self, payment["trade"](order))
        check(order["status"] == "pending", "Order granted before payment")
        with ThreadPoolExecutor(max_workers=4) as pool:
            list(pool.map(lambda _: payment["notify"](self.api_port, receipt), range(4)))
        final = self.hub.api(path, body)
        check(final["order"]["id"] == order["id"] and final["order"]["status"] == "paid"
              and final["pay_url"] is None, "Order did not settle exactly once")

    def open_subscription(self):
        for pub in ("merchant", "platform"):
            payment["pair"](self, pub)
        self.sandbox = self.cleanup.enter_context(payment["ThreadingHTTPServer"](
            (payment["HOST"], 0), payment["Gateway"]))
        self.sandbox.fixture, self.sandbox.responses, self.sandbox.error = self, {}, False
        threading.Thread(target=self.sandbox.serve_forever, daemon=True).start()
        self.cleanup.callback(self.sandbox.shutdown)
        self.admin.api(payment["CONFIG"], dict(version=1, enabled=True, sandbox=True,
                       app_id=payment["APP"], seller_id=payment["SELLER"],
                       app_private_key=(self.root / "merchant.pem").read_text(),
                       alipay_public_key=(self.root / "platform.pub").read_text()), "PUT")
        # End the fixture's temporary trial. Only the signed notice grants the paid plan.
        self.grant(expires_at=None)
        check(not self.hub.api(self.company)["entitled"], "Trial still active")
        # Models.setup also verifies a disabled onboarding switch. Restore it to enable checkout.
        current = self.admin.api("/system/saas")
        check(not self.hub.api(self.company + "/orders")["payment_enabled"], "Closed platform sold a plan")
        self.admin.api("/system/saas", dict(version=current["version"], enabled=True), "PUT")
        plan = self.admin.api("/system/plans", dict(name="验收企业版", description="本地测试",
                    price_fen=3900, days=30, repo_limit=2, member_limit=2,
                    allow_byok=False, billing_mode="metered", enabled=True))
        self.checkout(payment["package"](plan))
        row = self.hub.api(self.company)
        check(row["entitled"] and row["plan_id"] == plan["id"] and row["repo_count"] == 1
              and row["member_count"] == 1 and row["balance_fen"] == 0, "Wrong plan grant")
        print("Signed test checkout activated the selected plan once, without adding credit", flush=True)

    def fund(self, amount):
        self.checkout(payment["topup"](amount))
        check(self.balance() == amount, "Top-up and balance disagree")

    def race_limits(self):
        # Exercise the exact trigger paths for new and reactivated resources, in separate PG sessions.
        self.execute("""
          CREATE FUNCTION fixture_add(sid uuid, n int, repo boolean) RETURNS int LANGUAGE plpgsql AS $$
          DECLARE uid uuid;
          BEGIN
            IF repo THEN
              INSERT INTO repositories(space_id,instance_id,external_id,path,default_branch,owner_id,mode)
              SELECT sid,instance_id,'sample-'||n,'sample/'||n,'main',owner_id,'team'
              FROM repositories WHERE space_id=sid AND status='active' LIMIT 1;
            ELSE
              INSERT INTO users(email) VALUES ('quota-'||n||'@example.test') RETURNING id INTO uid;
              INSERT INTO memberships(space_id,user_id,role) VALUES(sid,uid,'observer');
            END IF;
            PERFORM pg_sleep(0.35);
            RETURN 1;
          EXCEPTION WHEN SQLSTATE 'RH002' THEN RETURN 2;
                    WHEN SQLSTATE 'RH003' THEN RETURN 3;
          END $$""")
        for repo, refused in (("true", "2"), ("false", "3")):
            with ThreadPoolExecutor(max_workers=6) as pool:
                outcomes = list(pool.map(lambda n: self.execute(
                    f"SELECT fixture_add('{self.sid}',{n},{repo})"), range(6)))
            check(outcomes.count("1") == 1 and outcomes.count(refused) == 5, "Quota race")
        row = self.hub.api(self.company)
        check(row["repo_count"] == row["member_count"] == 2, "Wrong occupied counts")
        self.execute(f"""UPDATE repositories SET status='detached' WHERE space_id='{self.sid}' AND status='pending';
            UPDATE memberships SET active=false WHERE space_id='{self.sid}' AND role='observer';
            SELECT fixture_add('{self.sid}',21,true); SELECT fixture_add('{self.sid}',21,false);
            DO $$ BEGIN
              BEGIN UPDATE repositories SET status='pending' WHERE space_id='{self.sid}' AND status='detached';
                RAISE EXCEPTION 'reactivation exceeded repository quota';
              EXCEPTION WHEN SQLSTATE 'RH002' THEN NULL; END;
              BEGIN UPDATE memberships SET active=true WHERE space_id='{self.sid}' AND NOT active;
                RAISE EXCEPTION 'reactivation exceeded member quota';
              EXCEPTION WHEN SQLSTATE 'RH003' THEN NULL; END;
            END $$""")
        print("Six writers per final slot, one success each. Detach, release and reactivation verified.", flush=True)

    def reconcile(self):
        entries = self.hub.items(self.company + "/ledger?page_size=100")
        charges = sorted(row["amount_fen"] for row in entries if row["amount_fen"])
        orders = self.hub.items(self.company + "/orders")
        check(charges == [-11, -7, 18] and sum(charges) == self.balance() == 0,
              "Customer ledger does not reconcile")
        check(len(orders) == 2 and all(o["status"] == "paid" for o in orders)
              and sorted(o["amount_fen"] for o in orders) == [18, 3900], "Wrong paid orders")
        check(self.sql(f"SELECT balance_fen FROM saas_companies WHERE space_id='{self.other}'") == "0",
              "Second tenant credited or debited")
        check(not self.sandbox.error, "Local checkout protocol failed")
        print("3900 fen package, 18 fen credit, 7 + 11 fen usage, fixed and BYOK free, final balance 0", flush=True)


def main():
    check(len(sys.argv) == 1 and Path.cwd() == ROOT and models["BIN"].is_file(), "Build the debug backend first")
    os.umask(0o077)
    signal.signal(signal.SIGTERM, models["BRIDGE"]["stop"])
    with tempfile.TemporaryDirectory(prefix="rh-company-") as folder, contextlib.ExitStack() as cleanup:
        f = CompanyFlow(Path(folder), cleanup)
        try:
            f.setup()
            f.open_subscription()
            f.race_limits()
            f.routing()
            f.own()
            f.reconcile()
        finally:
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
    print("PASS local SaaS flow. No external transactions. Temporary services removed.")


if __name__ == "__main__":
    main()
