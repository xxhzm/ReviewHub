-- Separate settings and order namespaces for demo and production.
CREATE TABLE saas_alipay (
    sandbox boolean PRIMARY KEY,
    enabled boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    app_id text NOT NULL DEFAULT '',
    seller_id text NOT NULL DEFAULT '',
    private_cipher text,
    public_cipher text,
    CHECK ((private_cipher IS NULL) = (public_cipher IS NULL)),
    CHECK (NOT enabled OR (private_cipher IS NOT NULL AND app_id<>'' AND seller_id<>''))
);
INSERT INTO saas_alipay(sandbox) VALUES(false),(true);

CREATE TABLE saas_orders (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    space_id uuid NOT NULL REFERENCES saas_companies(space_id),
    created_by uuid NOT NULL REFERENCES users(id),
    request_id uuid NOT NULL,
    out_trade_no text NOT NULL UNIQUE,
    sandbox boolean NOT NULL REFERENCES saas_alipay(sandbox),
    config_version bigint NOT NULL,
    app_id text NOT NULL,
    seller_id text NOT NULL,
    -- Keep the encrypted signing key only while pending. The old verification
    -- key remains available to authenticate late or contradictory notifications.
    private_cipher text,
    public_cipher text NOT NULL,
    kind text NOT NULL CHECK(kind IN ('package','topup')),
    plan_snapshot jsonb,
    subject text NOT NULL,
    amount_fen bigint NOT NULL CHECK(amount_fen BETWEEN 1 AND 100000000),
    status text NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','paid','closed','review')),
    trade_no text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    paid_at timestamptz,
    UNIQUE(sandbox,space_id,request_id),
    UNIQUE(sandbox,trade_no),
    CHECK ((kind='package') = (plan_snapshot IS NOT NULL)),
    CHECK ((status='pending') = (private_cipher IS NOT NULL)),
    CHECK ((status IN ('paid','review') OR paid_at IS NULL)
           AND (status<>'paid' OR paid_at IS NOT NULL)
           AND (paid_at IS NULL OR trade_no IS NOT NULL))
);
CREATE INDEX saas_orders_tenant ON saas_orders(sandbox,space_id,created_at DESC,id DESC);
CREATE INDEX saas_orders_global ON saas_orders(sandbox,created_at DESC,id DESC);
