-- Old orders keep their original local scope; newly placed orders are global.
ALTER TABLE dao.market_orders ADD COLUMN worldwide boolean NOT NULL DEFAULT false;
CREATE INDEX market_world_book ON dao.market_orders(item_code,side,limit_minor,id)
    WHERE status='open';
CREATE INDEX market_expiry_queue ON dao.market_orders(expires_at,id) WHERE status='open';

-- Directed abstract regional lanes, not yet individual road edges.
CREATE TABLE dao.market_routes (
    from_region text REFERENCES dao.regions(code),
    to_region text REFERENCES dao.regions(code),
    freight_unit_minor bigint NOT NULL CHECK(freight_unit_minor>=0),
    travel_seconds bigint NOT NULL CHECK(travel_seconds>=0),
    daily_capacity integer NOT NULL CHECK(daily_capacity>0),
    PRIMARY KEY(from_region,to_region),
    CHECK ((from_region=to_region AND freight_unit_minor=0 AND travel_seconds=0) OR
           (from_region<>to_region AND freight_unit_minor>0 AND travel_seconds>0))
);
WITH centers(code,x,y) AS (VALUES ('north',0,0),('mountains',1,0),('plains',0,1),
 ('spirit_forest',0,2),('marsh',1,2),('wastes',0,3),('spirit_valleys',1,3))
INSERT INTO dao.market_routes
SELECT a.code,b.code,10*(abs(a.x-b.x)+abs(a.y-b.y)),21600*(abs(a.x-b.x)+abs(a.y-b.y)),
       CASE WHEN a.code=b.code THEN 1000000000 ELSE 200 END
FROM centers a CROSS JOIN centers b;

CREATE TABLE dao.route_usage (
    from_region text NOT NULL,
    to_region text NOT NULL,
    day_number bigint NOT NULL CHECK(day_number>=0),
    used integer NOT NULL CHECK(used BETWEEN 1 AND 200),
    PRIMARY KEY(from_region,to_region,day_number),
    FOREIGN KEY(from_region,to_region) REFERENCES dao.market_routes(from_region,to_region),
    CHECK(from_region<>to_region)
);

-- A shipment belongs to the buyer from settlement but is unavailable
-- until the durable delivery worker releases the lot.
ALTER TABLE dao.inventory_batches ADD COLUMN available_at bigint;
ALTER TABLE dao.inventory_batches ADD CONSTRAINT inventory_transit_check
    CHECK(available_at IS NULL OR (available_at>=0 AND reserved_units=0 AND source_batch_id IS NOT NULL));
ALTER TABLE dao.market_trades ADD COLUMN seller_region text REFERENCES dao.regions(code);
ALTER TABLE dao.market_trades ADD COLUMN freight_minor bigint NOT NULL DEFAULT 0 CHECK(freight_minor>=0);
ALTER TABLE dao.market_trades ADD COLUMN arrival_at bigint;
UPDATE dao.market_trades SET seller_region=region,arrival_at=occurred_at;
ALTER TABLE dao.market_trades ALTER COLUMN seller_region SET NOT NULL;
ALTER TABLE dao.market_trades ALTER COLUMN arrival_at SET NOT NULL;
ALTER TABLE dao.market_trades ADD CONSTRAINT trade_delivery_basis CHECK(
    (region=seller_region AND freight_minor=0 AND arrival_at=occurred_at) OR
    (region<>seller_region AND freight_minor>0 AND arrival_at>occurred_at)
);
CREATE TABLE dao.shipments (
    trade_id bigint PRIMARY KEY REFERENCES dao.market_trades(id),
    buyer_id bigint NOT NULL REFERENCES dao.characters(id),
    batch_id bigint NOT NULL UNIQUE CHECK(batch_id>0),
    from_region text NOT NULL,
    to_region text NOT NULL,
    quantity integer NOT NULL CHECK(quantity BETWEEN 1 AND 1000),
    departed_at bigint NOT NULL CHECK(departed_at>=0),
    arrival_at bigint NOT NULL CHECK(arrival_at>departed_at),
    status text NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','delivered','spoiled')),
    settled_at bigint,
    FOREIGN KEY(from_region,to_region) REFERENCES dao.market_routes(from_region,to_region),
    CHECK(from_region<>to_region),
    CHECK((status='pending' AND settled_at IS NULL) OR
          (status<>'pending' AND settled_at IS NOT NULL AND settled_at>=arrival_at))
);
CREATE INDEX shipment_due ON dao.shipments(arrival_at,trade_id) WHERE status='pending';
CREATE INDEX shipment_buyer ON dao.shipments(buyer_id,trade_id DESC);
