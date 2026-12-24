CREATE SCHEMA dao;

CREATE TABLE dao.regions (
    code text PRIMARY KEY
);
INSERT INTO dao.regions(code) VALUES
 ('plains'), ('spirit_forest'), ('mountains'), ('marsh'),
 ('wastes'), ('north'), ('spirit_valleys');

-- A separately funded, finite reserve. No connection to TOR money.
CREATE TABLE dao.world (
    id smallint PRIMARY KEY CHECK (id = 1),
    starter_reserve_minor bigint NOT NULL CHECK (starter_reserve_minor >= 0),
    created_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO dao.world(id, starter_reserve_minor) VALUES (1, 10000000);

CREATE TABLE dao.characters (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    subject text NOT NULL UNIQUE CHECK (length(subject) BETWEEN 1 AND 130),
    region text NOT NULL REFERENCES dao.regions(code),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE dao.wallets (
    character_id bigint PRIMARY KEY REFERENCES dao.characters(id),
    balance_minor bigint NOT NULL CHECK (balance_minor >= 0)
);

CREATE TABLE dao.plots (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    slot integer NOT NULL CHECK (slot > 0),
    UNIQUE (character_id, slot)
);

CREATE TABLE dao.inventory_batches (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    item_code text NOT NULL,
    quantity integer NOT NULL CHECK (quantity > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz,
    origin text NOT NULL CHECK (origin <> ''),
    CHECK (expires_at IS NULL OR expires_at > created_at)
);
CREATE INDEX inventory_fifo ON dao.inventory_batches
    (character_id, item_code, expires_at, id);

-- Only starter grants exist in foundation; later operations add their own
-- balanced transfer entries and immutable command IDs.
CREATE TABLE dao.ledger (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    kind text NOT NULL CHECK (kind = 'starter_grant'),
    amount_minor bigint NOT NULL CHECK (amount_minor > 0),
    source text NOT NULL CHECK (source = 'starter_reserve'),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (character_id, kind)
);

CREATE TABLE dao.events (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    kind text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (character_id, kind)
);
