-- Reuse the space-scoped wallet and immutable ledger. A personal wallet has
-- one owner, no enterprise subscription and never enters the approval queue.
ALTER TABLE saas_companies DROP CONSTRAINT saas_companies_status_check;
ALTER TABLE saas_companies ADD CONSTRAINT saas_companies_status_check CHECK (
    status IN ('draft','pending','active','rejected','suspended')
    OR (status='personal' AND plan_id IS NULL AND expires_at IS NULL
        AND billing_mode='metered' AND allow_byok AND member_limit=1)
);

CREATE FUNCTION saas_init_personal() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO saas_companies(space_id,status,allow_byok,billing_mode)
    VALUES(NEW.id,'personal',true,'metered');
    RETURN NEW;
END $$;
CREATE TRIGGER saas_new_personal AFTER INSERT ON spaces FOR EACH ROW
    WHEN (NEW.kind='personal') EXECUTE FUNCTION saas_init_personal();
INSERT INTO saas_companies(space_id,status,allow_byok,billing_mode)
SELECT id,'personal',true,'metered' FROM spaces WHERE kind='personal';

-- A NULL limit skips the enterprise repository quota in saas_check_capacity.
-- Keep team subscriptions enforced even when new subscriptions are disabled.
CREATE OR REPLACE VIEW saas_access AS
SELECT s.id AS space_id,
       (g.enabled OR c.status NOT IN ('draft','personal')) AS managed,
       CASE WHEN s.kind='personal' THEN g.enabled AND c.status='personal'
            ELSE coalesce(c.status='active' AND c.expires_at > clock_timestamp(),false) END AS entitled,
       c.status, CASE WHEN s.kind='team' THEN c.repo_limit END AS repo_limit,
       c.member_limit,c.allow_byok,c.billing_mode,c.expires_at,c.balance_fen
FROM spaces s CROSS JOIN saas_settings g
JOIN saas_companies c ON s.id=c.space_id;
