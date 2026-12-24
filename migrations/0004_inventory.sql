-- Begin the general inventory journal from actual pre-existing lots.
-- Do not replay old farm commands: their effects are already in the opening balance.
CREATE TABLE dao.inventory_movements (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    batch_id bigint NOT NULL CHECK (batch_id > 0),
    item_code text NOT NULL CHECK (item_code <> ''),
    delta integer NOT NULL CHECK (delta <> 0),
    kind text NOT NULL,
    operation_id text NOT NULL CHECK (operation_id <> ''),
    occurred_at bigint NOT NULL CHECK (occurred_at >= 0),
    UNIQUE (character_id, kind, operation_id, batch_id),
    CHECK (
        (kind IN ('opening','starter_grant','harvest','seed_output') AND delta > 0) OR
        (kind IN ('plant_seed','seed_input','spoilage') AND delta < 0)
    )
);
CREATE INDEX inventory_movements_character_page ON dao.inventory_movements(character_id,id);
CREATE INDEX inventory_movements_batch ON dao.inventory_movements(batch_id);

INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
SELECT character_id,id,item_code,quantity,'opening','migration:0004',
       floor(extract(epoch FROM statement_timestamp()))::bigint
FROM dao.inventory_batches ORDER BY id;

CREATE FUNCTION dao.reject_inventory_movement_change() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'inventory movement journal is append-only';
END;
$$;
CREATE TRIGGER inventory_movement_append_only
BEFORE UPDATE OR DELETE ON dao.inventory_movements
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();

CREATE INDEX inventory_expiry ON dao.inventory_batches(character_id,expires_at,id)
    WHERE expires_at IS NOT NULL;
CREATE INDEX inventory_character_page ON dao.inventory_batches(character_id,id);

CREATE TABLE dao.inventory_commands (
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK (length(request_id) BETWEEN 16 AND 64),
    kind text NOT NULL,
    crop_code text,
    runs integer NOT NULL,
    input_units integer NOT NULL,
    output_units integer NOT NULL,
    discarded_batches integer NOT NULL,
    discarded_units bigint NOT NULL,
    output_batch_id bigint,
    occurred_at bigint NOT NULL CHECK (occurred_at >= 0),
    PRIMARY KEY (character_id,request_id),
    CHECK (
      (kind='make_seeds' AND crop_code IS NOT NULL AND crop_code IN ('rice','herb','wheat','bamboo')
       AND runs BETWEEN 1 AND 10 AND input_units=5*runs AND output_units=4*runs
       AND output_batch_id IS NOT NULL AND output_batch_id>0
       AND discarded_batches=0 AND discarded_units=0)
      OR
      (kind='discard_expired' AND crop_code IS NULL AND runs=0 AND input_units=0 AND output_units=0
       AND output_batch_id IS NULL AND discarded_batches BETWEEN 0 AND 100
       AND discarded_units >= discarded_batches
       AND (discarded_batches>0 OR discarded_units=0))
    )
);
CREATE UNIQUE INDEX unique_seed_origin ON dao.inventory_batches(origin) WHERE origin LIKE 'seed:%';
