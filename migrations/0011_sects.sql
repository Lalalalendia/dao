CREATE TABLE dao.sects(
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL CHECK(length(name) BETWEEN 3 AND 40),
    region text NOT NULL REFERENCES dao.regions(code),
    leader_id bigint REFERENCES dao.characters(id),
    treasury_minor bigint NOT NULL DEFAULT 0 CHECK(treasury_minor BETWEEN 0 AND 12000),
    created_at bigint NOT NULL CHECK(created_at>=0)
);
CREATE UNIQUE INDEX sect_name_unique ON dao.sects(lower(name));
CREATE TABLE dao.sect_members(
    character_id bigint PRIMARY KEY REFERENCES dao.characters(id),
    sect_id bigint NOT NULL REFERENCES dao.sects(id),
    joined_at bigint NOT NULL CHECK(joined_at>=0)
);
CREATE INDEX sect_members_by_sect ON dao.sect_members(sect_id,character_id);
CREATE TABLE dao.sect_cooldowns(
    character_id bigint PRIMARY KEY REFERENCES dao.characters(id),
    rejoin_at bigint NOT NULL CHECK(rejoin_at>=0)
);
CREATE TABLE dao.sect_daily(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    day_number bigint NOT NULL CHECK(day_number>=0),
    donated_minor bigint NOT NULL DEFAULT 0 CHECK(donated_minor BETWEEN 0 AND 500),
    ration_units integer NOT NULL DEFAULT 0 CHECK(ration_units BETWEEN 0 AND 3),
    PRIMARY KEY(character_id,day_number)
);
-- Closed/consumed lots remain at zero for journal reconciliation.
CREATE TABLE dao.sect_batches(
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    sect_id bigint NOT NULL REFERENCES dao.sects(id),
    source_batch_id bigint NOT NULL CHECK(source_batch_id>0),
    item_code text NOT NULL CHECK(item_code IN ('rice','herb','wheat','bamboo',
       'rice_seed','herb_seed','wheat_seed','bamboo_seed','ore','wood','pill','tool')),
    quantity integer NOT NULL CHECK(quantity BETWEEN 0 AND 200),
    created_at timestamptz NOT NULL,
    expires_at timestamptz,
    origin text NOT NULL CHECK(origin<>''),
    CHECK(expires_at IS NULL OR expires_at>created_at)
);
CREATE INDEX sect_live_stock ON dao.sect_batches(sect_id,expires_at,id) WHERE quantity>0;
CREATE TABLE dao.sect_commands(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK(length(request_id) BETWEEN 16 AND 64),
    action_key text NOT NULL,
    kind text NOT NULL CHECK(kind IN ('create','join','leave','transfer_leader','donate_money','donate_goods','claim_ration','discard_expired')),
    sect_id bigint NOT NULL REFERENCES dao.sects(id),
    money_minor bigint NOT NULL CHECK(money_minor BETWEEN 0 AND 1000),
    units integer NOT NULL CHECK(units BETWEEN 0 AND 200),
    shared_batch_id bigint REFERENCES dao.sect_batches(id),
    personal_batch_id bigint CHECK(personal_batch_id>0),
    occurred_at bigint NOT NULL CHECK(occurred_at>=0),
    PRIMARY KEY(character_id,request_id)
);
CREATE TRIGGER sect_commands_immutable BEFORE UPDATE OR DELETE ON dao.sect_commands
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
CREATE TABLE dao.sect_cash_events(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL,
    sect_id bigint NOT NULL REFERENCES dao.sects(id),
    wallet_delta bigint NOT NULL CHECK(wallet_delta<0),
    treasury_delta bigint NOT NULL CHECK(treasury_delta>0),
    occurred_at bigint NOT NULL CHECK(occurred_at>=0),
    PRIMARY KEY(character_id,request_id),
    CHECK(wallet_delta+treasury_delta=0),
    FOREIGN KEY(character_id,request_id) REFERENCES dao.sect_commands(character_id,request_id)
      DEFERRABLE INITIALLY DEFERRED
);
CREATE TRIGGER sect_cash_immutable BEFORE UPDATE OR DELETE ON dao.sect_cash_events
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
CREATE TABLE dao.sect_movements(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL,
    sect_id bigint NOT NULL REFERENCES dao.sects(id),
    batch_id bigint NOT NULL REFERENCES dao.sect_batches(id),
    item_code text NOT NULL,
    delta integer NOT NULL CHECK(delta<>0),
    kind text NOT NULL CHECK(kind IN ('donation','ration','spoilage')),
    personal_batch_id bigint CHECK(personal_batch_id>0),
    occurred_at bigint NOT NULL CHECK(occurred_at>=0),
    PRIMARY KEY(character_id,request_id,batch_id),
    CHECK((kind='donation' AND delta>0 AND personal_batch_id IS NOT NULL) OR
      (kind='ration' AND delta<0 AND personal_batch_id IS NOT NULL) OR
      (kind='spoilage' AND delta<0 AND personal_batch_id IS NULL)),
    FOREIGN KEY(character_id,request_id) REFERENCES dao.sect_commands(character_id,request_id)
      DEFERRABLE INITIALLY DEFERRED
);
CREATE TRIGGER sect_movements_immutable BEFORE UPDATE OR DELETE ON dao.sect_movements
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
ALTER TABLE dao.inventory_movements DROP CONSTRAINT inventory_movement_sign;
ALTER TABLE dao.inventory_movements ADD CONSTRAINT inventory_movement_sign CHECK(
    (kind IN ('opening','starter_grant','harvest','seed_output','market_in','npc_production','profession_output','sect_in') AND delta>0)
    OR (kind IN ('plant_seed','seed_input','spoilage','market_out','npc_consumption','npc_input','cultivation_input','profession_input','ward_input','sect_out') AND delta<0)
);
