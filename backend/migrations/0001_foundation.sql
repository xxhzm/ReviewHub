CREATE TABLE users (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), email text NOT NULL UNIQUE CHECK (email=lower(btrim(email))),
 password_hash text, verified_at timestamptz, active boolean NOT NULL DEFAULT true,
 is_admin boolean NOT NULL DEFAULT false,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE system_settings (
 singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
 registration_mode text CHECK (registration_mode IN ('invite','open')),
 version bigint NOT NULL DEFAULT 1, updated_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO system_settings DEFAULT VALUES;

CREATE TABLE spaces (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), name text NOT NULL CHECK(length(btrim(name)) BETWEEN 1 AND 100),
 kind text NOT NULL CHECK(kind IN ('personal','team')), owner_id uuid NOT NULL REFERENCES users,
 version bigint NOT NULL DEFAULT 1,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX personal_owner ON spaces(owner_id) WHERE kind='personal';
CREATE TABLE memberships (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), space_id uuid NOT NULL REFERENCES spaces,
 user_id uuid NOT NULL REFERENCES users, role text NOT NULL CHECK(role IN ('owner','admin','reviewer','developer','observer')),
 active boolean NOT NULL DEFAULT true, version bigint NOT NULL DEFAULT 1,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
 UNIQUE(space_id,user_id), CHECK(role<>'owner' OR active)
);
CREATE UNIQUE INDEX space_owner ON memberships(space_id) WHERE role='owner';
CREATE INDEX user_spaces ON memberships(user_id,active);
CREATE TABLE repo_members (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), space_id uuid NOT NULL, repo_id uuid NOT NULL, user_id uuid NOT NULL,
 role text NOT NULL CHECK(role IN ('owner','admin','reviewer','developer','observer')),
 active boolean NOT NULL DEFAULT true, version bigint NOT NULL DEFAULT 1,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
 UNIQUE(repo_id,user_id), UNIQUE(space_id,repo_id,user_id), CHECK(role<>'owner' OR active),
 FOREIGN KEY(space_id,user_id) REFERENCES memberships(space_id,user_id)
);
CREATE UNIQUE INDEX repo_owner ON repo_members(repo_id) WHERE role='owner';
CREATE INDEX user_repos ON repo_members(user_id,space_id,active);
CREATE TABLE role_permissions (
 space_id uuid NOT NULL REFERENCES spaces, repo_id uuid NOT NULL,
 role text NOT NULL CHECK(role IN ('admin','reviewer','developer','observer')),
 permissions text[] NOT NULL CHECK('view'=ANY(permissions) AND permissions <@ ARRAY['view','manage','connect','invite','request','approve','merge','audit']),
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
 PRIMARY KEY(repo_id,role)
);

CREATE FUNCTION rh_permissions(rid uuid, r text) RETURNS text[] LANGUAGE sql STABLE AS $$
 SELECT COALESCE((SELECT permissions FROM role_permissions WHERE repo_id=rid AND role=r),
 CASE r
 WHEN 'owner' THEN ARRAY['view','manage','connect','invite','request','approve','merge','owner','audit']
 WHEN 'admin' THEN ARRAY['view','manage','connect','invite','request','merge','audit']
 WHEN 'reviewer' THEN ARRAY['view','request','approve','merge','audit']
 WHEN 'developer' THEN ARRAY['view','request','merge']
 WHEN 'observer' THEN ARRAY['view']
 ELSE ARRAY[]::text[] END)
$$;
CREATE FUNCTION rh_can(rid uuid,r text,p text) RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT p=ANY(rh_permissions(rid,r))
$$;

CREATE TABLE sessions (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), user_id uuid NOT NULL REFERENCES users,
 digest text NOT NULL UNIQUE, expires_at timestamptz NOT NULL,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX user_sessions ON sessions(user_id);
