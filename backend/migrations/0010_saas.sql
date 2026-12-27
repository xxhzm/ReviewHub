-- Team space is the durable tenant ID. Preserve existing self-hosted deployments.
CREATE TABLE saas_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
    enabled boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1
);
INSERT INTO saas_settings DEFAULT VALUES;

CREATE TABLE saas_plans (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name text NOT NULL CHECK(length(btrim(name)) BETWEEN 1 AND 80),
    description text NOT NULL DEFAULT '' CHECK(length(description)<=1000),
    price_fen bigint NOT NULL CHECK(price_fen BETWEEN 1 AND 100000000),
    days int NOT NULL CHECK(days BETWEEN 1 AND 3660),
    repo_limit int NOT NULL CHECK(repo_limit BETWEEN 0 AND 1000000),
    member_limit int NOT NULL CHECK(member_limit BETWEEN 1 AND 1000000),
    allow_byok boolean NOT NULL DEFAULT false,
    billing_mode text NOT NULL CHECK(billing_mode IN ('fixed','metered')),
    enabled boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE saas_companies (
    space_id uuid PRIMARY KEY REFERENCES spaces(id),
    company_name text NOT NULL DEFAULT '' CHECK(length(company_name)<=100),
    -- Sealed UTF-8. API limits the plaintext to 150 and 500 characters respectively.
    contact text NOT NULL DEFAULT '' CHECK(length(contact)<=1400),
    status text NOT NULL DEFAULT 'draft' CHECK(status IN ('draft','pending','active','rejected','suspended')),
    reason text NOT NULL DEFAULT '' CHECK(length(reason)<=4200),
    plan_id uuid REFERENCES saas_plans(id),
    plan_name text,
    expires_at timestamptz,
    repo_limit int NOT NULL DEFAULT 0 CHECK(repo_limit BETWEEN 0 AND 1000000),
    member_limit int NOT NULL DEFAULT 1 CHECK(member_limit BETWEEN 1 AND 1000000),
    allow_byok boolean NOT NULL DEFAULT false,
    billing_mode text NOT NULL DEFAULT 'fixed' CHECK(billing_mode IN ('fixed','metered')),
    balance_fen bigint NOT NULL DEFAULT 0 CHECK(balance_fen BETWEEN 0 AND 9000000000000),
    version bigint NOT NULL DEFAULT 1,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX saas_company_status ON saas_companies(status,updated_at DESC);
INSERT INTO saas_companies(space_id) SELECT id FROM spaces WHERE kind='team';
CREATE FUNCTION saas_init_company() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO saas_companies(space_id) VALUES(NEW.id);
    RETURN NEW;
END $$;
CREATE TRIGGER saas_new_team AFTER INSERT ON spaces FOR EACH ROW
    WHEN (NEW.kind='team') EXECUTE FUNCTION saas_init_company();

-- When hosting is off, only untouched spaces keep the original self-hosted behavior.
-- A tenant already enrolled cannot escape its billing rules by changing the global flag.
CREATE VIEW saas_access AS
SELECT s.id AS space_id,
       (g.enabled OR coalesce(c.status <> 'draft',false)) AS managed,
       coalesce(c.status='active' AND c.expires_at > clock_timestamp(),false) AS entitled,
       c.status,c.repo_limit,c.member_limit,c.allow_byok,c.billing_mode,c.expires_at,c.balance_fen
FROM spaces s CROSS JOIN saas_settings g
LEFT JOIN saas_companies c ON s.id=c.space_id;

-- AFTER skips INSERT ... ON CONFLICT DO NOTHING. Serialize additions with plan changes.
CREATE FUNCTION saas_check_capacity() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    rights record;
    used bigint;
    is_repo boolean := TG_TABLE_NAME='repositories';
BEGIN
    IF is_repo THEN
        IF NEW.status='detached' OR (TG_OP='UPDATE' AND OLD.status<>'detached' AND OLD.space_id=NEW.space_id) THEN
            RETURN NEW;
        END IF;
    ELSE
        IF NOT NEW.active OR (TG_OP='UPDATE' AND OLD.active AND OLD.space_id=NEW.space_id) THEN
            RETURN NEW;
        END IF;
        -- A newly created team must be able to have its first owner before onboarding.
        IF TG_OP='INSERT' AND NEW.role='owner' AND EXISTS (
            SELECT FROM spaces s WHERE s.id=NEW.space_id AND s.owner_id=NEW.user_id
        ) AND NOT EXISTS (
            SELECT FROM memberships m WHERE m.space_id=NEW.space_id AND m.id<>NEW.id
        ) THEN
            RETURN NEW;
        END IF;
    END IF;
    PERFORM 1 FROM saas_settings WHERE singleton FOR SHARE;
    PERFORM 1 FROM saas_companies WHERE space_id=NEW.space_id FOR UPDATE;
    SELECT * INTO STRICT rights FROM saas_access WHERE space_id=NEW.space_id;
    IF NOT rights.managed THEN RETURN NEW; END IF;
    IF NOT rights.entitled THEN
        RAISE EXCEPTION 'company not entitled' USING ERRCODE='RH001';
    END IF;
    IF is_repo THEN
        SELECT count(*) INTO used FROM repositories WHERE space_id=NEW.space_id AND status<>'detached';
        IF used>rights.repo_limit THEN
            RAISE EXCEPTION 'repository quota exhausted' USING ERRCODE='RH002';
        END IF;
    ELSE
        SELECT count(*) INTO used FROM memberships WHERE space_id=NEW.space_id AND active;
        IF used>rights.member_limit THEN
            RAISE EXCEPTION 'member quota exhausted' USING ERRCODE='RH003';
        END IF;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER saas_repo_quota AFTER INSERT OR UPDATE OF status,space_id ON repositories
    FOR EACH ROW EXECUTE FUNCTION saas_check_capacity();
CREATE TRIGGER saas_seat_quota AFTER INSERT OR UPDATE OF active,space_id ON memberships
    FOR EACH ROW EXECUTE FUNCTION saas_check_capacity();

CREATE TABLE saas_ledger (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    space_id uuid NOT NULL REFERENCES saas_companies(space_id),
    kind text NOT NULL CHECK(kind IN ('topup','model','release','fixed','byok','package')),
    reference text NOT NULL CHECK(length(reference) BETWEEN 1 AND 150),
    amount_fen bigint NOT NULL CHECK(amount_fen BETWEEN -100000000 AND 100000000),
    balance_fen bigint NOT NULL CHECK(balance_fen>=0),
    detail jsonb NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(space_id,kind,reference),
    CHECK (CASE WHEN kind='model' THEN amount_fen<0
                WHEN kind IN ('topup','release') THEN amount_fen>0
                ELSE amount_fen=0 END)
);
CREATE INDEX saas_ledger_history ON saas_ledger(space_id,created_at DESC);
CREATE TRIGGER saas_ledger_immutable BEFORE UPDATE OR DELETE ON saas_ledger
    FOR EACH ROW EXECUTE FUNCTION rh_append_only();

-- One monetary change per business reference. Call inside the order/usage transaction.
CREATE FUNCTION saas_post(sid uuid, entry_kind text, ref text, delta bigint, info jsonb)
RETURNS boolean LANGUAGE plpgsql AS $$
DECLARE
    funds bigint;
    posted bigint;
BEGIN
    SELECT balance_fen INTO STRICT funds FROM saas_companies WHERE space_id=sid FOR UPDATE;
    SELECT amount_fen INTO posted FROM saas_ledger WHERE space_id=sid AND kind=entry_kind AND reference=ref;
    IF FOUND THEN
        IF posted<>delta THEN RAISE EXCEPTION 'inconsistent posting' USING ERRCODE='RH005'; END IF;
        RETURN false;
    END IF;
    IF funds+delta<0 THEN RAISE EXCEPTION 'insufficient funds' USING ERRCODE='RH004'; END IF;
    INSERT INTO saas_ledger(space_id,kind,reference,amount_fen,balance_fen,detail)
      VALUES(sid,entry_kind,ref,delta,funds+delta,info);
    IF delta<>0 THEN UPDATE saas_companies SET balance_fen=funds+delta WHERE space_id=sid; END IF;
    RETURN true;
END $$;
