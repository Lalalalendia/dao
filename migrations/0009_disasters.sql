CREATE TABLE dao.disaster_calendar(
    id integer PRIMARY KEY CHECK(id=1),
    next_cycle bigint NOT NULL CHECK(next_cycle>=0),
    next_warning bigint NOT NULL CHECK(next_warning>=0)
);
CREATE TABLE dao.disaster_events(
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    cycle bigint NOT NULL CHECK(cycle>=0),
    part integer NOT NULL CHECK(part BETWEEN 0 AND 2),
    region text REFERENCES dao.regions(code),
    kind text NOT NULL CHECK(kind IN ('drought','flood','frost','locusts','disease','beasts','vein_collapse','spiritual_storm','spiritual_rain')),
    warning_at bigint NOT NULL CHECK(warning_at>=0),
    starts_at bigint NOT NULL,
    ends_at bigint NOT NULL,
    crop_bps integer NOT NULL CHECK(crop_bps BETWEEN -8000 AND 2500),
    capacity_loss_bps integer NOT NULL CHECK(capacity_loss_bps BETWEEN 0 AND 8000),
    delay_seconds bigint NOT NULL CHECK(delay_seconds BETWEEN 0 AND 86400),
    extraction_blocked boolean NOT NULL,
    UNIQUE(cycle,part),
    CHECK(warning_at<starts_at AND starts_at<ends_at)
);
CREATE INDEX disaster_region_time ON dao.disaster_events(region,starts_at,ends_at);
CREATE INDEX disaster_warning ON dao.disaster_events(warning_at,ends_at);
CREATE TRIGGER disaster_event_immutable BEFORE UPDATE OR DELETE ON dao.disaster_events
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();

CREATE TABLE dao.estate_wards(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK(length(request_id) BETWEEN 16 AND 64),
    region text NOT NULL REFERENCES dao.regions(code),
    starts_at bigint NOT NULL CHECK(starts_at>=0),
    ends_at bigint NOT NULL CHECK(ends_at=starts_at+604800),
    PRIMARY KEY(character_id,request_id)
);
CREATE INDEX estate_ward_history ON dao.estate_wards(character_id,starts_at,ends_at);
CREATE TRIGGER estate_ward_immutable BEFORE UPDATE OR DELETE ON dao.estate_wards
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();

CREATE TABLE dao.disaster_harvests(
    planting_id bigint PRIMARY KEY REFERENCES dao.plantings(id),
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    base_yield integer NOT NULL CHECK(base_yield>0),
    actual_yield integer NOT NULL CHECK(actual_yield>0),
    exposure_bps bigint NOT NULL,
    harvested_at bigint NOT NULL CHECK(harvested_at>=0)
);
CREATE TRIGGER disaster_harvest_immutable BEFORE UPDATE OR DELETE ON dao.disaster_harvests
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
ALTER TABLE dao.inventory_movements DROP CONSTRAINT inventory_movement_sign;
ALTER TABLE dao.inventory_movements ADD CONSTRAINT inventory_movement_sign CHECK(
    (kind IN ('opening','starter_grant','harvest','seed_output','market_in','npc_production','profession_output') AND delta>0)
    OR (kind IN ('plant_seed','seed_input','spoilage','market_out','npc_consumption','npc_input','cultivation_input','profession_input','ward_input') AND delta<0)
);

-- The same function is used for candidate matching and final settlement.
-- Endpoint events count once, even if a single event covers both ends.
-- No effect on local trade. Fixed base daily dispatch limit still applies.
CREATE FUNCTION dao.disaster_lane(src text,dst text,at_second bigint)
RETURNS TABLE(freight_unit_minor bigint,travel_seconds bigint,daily_capacity integer)
LANGUAGE sql STABLE AS $$
 SELECT r.freight_unit_minor,
   CASE WHEN src=dst THEN r.travel_seconds
        ELSE r.travel_seconds+LEAST(86400,COALESCE(e.delay,0)) END,
   CASE WHEN src=dst THEN r.daily_capacity
        ELSE (r.daily_capacity::bigint*GREATEST(2000,10000-COALESCE(e.loss,0))/10000)::integer END
 FROM dao.market_routes r
 CROSS JOIN LATERAL (
   SELECT sum(d.capacity_loss_bps) AS loss,sum(d.delay_seconds)::bigint AS delay
   FROM dao.disaster_events d WHERE d.starts_at<=at_second AND d.ends_at>at_second
     AND (d.region IS NULL OR d.region=src OR d.region=dst)
 ) e
 WHERE r.from_region=src AND r.to_region=dst
$$;

CREATE FUNCTION dao.disaster_extraction_blocked(region_code text,at_second bigint)
RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT EXISTS(SELECT 1 FROM dao.disaster_events d
 WHERE d.extraction_blocked AND d.starts_at<=at_second AND d.ends_at>at_second
 AND (d.region IS NULL OR d.region=region_code))
$$;
