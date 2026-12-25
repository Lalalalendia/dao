-- Extend the existing balanced communal journal, preserving every old row.
ALTER TABLE dao.sect_commands DROP CONSTRAINT sect_commands_kind_check;
ALTER TABLE dao.sect_commands ADD CONSTRAINT sect_commands_kind_check
 CHECK(kind IN ('create','join','leave','transfer_leader','donate_money','donate_goods','claim_ration',
                'discard_expired','build_ward','repair_route'));
ALTER TABLE dao.sect_cash_events DROP CONSTRAINT sect_cash_events_wallet_delta_check;
ALTER TABLE dao.sect_cash_events DROP CONSTRAINT sect_cash_events_treasury_delta_check;
ALTER TABLE dao.sect_cash_events ADD CONSTRAINT sect_cash_nonzero CHECK(wallet_delta<>0 AND treasury_delta<>0);
ALTER TABLE dao.sect_movements DROP CONSTRAINT sect_movements_kind_check;
ALTER TABLE dao.sect_movements DROP CONSTRAINT sect_movements_check;
ALTER TABLE dao.sect_movements ADD CONSTRAINT sect_movements_kind_check
 CHECK(kind IN ('donation','ration','spoilage','project_input'));
ALTER TABLE dao.sect_movements ADD CONSTRAINT sect_movement_direction CHECK(
    (kind='donation' AND delta>0 AND personal_batch_id IS NOT NULL) OR
    (kind='ration' AND delta<0 AND personal_batch_id IS NOT NULL) OR
    (kind IN ('spoilage','project_input') AND delta<0 AND personal_batch_id IS NULL)
);

CREATE TABLE dao.sect_projects(
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    sect_id bigint NOT NULL REFERENCES dao.sects(id),
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL,
    kind text NOT NULL CHECK(kind IN ('build_ward','repair_route')),
    region text NOT NULL REFERENCES dao.regions(code),
    event_id bigint REFERENCES dao.disaster_events(id),
    started_at bigint NOT NULL CHECK(started_at>=0),
    ends_at bigint NOT NULL CHECK(ends_at>started_at),
    labor integer NOT NULL,
    wage_minor bigint NOT NULL CHECK(wage_minor=25*labor),
    UNIQUE(character_id,request_id),
    CHECK((kind='build_ward' AND event_id IS NULL AND labor=4 AND ends_at=started_at+604800)
       OR (kind='repair_route' AND event_id IS NOT NULL AND labor=3)),
    FOREIGN KEY(character_id,request_id) REFERENCES dao.sect_commands(character_id,request_id)
        DEFERRABLE INITIALLY DEFERRED
);
-- A regional disaster can be repaired only once in the entire world.
CREATE UNIQUE INDEX sect_one_repair ON dao.sect_projects(event_id) WHERE kind='repair_route';
CREATE INDEX sect_ward_active ON dao.sect_projects(sect_id,ends_at) WHERE kind='build_ward';
CREATE INDEX sect_project_rank ON dao.sect_projects(sect_id);
CREATE TRIGGER sect_project_immutable BEFORE UPDATE OR DELETE ON dao.sect_projects
 FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();

-- Beneficiary set is snapshotted. Joining later does not grant old
-- protection; leaving does not revoke a completed seven-day entitlement.
CREATE TABLE dao.sect_ward_beneficiaries(
    project_id bigint NOT NULL REFERENCES dao.sect_projects(id),
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    PRIMARY KEY(project_id,character_id)
);
CREATE INDEX sect_ward_character ON dao.sect_ward_beneficiaries(character_id,project_id);
CREATE TRIGGER sect_ward_beneficiary_immutable BEFORE UPDATE OR DELETE ON dao.sect_ward_beneficiaries
 FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();

-- Integrate the maximum mitigation over each non-overlapping interval.
-- This avoids doubling mitigation when personal and communal wards overlap.
CREATE FUNCTION dao.ward_coverage(who bigint,region_code text,lo bigint,hi bigint)
RETURNS bigint LANGUAGE sql STABLE AS $$
 WITH wards AS (
   SELECT GREATEST(starts_at,lo) AS a,LEAST(ends_at,hi) AS b,mitigation_bps AS power
   FROM dao.estate_wards WHERE character_id=who AND region=region_code AND starts_at<hi AND ends_at>lo
   UNION ALL
   SELECT GREATEST(p.started_at,lo),LEAST(p.ends_at,hi),5000
   FROM dao.sect_projects p JOIN dao.sect_ward_beneficiaries w ON w.project_id=p.id
   WHERE w.character_id=who AND p.kind='build_ward' AND p.region=region_code AND p.started_at<hi AND p.ends_at>lo
 ), edges AS (
   SELECT a AS edge FROM wards UNION SELECT b FROM wards
 ), segments AS (
   SELECT edge AS a,lead(edge) OVER(ORDER BY edge) AS b FROM edges
 )
 SELECT COALESCE(sum((s.b-s.a)*COALESCE((SELECT max(w.power) FROM wards w WHERE w.a<=s.a AND w.b>=s.b),0)),0)::bigint
 FROM segments s WHERE s.b IS NOT NULL AND s.b>s.a
$$;

-- Repair mitigates half of one local event's transport penalties, only
-- after completion. Global storms and already dispatched cargo unchanged.
CREATE OR REPLACE FUNCTION dao.disaster_lane(src text,dst text,at_second bigint)
RETURNS TABLE(freight_unit_minor bigint,travel_seconds bigint,daily_capacity integer)
LANGUAGE sql STABLE AS $$
 SELECT r.freight_unit_minor,
   CASE WHEN src=dst THEN r.travel_seconds
        ELSE r.travel_seconds+LEAST(86400,COALESCE(e.delay,0)) END,
   CASE WHEN src=dst THEN r.daily_capacity
        ELSE (r.daily_capacity::bigint*GREATEST(2000,10000-COALESCE(e.loss,0))/10000)::integer END
 FROM dao.market_routes r
 CROSS JOIN LATERAL (
   SELECT sum(CASE WHEN p.id IS NULL THEN d.capacity_loss_bps ELSE d.capacity_loss_bps/2 END) AS loss,
          sum(CASE WHEN p.id IS NULL THEN d.delay_seconds ELSE d.delay_seconds/2 END)::bigint AS delay
   FROM dao.disaster_events d LEFT JOIN dao.sect_projects p ON p.event_id=d.id AND p.kind='repair_route'
     AND p.started_at<=at_second AND p.ends_at>at_second
   WHERE d.starts_at<=at_second AND d.ends_at>at_second
     AND (d.region IS NULL OR d.region=src OR d.region=dst)
 ) e
 WHERE r.from_region=src AND r.to_region=dst
$$;
CREATE VIEW dao.sect_rank AS
 SELECT s.id AS sect_id,s.name,s.region,count(p.id) AS completed,
        LEAST(COALESCE(sum(p.labor),0),50)::bigint AS score
 FROM dao.sects s JOIN dao.sect_projects p ON p.sect_id=s.id
 WHERE s.leader_id IS NOT NULL GROUP BY s.id;
