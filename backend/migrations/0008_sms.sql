CREATE TABLE sms_identities (
    user_id uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    phone_digest text UNIQUE NOT NULL CHECK (phone_digest ~ '^[0-9a-f]{64}$'),
    phone_masked text NOT NULL CHECK (phone_masked ~ '^1[3-9][0-9][*]{4}[0-9]{4}$'),
    created_at timestamptz NOT NULL DEFAULT now()
);

-- A single slot across both purposes. A new reservation supersedes even an
-- in-flight send. Only the matching successful provider response may arm it.
CREATE TABLE sms_challenges (
    id uuid PRIMARY KEY,
    phone_digest text NOT NULL UNIQUE CHECK (phone_digest ~ '^[0-9a-f]{64}$'),
    purpose text NOT NULL CHECK (purpose IN ('login', 'bind')),
    user_id uuid REFERENCES users(id) ON DELETE CASCADE,
    session_digest text,
    config_version bigint NOT NULL,
    digest text NOT NULL,
    attempts int NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 5),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    expires_at timestamptz NOT NULL,
    sent_at timestamptz,
    used_at timestamptz,
    CHECK ((purpose = 'login' AND user_id IS NULL AND session_digest IS NULL)
        OR (purpose = 'bind' AND user_id IS NOT NULL AND session_digest IS NOT NULL))
);
CREATE INDEX expired_sms ON sms_challenges(expires_at);
CREATE INDEX pending_sms_bind ON sms_challenges(user_id) WHERE used_at IS NULL;
