ALTER TABLE dao.plots ADD CONSTRAINT plot_id_character_unique UNIQUE (id, character_id);

CREATE TABLE dao.plantings (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    plot_id bigint NOT NULL REFERENCES dao.plots(id),
    crop_code text NOT NULL CHECK (crop_code IN ('rice','herb','wheat','bamboo')),
    planted_at bigint NOT NULL CHECK (planted_at >= 0),
    mature_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    yield_units integer NOT NULL CHECK (yield_units > 0),
    shelf_seconds bigint NOT NULL CHECK (shelf_seconds > 0),
    status text NOT NULL DEFAULT 'active' CHECK (status IN ('active','harvested','spoiled')),
    closed_at bigint,
    UNIQUE (id, plot_id),
    CHECK (mature_at > planted_at AND expires_at > mature_at),
    CHECK (shelf_seconds > expires_at - mature_at),
    CHECK (
        (status = 'active' AND closed_at IS NULL) OR
        (status = 'harvested' AND closed_at IS NOT NULL AND closed_at >= mature_at AND closed_at < expires_at) OR
        (status = 'spoiled' AND closed_at IS NOT NULL AND closed_at >= expires_at)
    )
);
CREATE UNIQUE INDEX one_active_planting ON dao.plantings(plot_id) WHERE status = 'active';

CREATE TABLE dao.farm_labor (
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    day_number bigint NOT NULL CHECK (day_number >= 0),
    used integer NOT NULL CHECK (used BETWEEN 1 AND 12),
    PRIMARY KEY (character_id, day_number)
);

-- Durable successful-command receipts and seed/harvest movement journal.
-- batch_id is historical: a consumed batch may later be deleted.
CREATE TABLE dao.farm_commands (
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK (length(request_id) BETWEEN 16 AND 64),
    plot_id bigint NOT NULL,
    action_key text NOT NULL,
    planting_id bigint NOT NULL,
    kind text NOT NULL CHECK (kind IN ('plant','harvest','clear')),
    crop_code text NOT NULL,
    item_code text NOT NULL,
    inventory_delta integer NOT NULL,
    batch_id bigint,
    occurred_at bigint NOT NULL CHECK (occurred_at >= 0),
    PRIMARY KEY (character_id, request_id),
    FOREIGN KEY (plot_id, character_id) REFERENCES dao.plots(id, character_id),
    FOREIGN KEY (planting_id, plot_id) REFERENCES dao.plantings(id, plot_id),
    CHECK (
        (kind='plant' AND inventory_delta=-1 AND batch_id IS NOT NULL) OR
        (kind='harvest' AND inventory_delta>0 AND batch_id IS NOT NULL) OR
        (kind='clear' AND inventory_delta=0 AND batch_id IS NULL)
    )
);
CREATE UNIQUE INDEX farm_one_command_per_kind ON dao.farm_commands(planting_id,kind);
CREATE UNIQUE INDEX unique_harvest_origin ON dao.inventory_batches(origin) WHERE origin LIKE 'harvest:%';
