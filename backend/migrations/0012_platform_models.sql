CREATE TABLE platform_models (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 80),
    model text NOT NULL CHECK (length(btrim(model)) BETWEEN 1 AND 128),
    base_url text NOT NULL CHECK (length(base_url) BETWEEN 1 AND 1024),
    secret_ref text,
    unit_price_fen bigint NOT NULL CHECK (unit_price_fen BETWEEN 1 AND 100000000),
    allow_private boolean NOT NULL DEFAULT false,
    is_default boolean NOT NULL DEFAULT false CHECK (NOT is_default OR enabled),
    enabled boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX platform_one_default ON platform_models(is_default) WHERE is_default;

-- A review uses its run UUID. A synchronous trial receives a server-generated UUID.
-- Only held, unexpired amounts reduce available credit. Settlements use saas_post.
-- Keep released rows so redeliveries cannot reset the attempt budget or change routes.
CREATE TABLE model_reservations (
    id uuid PRIMARY KEY,
    space_id uuid NOT NULL REFERENCES saas_companies(space_id),
    repo_id uuid,
    run_id uuid UNIQUE,
    owner_token uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('model','fixed','byok')),
    model_id uuid NOT NULL,
    model_version bigint NOT NULL,
    route_digest text NOT NULL,
    amount_fen bigint NOT NULL CHECK (amount_fen BETWEEN 0 AND 100000000),
    attempts int NOT NULL CHECK (attempts BETWEEN 1 AND 2),
    state text NOT NULL CHECK (state IN ('held','settled','released')),
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK (run_id IS NULL OR (id=run_id AND repo_id IS NOT NULL)),
    CHECK ((kind='model') = (amount_fen>0)),
    FOREIGN KEY(space_id,repo_id,run_id) REFERENCES review_runs(space_id,repo_id,id)
);
CREATE INDEX model_held_credit ON model_reservations(space_id,expires_at) WHERE state='held';
CREATE INDEX model_expiry ON model_reservations(expires_at) WHERE state='held';
