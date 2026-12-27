-- Existing plans and saved order snapshots are enterprise products.
ALTER TABLE saas_plans ADD COLUMN audience text NOT NULL DEFAULT 'enterprise'
    CHECK (audience IN ('enterprise','personal'));
-- Personal access keeps its single owner, independent wallet and BYOK.
-- Enterprise repo/seat quotas do not apply to a personal subscription.
ALTER TABLE saas_plans ADD CONSTRAINT personal_plan_rights CHECK (
    audience <> 'personal' OR
    (member_limit=1 AND repo_limit=0 AND allow_byok AND billing_mode='fixed')
);
CREATE INDEX saas_plan_catalog ON saas_plans(audience,enabled,price_fen,id);

ALTER TABLE saas_companies DROP CONSTRAINT saas_companies_status_check;
ALTER TABLE saas_companies ADD CONSTRAINT saas_companies_status_check CHECK (
    status IN ('draft','pending','active','rejected','suspended')
    OR (status='personal' AND allow_byok AND member_limit=1 AND repo_limit=0 AND
        ((plan_id IS NULL AND expires_at IS NULL AND billing_mode='metered')
         OR (plan_id IS NOT NULL AND expires_at IS NOT NULL AND billing_mode='fixed')))
);

-- Retain the last paid snapshot for receipts. Determine the effective billing
-- mode on every read, including worker dispatch, without relying on a timer.
CREATE OR REPLACE VIEW saas_access AS
SELECT s.id AS space_id,
       (g.enabled OR c.status NOT IN ('draft','personal') OR active.personal) AS managed,
       CASE WHEN s.kind='personal' THEN g.enabled OR active.personal
            ELSE coalesce(c.status='active' AND c.expires_at > statement_timestamp(),false) END AS entitled,
       c.status, CASE WHEN s.kind='team' THEN c.repo_limit END AS repo_limit,
       c.member_limit,c.allow_byok,
       CASE WHEN s.kind='personal' AND NOT active.personal THEN 'metered'
            ELSE c.billing_mode END AS billing_mode,
       c.expires_at,c.balance_fen
FROM spaces s CROSS JOIN saas_settings g
JOIN saas_companies c ON s.id=c.space_id
CROSS JOIN LATERAL (
    SELECT c.status='personal' AND c.plan_id IS NOT NULL
       AND c.expires_at > statement_timestamp() AS personal
) active;
