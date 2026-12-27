-- Grace period after expiry. This does not extend the lifetime of any credential.
ALTER TABLE system_settings
    ADD COLUMN identity_retention_days integer NOT NULL DEFAULT 7
    CHECK (identity_retention_days BETWEEN 1 AND 365);

-- sessions and oauth_states already have expiration indexes in 0001.
CREATE INDEX expired_verification_tokens ON verification_tokens(expires_at);
