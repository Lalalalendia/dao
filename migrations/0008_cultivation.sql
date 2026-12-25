CREATE TABLE dao.cultivation (
    character_id bigint PRIMARY KEY REFERENCES dao.characters(id),
    profession text CHECK(profession IN ('farmer','miner','woodcutter','alchemist','artificer')),
    stage integer NOT NULL DEFAULT 0 CHECK(stage BETWEEN 0 AND 5),
    xp integer NOT NULL DEFAULT 0 CHECK(xp BETWEEN 0 AND 200),
    CHECK(xp>=CASE stage WHEN 0 THEN 0 WHEN 1 THEN 8 WHEN 2 THEN 25 WHEN 3 THEN 60 WHEN 4 THEN 120 ELSE 200 END),
    CHECK(xp<=CASE stage WHEN 0 THEN 8 WHEN 1 THEN 25 WHEN 2 THEN 60 WHEN 3 THEN 120 ELSE 200 END)
);
CREATE TABLE dao.cultivation_training (
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    day_number bigint NOT NULL CHECK(day_number>=0),
    used integer NOT NULL CHECK(used BETWEEN 1 AND 2),
    PRIMARY KEY(character_id,day_number)
);
-- Regional extraction pools for players, independent of NPC-01's existing
-- private deposits. No grant/refill API and no regeneration in this package.
CREATE TABLE dao.profession_deposits (
    region text NOT NULL REFERENCES dao.regions(code),
    item_code text NOT NULL CHECK(item_code IN ('ore','wood')),
    remaining integer NOT NULL CHECK(remaining BETWEEN 0 AND 7200),
    PRIMARY KEY(region,item_code)
);
INSERT INTO dao.profession_deposits
SELECT r.code,i.code,7200 FROM dao.regions r CROSS JOIN (VALUES('ore'),('wood')) i(code);
CREATE TABLE dao.cultivation_commands (
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK(length(request_id) BETWEEN 16 AND 64),
    action_key text NOT NULL,
    kind text NOT NULL CHECK(kind IN ('choose','train','breakthrough','produce')),
    profession text CHECK(profession IN ('farmer','miner','woodcutter','alchemist','artificer')),
    stage integer NOT NULL CHECK(stage BETWEEN 0 AND 5),
    xp integer NOT NULL CHECK(xp BETWEEN 0 AND 200),
    labor integer NOT NULL CHECK(labor BETWEEN 0 AND 12),
    output_item text CHECK(output_item IN ('ore','wood','pill','tool')),
    output_units integer NOT NULL CHECK(output_units BETWEEN 0 AND 6),
    region text NOT NULL REFERENCES dao.regions(code),
    occurred_at bigint NOT NULL CHECK(occurred_at>=0),
    PRIMARY KEY(character_id,request_id),
    CHECK((kind='produce' AND output_item IS NOT NULL AND output_units>0 AND labor>0)
      OR (kind<>'produce' AND output_item IS NULL AND output_units=0))
);
CREATE TRIGGER cultivation_command_append_only BEFORE UPDATE OR DELETE ON dao.cultivation_commands
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
ALTER TABLE dao.inventory_movements DROP CONSTRAINT inventory_movement_sign;
ALTER TABLE dao.inventory_movements ADD CONSTRAINT inventory_movement_sign CHECK(
    (kind IN ('opening','starter_grant','harvest','seed_output','market_in','npc_production','profession_output') AND delta>0)
    OR (kind IN ('plant_seed','seed_input','spoilage','market_out','npc_consumption','npc_input','cultivation_input','profession_input') AND delta<0)
);
