-- Regional limit order book; reserved stock is still owned by the seller,
-- but is unavailable to farming, recipes, further orders and disposal.
ALTER TABLE dao.inventory_batches ADD COLUMN reserved_units integer NOT NULL DEFAULT 0;
ALTER TABLE dao.inventory_batches ADD CONSTRAINT inventory_reserved_bounds
    CHECK (reserved_units >= 0 AND reserved_units <= quantity);
ALTER TABLE dao.inventory_batches ADD COLUMN source_batch_id bigint CHECK (source_batch_id > 0);
-- Preserve origin and exact timestamps on a transferred lot. Only the original
-- production lot is unique by origin; its descendants have source_batch_id.
DROP INDEX dao.unique_harvest_origin;
DROP INDEX dao.unique_seed_origin;
CREATE UNIQUE INDEX unique_harvest_origin ON dao.inventory_batches(origin)
    WHERE origin LIKE 'harvest:%' AND source_batch_id IS NULL;
CREATE UNIQUE INDEX unique_seed_origin ON dao.inventory_batches(origin)
    WHERE origin LIKE 'seed:%' AND source_batch_id IS NULL;

ALTER TABLE dao.inventory_movements DROP CONSTRAINT inventory_movements_check;
ALTER TABLE dao.inventory_movements ADD CONSTRAINT inventory_movement_sign CHECK (
    (kind IN ('opening','starter_grant','harvest','seed_output','market_in') AND delta > 0) OR
    (kind IN ('plant_seed','seed_input','spoilage','market_out') AND delta < 0)
);

ALTER TABLE dao.world ADD COLUMN market_treasury_minor bigint NOT NULL DEFAULT 0
    CHECK (market_treasury_minor >= 0);

CREATE TABLE dao.market_orders (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    owner_id bigint NOT NULL REFERENCES dao.characters(id),
    region text NOT NULL REFERENCES dao.regions(code),
    side text NOT NULL CHECK (side IN ('buy','sell')),
    item_code text NOT NULL CHECK (item_code IN ('rice','herb','wheat','bamboo',
        'rice_seed','herb_seed','wheat_seed','bamboo_seed','ore','wood','pill','tool')),
    batch_id bigint CHECK (batch_id > 0),
    limit_minor bigint NOT NULL CHECK (limit_minor BETWEEN 1 AND 100000),
    initial_quantity integer NOT NULL CHECK (initial_quantity BETWEEN 1 AND 1000),
    remaining integer NOT NULL CHECK (remaining BETWEEN 0 AND initial_quantity),
    reserved_minor bigint NOT NULL CHECK (reserved_minor >= 0),
    created_at bigint NOT NULL CHECK (created_at >= 0),
    expires_at bigint NOT NULL CHECK (expires_at > created_at),
    status text NOT NULL CHECK (status IN ('open','filled','cancelled')),
    CHECK ((side='buy' AND batch_id IS NULL) OR (side='sell' AND batch_id IS NOT NULL)),
    CHECK ((status='filled' AND remaining=0) OR (status IN ('open','cancelled') AND remaining>0)),
    CHECK (reserved_minor=CASE WHEN status='open' AND side='buy'
        THEN limit_minor*remaining ELSE 0 END)
);
CREATE INDEX market_book ON dao.market_orders(region,item_code,side,limit_minor,id)
    WHERE status='open';
CREATE INDEX market_owner_open ON dao.market_orders(owner_id,id) WHERE status='open';

CREATE TABLE dao.market_trades (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    buy_order_id bigint NOT NULL REFERENCES dao.market_orders(id),
    sell_order_id bigint NOT NULL REFERENCES dao.market_orders(id),
    buyer_id bigint NOT NULL REFERENCES dao.characters(id),
    seller_id bigint NOT NULL REFERENCES dao.characters(id),
    region text NOT NULL REFERENCES dao.regions(code),
    item_code text NOT NULL,
    quantity integer NOT NULL CHECK (quantity BETWEEN 1 AND 1000),
    price_minor bigint NOT NULL CHECK (price_minor BETWEEN 1 AND 100000),
    commission_minor bigint NOT NULL CHECK (commission_minor=(price_minor*quantity+19)/20),
    source_batch_id bigint NOT NULL CHECK (source_batch_id>0),
    received_batch_id bigint UNIQUE CHECK (received_batch_id>0),
    occurred_at bigint NOT NULL CHECK (occurred_at>=0),
    CHECK (buyer_id<>seller_id AND buy_order_id<>sell_order_id)
);
CREATE INDEX market_trade_buyer ON dao.market_trades(buyer_id,id);
CREATE INDEX market_trade_seller ON dao.market_trades(seller_id,id);

CREATE TABLE dao.market_commands (
    owner_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK (length(request_id) BETWEEN 16 AND 64),
    action_key text NOT NULL,
    order_id bigint NOT NULL REFERENCES dao.market_orders(id),
    action text NOT NULL CHECK (action IN ('buy','sell','cancel','match')),
    trades integer NOT NULL CHECK (trades BETWEEN 0 AND 16),
    filled_units integer NOT NULL CHECK (filled_units BETWEEN 0 AND 1000),
    occurred_at bigint NOT NULL CHECK (occurred_at>=0),
    PRIMARY KEY(owner_id,request_id)
);

-- A balanced cash event records all legs, including escrow and treasury.
-- Starter grants remain in the existing starter ledger.
CREATE TABLE dao.market_cash_events (
    operation_key text PRIMARY KEY,
    kind text NOT NULL CHECK(kind IN ('reserve','cancel','fill')),
    buyer_id bigint NOT NULL REFERENCES dao.characters(id),
    seller_id bigint REFERENCES dao.characters(id),
    order_id bigint NOT NULL REFERENCES dao.market_orders(id),
    trade_id bigint UNIQUE REFERENCES dao.market_trades(id),
    buyer_wallet_delta bigint NOT NULL,
    seller_wallet_delta bigint NOT NULL,
    escrow_delta bigint NOT NULL,
    treasury_delta bigint NOT NULL,
    occurred_at bigint NOT NULL CHECK (occurred_at>=0),
    CHECK (buyer_wallet_delta+seller_wallet_delta+escrow_delta+treasury_delta=0),
    CHECK (
      (kind='reserve' AND seller_id IS NULL AND trade_id IS NULL AND buyer_wallet_delta<0
       AND escrow_delta>0 AND seller_wallet_delta=0 AND treasury_delta=0)
      OR
      (kind='cancel' AND seller_id IS NULL AND trade_id IS NULL AND buyer_wallet_delta>0
       AND escrow_delta<0 AND seller_wallet_delta=0 AND treasury_delta=0)
      OR
      (kind='fill' AND seller_id IS NOT NULL AND seller_id<>buyer_id AND trade_id IS NOT NULL
       AND buyer_wallet_delta>=0 AND seller_wallet_delta>=0 AND escrow_delta<0 AND treasury_delta>0)
    )
);
CREATE TRIGGER market_cash_append_only BEFORE UPDATE OR DELETE ON dao.market_cash_events
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
