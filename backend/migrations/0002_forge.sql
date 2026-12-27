CREATE TABLE git_instances (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    space_id uuid NOT NULL REFERENCES spaces(id),
    owner_id uuid NOT NULL REFERENCES users(id),
    provider text NOT NULL CHECK (provider IN ('gitea','gitlab')),
    base_url text NOT NULL,
    actor_id text NOT NULL,
    token_cipher text NOT NULL,
    api_version text NOT NULL,
    capabilities jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(space_id,id), UNIQUE(space_id,provider,base_url)
);
CREATE TABLE repositories (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    space_id uuid NOT NULL REFERENCES spaces(id),
    instance_id uuid NOT NULL,
    external_id text NOT NULL,
    path text NOT NULL, default_branch text NOT NULL,
    owner_id uuid NOT NULL REFERENCES users(id),
    mode text NOT NULL CHECK (mode IN ('team','personal')),
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','active','paused','detached')),
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(space_id,id), UNIQUE(instance_id,external_id),
    FOREIGN KEY(space_id,instance_id) REFERENCES git_instances(space_id,id)
);
ALTER TABLE repo_members ADD FOREIGN KEY(space_id,repo_id) REFERENCES repositories(space_id,id);
ALTER TABLE outbox_events ADD FOREIGN KEY(space_id,repo_id) REFERENCES repositories(space_id,id);
CREATE TABLE webhooks (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    space_id uuid NOT NULL, repo_id uuid NOT NULL UNIQUE,
    secret_cipher text NOT NULL, remote_id bigint,
    verified_at timestamptz, checked_at timestamptz, last_error text,
    protection jsonb NOT NULL DEFAULT '{}', permissions jsonb NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY(space_id,repo_id) REFERENCES repositories(space_id,id)
);
CREATE TABLE deliveries (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    space_id uuid NOT NULL, repo_id uuid NOT NULL,
    external_id text NOT NULL, kind text NOT NULL,
    verified boolean NOT NULL, accepted boolean NOT NULL, reason text,
    duplicates bigint NOT NULL DEFAULT 0, event_cipher text,
    job_id uuid REFERENCES outbox_events(id), replays integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE(repo_id,external_id),
    FOREIGN KEY(space_id,repo_id) REFERENCES repositories(space_id,id),
    CHECK (NOT accepted OR (verified AND event_cipher IS NOT NULL))
);
CREATE INDEX deliveries_history ON deliveries(repo_id,created_at DESC);
-- Short, expiring ownership of a remote side effect. No transaction spans HTTP.
CREATE TABLE forge_leases (
    space_id uuid NOT NULL, repo_id uuid NOT NULL, action text NOT NULL,
    holder uuid NOT NULL, expires_at timestamptz NOT NULL,
    PRIMARY KEY(repo_id,action), FOREIGN KEY(space_id,repo_id) REFERENCES repositories(space_id,id)
);