CREATE INDEX expire_sessions ON sessions(expires_at);
CREATE TABLE invitations (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), space_id uuid NOT NULL REFERENCES spaces,
 inviter_id uuid NOT NULL REFERENCES users, email text NOT NULL,
 role text NOT NULL CHECK(role IN ('admin','reviewer','developer','observer')),
 digest text NOT NULL UNIQUE, expires_at timestamptz NOT NULL, used_at timestamptz,
 revoked_at timestamptz, attempts int NOT NULL DEFAULT 0,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX outstanding_invite ON invitations(space_id,email) WHERE used_at IS NULL AND revoked_at IS NULL;
CREATE TABLE verification_tokens (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), email text NOT NULL,
 purpose text NOT NULL CHECK(purpose IN ('verify','reset')), digest text NOT NULL,
 password_hash text, invitation_id uuid REFERENCES invitations, expires_at timestamptz NOT NULL,
 attempts int NOT NULL DEFAULT 0, used_at timestamptz,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
 UNIQUE(email,purpose)
);
CREATE TABLE auth_identities (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), instance_id uuid NOT NULL, external_id text NOT NULL,
 user_id uuid NOT NULL REFERENCES users, UNIQUE(instance_id,external_id), UNIQUE(instance_id,user_id),
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE oauth_clients (
 instance_id uuid PRIMARY KEY, space_id uuid NOT NULL REFERENCES spaces, client_id text NOT NULL,
 encrypted_secret text NOT NULL, version bigint NOT NULL DEFAULT 1,
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE oauth_states (
 digest text PRIMARY KEY, browser_digest text NOT NULL, instance_id uuid NOT NULL REFERENCES oauth_clients,
 client_version bigint NOT NULL, user_id uuid REFERENCES users, session_digest text,
 encrypted_verifier text NOT NULL, expires_at timestamptz NOT NULL, created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX expired_oauth ON oauth_states(expires_at);
CREATE TABLE audit_events (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), space_id uuid NOT NULL REFERENCES spaces, repo_id uuid,
 user_id uuid REFERENCES users, action text NOT NULL, detail jsonb NOT NULL DEFAULT '{}', trace_id uuid NOT NULL DEFAULT gen_random_uuid(),
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX space_audit ON audit_events(space_id,created_at DESC);
CREATE INDEX repo_audit ON audit_events(repo_id,created_at DESC);
CREATE FUNCTION rh_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 RAISE EXCEPTION 'audit events are append only';
END $$;
CREATE TRIGGER audit_immutable BEFORE UPDATE OR DELETE ON audit_events FOR EACH ROW EXECUTE FUNCTION rh_append_only();
CREATE TABLE notifications (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), space_id uuid NOT NULL REFERENCES spaces, repo_id uuid,
 user_id uuid NOT NULL REFERENCES users, action text NOT NULL, event_id uuid NOT NULL REFERENCES audit_events,
 read_at timestamptz, created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX user_notifications ON notifications(user_id,space_id,created_at DESC);

CREATE TABLE outbox_events (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), space_id uuid NOT NULL REFERENCES spaces, repo_id uuid NOT NULL,
 kind text NOT NULL CHECK(kind IN ('events','reviews','writebacks')), dedupe_key text NOT NULL,
 payload jsonb NOT NULL DEFAULT '{}', trace_id uuid NOT NULL DEFAULT gen_random_uuid(),
 status text NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','sending','sent','running','done','dead')),
 available_at timestamptz NOT NULL DEFAULT now(), lease_until timestamptz,
 sent_at timestamptz, last_error text, attempt int NOT NULL DEFAULT 0 CHECK(attempt>=0),
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
 UNIQUE(repo_id,kind,dedupe_key)
);
CREATE INDEX outbox_available ON outbox_events(status,available_at,created_at);
CREATE INDEX outbox_expired ON outbox_events(lease_until) WHERE status IN ('running','sending');
CREATE INDEX outbox_stranded ON outbox_events(sent_at) WHERE status='sent';
CREATE INDEX outbox_repo ON outbox_events(repo_id,created_at DESC);
