-- Titles are awarded from successful domain receipts, never from client claims.
CREATE TABLE dao.title_catalog (
    code text NOT NULL,
    tier integer NOT NULL CHECK(tier BETWEEN 1 AND 3),
    threshold bigint NOT NULL CHECK(threshold>0),
    PRIMARY KEY(code,tier),
    UNIQUE(code,threshold)
);
INSERT INTO dao.title_catalog VALUES
 ('farmer',1,10),('farmer',2,50),('farmer',3,150),
 ('seedkeeper',1,10),('seedkeeper',2,50),('seedkeeper',3,150),
 ('artisan',1,10),('artisan',2,50),('artisan',3,150),
 ('survivor',1,3),('survivor',2,15),('survivor',3,50),
 ('cultivator',1,1),('cultivator',2,3),('cultivator',3,5);
CREATE TABLE dao.title_progress(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    code text NOT NULL,
    progress bigint NOT NULL CHECK(progress>=0),
    PRIMARY KEY(character_id,code)
);
CREATE TABLE dao.title_awards(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    code text NOT NULL,
    tier integer NOT NULL,
    earned_at bigint NOT NULL CHECK(earned_at>=0),
    PRIMARY KEY(character_id,code,tier),
    FOREIGN KEY(code,tier) REFERENCES dao.title_catalog(code,tier)
);
CREATE TRIGGER title_award_immutable BEFORE UPDATE OR DELETE ON dao.title_awards
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
CREATE TABLE dao.productive_days(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    day_number bigint NOT NULL CHECK(day_number>=0),
    PRIMARY KEY(character_id,day_number)
);
CREATE TABLE dao.title_slots(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    slot integer NOT NULL CHECK(slot BETWEEN 1 AND 3),
    code text,
    minimum_tier integer NOT NULL DEFAULT 1 CHECK(minimum_tier=1),
    switch_at bigint NOT NULL CHECK(switch_at>=0),
    PRIMARY KEY(character_id,slot),
    UNIQUE(character_id,code),
    FOREIGN KEY(character_id,code,minimum_tier) REFERENCES dao.title_awards(character_id,code,tier)
);
CREATE TABLE dao.title_commands(
    character_id bigint NOT NULL REFERENCES dao.characters(id),
    request_id text NOT NULL CHECK(length(request_id) BETWEEN 16 AND 64),
    slot integer NOT NULL CHECK(slot BETWEEN 1 AND 3),
    code text,
    switch_at bigint NOT NULL CHECK(switch_at>=0),
    PRIMARY KEY(character_id,request_id)
);
CREATE TRIGGER title_command_immutable BEFORE UPDATE OR DELETE ON dao.title_commands
FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();

-- Persistent aggregates, bounded by the maximum meaningful threshold.
CREATE FUNCTION dao.advance_title(who bigint,title_code text,amount bigint,at_second bigint)
RETURNS void LANGUAGE plpgsql AS $$
DECLARE total bigint; ceiling bigint;
BEGIN
    IF amount<=0 OR NOT EXISTS(SELECT 1 FROM dao.characters WHERE id=who AND NOT is_npc) THEN
        RETURN;
    END IF;
    SELECT max(threshold) INTO STRICT ceiling FROM dao.title_catalog WHERE code=title_code;
    IF ceiling IS NULL THEN RAISE EXCEPTION 'unknown title'; END IF;
    INSERT INTO dao.title_progress AS p(character_id,code,progress)
       VALUES(who,title_code,LEAST(amount,ceiling))
       ON CONFLICT(character_id,code) DO UPDATE SET progress=LEAST(ceiling,p.progress+EXCLUDED.progress)
       RETURNING progress INTO total;
    INSERT INTO dao.title_awards(character_id,code,tier,earned_at)
       SELECT who,code,tier,at_second FROM dao.title_catalog WHERE code=title_code AND threshold<=total
       ON CONFLICT DO NOTHING;
END
$$;
CREATE FUNCTION dao.mark_productive_day(who bigint,at_second bigint)
RETURNS void LANGUAGE sql AS $$
    INSERT INTO dao.productive_days(character_id,day_number)
      SELECT id,at_second/86400 FROM dao.characters WHERE id=who AND NOT is_npc
      AND (SELECT count(*) FROM dao.productive_days WHERE character_id=who)<50
      ON CONFLICT DO NOTHING
$$;

