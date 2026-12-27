-- Private runtime metadata, installed after the shared SQLx migrations.
SELECT pg_advisory_xact_lock(16772001);
CREATE TABLE IF NOT EXISTS rh_runtime (
 singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
 paused boolean NOT NULL DEFAULT false,
 next_reconcile timestamptz NOT NULL DEFAULT now(),
 changed_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO rh_runtime DEFAULT VALUES ON CONFLICT DO NOTHING;
CREATE TABLE IF NOT EXISTS rh_requests (
 scope text NOT NULL, key_hash text NOT NULL, fingerprint text NOT NULL,
 status int, created_at timestamptz NOT NULL DEFAULT now(),
 PRIMARY KEY(scope,key_hash)
);
CREATE INDEX IF NOT EXISTS rh_request_expiry ON rh_requests(created_at);
ALTER TABLE outbox_events ADD COLUMN IF NOT EXISTS retry_base int NOT NULL DEFAULT 0;
ALTER TABLE outbox_events ADD COLUMN IF NOT EXISTS dead_notified boolean NOT NULL DEFAULT false;
CREATE INDEX IF NOT EXISTS outbox_dead ON outbox_events(updated_at) WHERE status='dead' AND NOT dead_notified;
