DO $$
BEGIN
  IF NOT EXISTS(SELECT 1 FROM quick_login_settings WHERE NOT (sms_enabled OR sms_registration OR github_enabled OR github_registration))
    OR NOT EXISTS(SELECT 1 FROM saas_settings WHERE NOT enabled)
    OR (SELECT count(*) FROM saas_alipay WHERE NOT enabled) <> 2
    OR NOT EXISTS(SELECT 1 FROM saas_access a JOIN saas_companies c USING(space_id)
       JOIN spaces s ON s.id=c.space_id JOIN users u ON u.id=s.owner_id
       WHERE NOT a.managed AND NOT a.entitled AND c.status='draft' AND c.balance_fen=0 AND u.email='restore@example.test')
    OR NOT EXISTS(SELECT 1 FROM writebacks WHERE status='SENT' AND remote_id='100')
    OR NOT EXISTS(SELECT 1 FROM review_runs WHERE decision='FAIL')
    OR NOT EXISTS(SELECT 1 FROM writebacks WHERE status='LOCAL_ONLY')
    OR EXISTS (SELECT 1 FROM saas_ledger)
    OR EXISTS (SELECT 1 FROM saas_orders)
  THEN RAISE EXCEPTION 'upgrade invariants violated'; END IF;
END $$;
SELECT '0006 -> 0012, existing team, report and writebacks retained, quick-login, SaaS and payments off, empty ledger' AS result;