-- Backfill from existing committed receipts. Award time is migration time,
-- not invented historical unlock time. Activity dates come from receipts.
WITH metrics AS (
    SELECT character_id,'farmer'::text AS code,count(*)::bigint AS amount FROM dao.farm_commands
      WHERE kind='harvest' GROUP BY character_id
    UNION ALL SELECT character_id,'seedkeeper',sum(runs)::bigint FROM dao.inventory_commands
      WHERE kind='make_seeds' GROUP BY character_id
    UNION ALL SELECT character_id,'artisan',sum(CASE WHEN output_item IN ('ore','wood') THEN output_units/2 ELSE output_units END)::bigint FROM dao.cultivation_commands
      WHERE kind='produce' GROUP BY character_id
    UNION ALL SELECT character_id,'survivor',count(*)::bigint FROM dao.disaster_harvests
      WHERE exposure_bps<0 AND actual_yield<base_yield GROUP BY character_id
    UNION ALL SELECT character_id,'cultivator',stage::bigint FROM dao.cultivation WHERE stage>0
)
SELECT dao.advance_title(character_id,code,amount,floor(extract(epoch FROM statement_timestamp()))::bigint)
FROM metrics;
INSERT INTO dao.productive_days(character_id,day_number)
SELECT character_id,day_number FROM (
    SELECT d.*,row_number() OVER(PARTITION BY character_id ORDER BY day_number) AS n
    FROM (
      SELECT DISTINCT a.character_id,a.occurred_at/86400 AS day_number FROM (
        SELECT character_id,occurred_at FROM dao.farm_commands WHERE kind='harvest'
        UNION ALL SELECT character_id,occurred_at FROM dao.inventory_commands WHERE kind='make_seeds'
        UNION ALL SELECT character_id,occurred_at FROM dao.cultivation_commands WHERE kind IN ('train','breakthrough','produce')
      ) a JOIN dao.characters c ON c.id=a.character_id WHERE NOT c.is_npc
    ) d
) limited WHERE n<=50
ON CONFLICT DO NOTHING;

CREATE FUNCTION dao.title_farm_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.kind='harvest' THEN
   PERFORM dao.advance_title(NEW.character_id,'farmer',1,NEW.occurred_at);
   IF EXISTS(SELECT 1 FROM dao.disaster_harvests WHERE planting_id=NEW.planting_id
          AND exposure_bps<0 AND actual_yield<base_yield) THEN
      PERFORM dao.advance_title(NEW.character_id,'survivor',1,NEW.occurred_at);
   END IF;
   PERFORM dao.mark_productive_day(NEW.character_id,NEW.occurred_at);
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER title_after_farm AFTER INSERT ON dao.farm_commands
FOR EACH ROW EXECUTE FUNCTION dao.title_farm_receipt();
CREATE FUNCTION dao.title_inventory_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.kind='make_seeds' THEN
   PERFORM dao.advance_title(NEW.character_id,'seedkeeper',NEW.runs,NEW.occurred_at);
   PERFORM dao.mark_productive_day(NEW.character_id,NEW.occurred_at);
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER title_after_inventory AFTER INSERT ON dao.inventory_commands
FOR EACH ROW EXECUTE FUNCTION dao.title_inventory_receipt();
CREATE FUNCTION dao.title_cult_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.kind='produce' THEN
   PERFORM dao.advance_title(NEW.character_id,'artisan',CASE WHEN NEW.output_item IN ('ore','wood') THEN NEW.output_units/2 ELSE NEW.output_units END,NEW.occurred_at);
 ELSIF NEW.kind='breakthrough' THEN
   PERFORM dao.advance_title(NEW.character_id,'cultivator',1,NEW.occurred_at);
 END IF;
 IF NEW.kind IN ('train','breakthrough','produce') THEN
   PERFORM dao.mark_productive_day(NEW.character_id,NEW.occurred_at);
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER title_after_cult AFTER INSERT ON dao.cultivation_commands
FOR EACH ROW EXECUTE FUNCTION dao.title_cult_receipt();

-- Protection strength is fixed when the ward is installed.
ALTER TABLE dao.estate_wards ADD COLUMN mitigation_bps integer NOT NULL DEFAULT 5000
 CHECK(mitigation_bps BETWEEN 5000 AND 8000);
-- Public ranking is not based on money, purchases or trade volume.
CREATE VIEW dao.title_rank AS
SELECT c.id AS character_id,c.region,p.profession,COALESCE(p.stage,0) AS stage,
  COALESCE(a.tiers,0) AS earned_tiers,LEAST(COALESCE(d.days,0),50) AS productive_days,
  (100*COALESCE(p.stage,0)+10*COALESCE(a.tiers,0)+LEAST(COALESCE(d.days,0),50))::bigint AS score
FROM dao.characters c LEFT JOIN dao.cultivation p ON p.character_id=c.id
LEFT JOIN (SELECT character_id,count(*) AS tiers FROM dao.title_awards GROUP BY character_id) a ON a.character_id=c.id
LEFT JOIN (SELECT character_id,count(*) AS days FROM dao.productive_days GROUP BY character_id) d ON d.character_id=c.id
WHERE NOT c.is_npc;
