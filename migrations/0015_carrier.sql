-- Finite wage reserve carved out of already collected freight.
ALTER TABLE dao.world ADD COLUMN carrier_escrow_minor bigint NOT NULL DEFAULT 0
 CHECK(carrier_escrow_minor>=0);

-- Claim and settlement are two immutable receipts. One job globally per
-- shipment, one replay key per human. Do not assign cargo ownership.
CREATE TABLE dao.carrier_jobs(
    trade_id bigint PRIMARY KEY REFERENCES dao.shipments(trade_id),
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK(length(request_id) BETWEEN 16 AND 64),
    claimed_at bigint NOT NULL CHECK(claimed_at>=0),
    original_arrival_at bigint NOT NULL,
    arrival_at bigint NOT NULL,
    wage_minor bigint NOT NULL CHECK(wage_minor>0),
    labor integer NOT NULL CHECK(labor BETWEEN 1 AND 3),
    UNIQUE(character_id,request_id),
    CHECK(original_arrival_at-claimed_at>=14400),
    CHECK(arrival_at=original_arrival_at-LEAST((original_arrival_at-claimed_at)/4,21600)),
    CHECK(wage_minor<=labor*50)
);
CREATE INDEX carrier_jobs_character ON dao.carrier_jobs(character_id,trade_id DESC);
CREATE TRIGGER carrier_job_immutable BEFORE UPDATE OR DELETE ON dao.carrier_jobs
 FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();

CREATE TABLE dao.carrier_settlements(
    trade_id bigint PRIMARY KEY REFERENCES dao.carrier_jobs(trade_id),
    paid boolean NOT NULL,
    settled_at bigint NOT NULL CHECK(settled_at>=0)
);
CREATE TRIGGER carrier_settlement_immutable BEFORE UPDATE OR DELETE ON dao.carrier_settlements
 FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
-- Original trade ETA remains a historical quote. Only the pending
-- shipment and its inaccessible lot can acquire a shorter actual ETA.
