ALTER TABLE dao.world ADD COLUMN land_treasury_minor bigint NOT NULL DEFAULT 0 CHECK(land_treasury_minor>=0);
ALTER TABLE dao.world_tiles ADD CONSTRAINT world_tile_region_kind_unique UNIQUE(x,y,region,land_kind);
CREATE TABLE dao.land_leases(
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    character_id bigint NOT NULL,
    region text NOT NULL,
    kind text NOT NULL CHECK(kind IN ('expansion','emergency')),
    x integer NOT NULL,y integer NOT NULL,
    event_id bigint REFERENCES dao.disaster_events(id),
    starts_at bigint NOT NULL CHECK(starts_at>=0),
    ends_at bigint NOT NULL CHECK(ends_at>starts_at),
    released_at bigint,
    release_reason text CHECK(release_reason IN ('expired','returned')),
    UNIQUE(id,character_id),
    FOREIGN KEY(character_id,region) REFERENCES dao.characters(id,region),
    FOREIGN KEY(x,y,region,kind) REFERENCES dao.world_tiles(x,y,region,land_kind),
    CHECK((kind='expansion' AND event_id IS NULL) OR
      (kind='emergency' AND event_id IS NOT NULL AND ends_at=starts_at+604800)),
    CHECK((released_at IS NULL AND release_reason IS NULL) OR
      (released_at IS NOT NULL AND release_reason IS NOT NULL AND released_at>=starts_at AND
        ((release_reason='expired' AND released_at=ends_at) OR (release_reason='returned' AND released_at<ends_at))))
);
CREATE UNIQUE INDEX one_held_tile ON dao.land_leases(x,y) WHERE released_at IS NULL;
CREATE UNIQUE INDEX one_held_lease_kind ON dao.land_leases(character_id,kind) WHERE released_at IS NULL;
CREATE UNIQUE INDEX one_emergency_per_event ON dao.land_leases(character_id,event_id) WHERE event_id IS NOT NULL;
CREATE INDEX land_due ON dao.land_leases(ends_at,id) WHERE released_at IS NULL;
ALTER TABLE dao.plots ADD COLUMN lease_id bigint;
ALTER TABLE dao.plots ADD FOREIGN KEY(lease_id,character_id) REFERENCES dao.land_leases(id,character_id);
CREATE INDEX plots_by_lease ON dao.plots(lease_id) WHERE lease_id IS NOT NULL;
-- Historical plots never change owner or get deleted. The view omits
-- expired leases even if the bounded cleanup worker has not run yet.
CREATE VIEW dao.active_plots AS
SELECT p.id,p.character_id,p.slot,p.lease_id,l.ends_at AS lease_ends_at
FROM dao.plots p LEFT JOIN dao.land_leases l ON l.id=p.lease_id
WHERE p.lease_id IS NULL OR (l.released_at IS NULL AND l.ends_at>floor(extract(epoch FROM statement_timestamp()))::bigint);

-- A lease can end before a crop's normal spoilage time. Preserve its
-- existing status and time checks while adding an explicit forfeiture.
ALTER TABLE dao.plantings DROP CONSTRAINT plantings_status_check;
DO $$
DECLARE name text; n integer;
BEGIN
 SELECT count(*),min(conname::text) INTO n,name FROM pg_constraint
 WHERE conrelid='dao.plantings'::regclass AND contype='c'
 AND pg_get_constraintdef(oid) LIKE '%closed_at%' AND pg_get_constraintdef(oid) LIKE '%status%';
 IF n<>1 THEN RAISE EXCEPTION 'unexpected planting close constraint count: %',n; END IF;
 EXECUTE format('ALTER TABLE dao.plantings DROP CONSTRAINT %I',name);
END $$;
ALTER TABLE dao.plantings ADD CONSTRAINT planting_status_valid CHECK(status IN ('active','harvested','spoiled','forfeited'));
ALTER TABLE dao.plantings ADD CONSTRAINT planting_close_valid CHECK(
    (status='active' AND closed_at IS NULL) OR
    (status='harvested' AND closed_at>=mature_at AND closed_at<expires_at AND closed_at IS NOT NULL) OR
    (status='spoiled' AND closed_at>=expires_at AND closed_at IS NOT NULL) OR
    (status='forfeited' AND closed_at>=planted_at AND closed_at IS NOT NULL)
);
CREATE TABLE dao.land_forfeitures(
    planting_id bigint PRIMARY KEY REFERENCES dao.plantings(id),
    lease_id bigint NOT NULL REFERENCES dao.land_leases(id),
    forfeited_at bigint NOT NULL CHECK(forfeited_at>=0),
    nominal_yield integer NOT NULL CHECK(nominal_yield>0)
);
CREATE TRIGGER land_forfeit_immutable BEFORE UPDATE OR DELETE ON dao.land_forfeitures
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
CREATE TABLE dao.land_commands(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK(length(request_id) BETWEEN 16 AND 64),
    action_key text NOT NULL,
    kind text NOT NULL CHECK(kind IN ('rent','emergency','renew','return')),
    lease_id bigint NOT NULL,
    fee_minor bigint NOT NULL CHECK(fee_minor IN (0,140)),
    labor integer NOT NULL CHECK(labor BETWEEN 0 AND 2),
    ends_at bigint NOT NULL,
    occurred_at bigint NOT NULL CHECK(occurred_at>=0),
    PRIMARY KEY(character_id,request_id),
    FOREIGN KEY(lease_id,character_id) REFERENCES dao.land_leases(id,character_id),
    CHECK((kind='rent' AND fee_minor=140 AND labor=2) OR
          (kind='renew' AND fee_minor=140 AND labor=0) OR
          (kind='emergency' AND fee_minor=0 AND labor=1) OR
          (kind='return' AND fee_minor=0 AND labor=0))
);
CREATE TRIGGER land_command_immutable BEFORE UPDATE OR DELETE ON dao.land_commands
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
ALTER TABLE dao.inventory_movements DROP CONSTRAINT inventory_movement_sign;
ALTER TABLE dao.inventory_movements ADD CONSTRAINT inventory_movement_sign CHECK(
    (kind IN ('opening','starter_grant','harvest','seed_output','market_in','npc_production','profession_output','sect_in') AND delta>0)
    OR (kind IN ('plant_seed','seed_input','spoilage','market_out','npc_consumption','npc_input','cultivation_input','profession_input','ward_input','sect_out','land_input') AND delta<0)
);
