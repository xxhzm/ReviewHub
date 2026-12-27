-- Site-wide GitHub.com identities never grant Git instance or repository access.
CREATE TABLE github_identities (
    user_id uuid PRIMARY KEY REFERENCES users,
    external_id text NOT NULL UNIQUE CHECK (external_id ~ '^[1-9][0-9]{0,19}$'),
    login text NOT NULL CHECK (length(btrim(login)) BETWEEN 1 AND 100),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE github_states (
    digest text PRIMARY KEY,
    browser_digest text NOT NULL,
    settings_version bigint NOT NULL,
    registration_requested boolean NOT NULL,
    user_id uuid REFERENCES users ON DELETE CASCADE,
    session_digest text,
    encrypted_verifier text NOT NULL,
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (user_id IS NULL OR session_digest IS NOT NULL)
);
CREATE INDEX github_states_expiry ON github_states(expires_at);
