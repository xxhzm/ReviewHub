-- Unbound accounts have no email identity. Retain the unique constraint on verified addresses.
ALTER TABLE users ALTER COLUMN email DROP NOT NULL;

CREATE TABLE quick_login_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    version bigint NOT NULL DEFAULT 1,
    sms_enabled boolean NOT NULL DEFAULT false,
    sms_registration boolean NOT NULL DEFAULT false CHECK (NOT sms_registration OR sms_enabled),
    sms_sign_name text NOT NULL DEFAULT '',
    sms_template_code text NOT NULL DEFAULT '',
    sms_code_param text NOT NULL DEFAULT 'code',
    sms_access_key_id_cipher text,
    sms_access_key_secret_cipher text,
    github_enabled boolean NOT NULL DEFAULT false,
    github_registration boolean NOT NULL DEFAULT false CHECK (NOT github_registration OR github_enabled),
    github_client_id text NOT NULL DEFAULT '',
    github_client_secret_cipher text,
    updated_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO quick_login_settings DEFAULT VALUES;

-- One pending email per account. A resend replaces the code, including across sessions.
CREATE TABLE email_bind_challenges (
    user_id uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    session_digest text NOT NULL,
    email text NOT NULL,
    digest text NOT NULL,
    attempts int NOT NULL DEFAULT 0,
    expires_at timestamptz NOT NULL
);
CREATE INDEX expired_email_bind ON email_bind_challenges(expires_at);
