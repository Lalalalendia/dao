ALTER TABLE dao.characters ADD COLUMN is_npc boolean NOT NULL DEFAULT false;
ALTER TABLE dao.characters ADD CONSTRAINT character_npc_namespace
    CHECK(is_npc = (subject LIKE 'npc:%'));
CREATE TABLE dao.npc_agents (
    slot integer PRIMARY KEY CHECK(slot BETWEEN 0 AND 13),
    character_id bigint NOT NULL UNIQUE REFERENCES dao.characters(id),
    role text NOT NULL CHECK(role IN ('farmer','miner','woodcutter','alchemist','artificer')),
    primary_crop text NOT NULL CHECK(primary_crop IN ('rice','wheat','herb','bamboo')),
    resource_remaining integer NOT NULL CHECK(resource_remaining BETWEEN 0 AND 720),
    next_due bigint NOT NULL CHECK(next_due>=0),
    turns bigint NOT NULL DEFAULT 0 CHECK(turns>=0),
    last_turn_at bigint,
    missed_rations bigint NOT NULL DEFAULT 0 CHECK(missed_rations>=0 AND missed_rations<=turns),
    CHECK(role IN ('miner','woodcutter') OR resource_remaining=0),
    CHECK((turns=0 AND last_turn_at IS NULL) OR (turns>0 AND last_turn_at IS NOT NULL AND next_due>last_turn_at))
);
CREATE INDEX npc_due ON dao.npc_agents(next_due,slot);
CREATE TABLE dao.npc_turns (
    slot integer NOT NULL REFERENCES dao.npc_agents(slot),
    turn_number bigint NOT NULL CHECK(turn_number>0),
    occurred_at bigint NOT NULL CHECK(occurred_at>=0),
    ate boolean NOT NULL,
    harvested integer NOT NULL CHECK(harvested BETWEEN 0 AND 4),
    planted integer NOT NULL CHECK(planted BETWEEN 0 AND 2),
    seed_runs integer NOT NULL CHECK(seed_runs BETWEEN 0 AND 4),
    produced integer NOT NULL CHECK(produced BETWEEN 0 AND 2),
    buy_orders integer NOT NULL CHECK(buy_orders BETWEEN 0 AND 3),
    sell_orders integer NOT NULL CHECK(sell_orders BETWEEN 0 AND 3),
    PRIMARY KEY(slot,turn_number)
);
CREATE TRIGGER npc_turn_append_only BEFORE UPDATE OR DELETE ON dao.npc_turns
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
ALTER TABLE dao.inventory_movements DROP CONSTRAINT inventory_movement_sign;
ALTER TABLE dao.inventory_movements ADD CONSTRAINT inventory_movement_sign CHECK(
    (kind IN ('opening','starter_grant','harvest','seed_output','market_in','npc_production') AND delta>0) OR
    (kind IN ('plant_seed','seed_input','spoilage','market_out','npc_consumption','npc_input') AND delta<0)
);
