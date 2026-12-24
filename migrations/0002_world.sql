-- Finite coordinate map. A tile is a parcel/estate, not a crop plot.
ALTER TABLE dao.characters
    ADD CONSTRAINT character_id_region_unique UNIQUE (id, region);

CREATE TABLE dao.world_tiles (
    x integer NOT NULL CHECK (x >= 0 AND x < 100),
    y integer NOT NULL CHECK (y >= 0 AND y < 100),
    region text NOT NULL REFERENCES dao.regions(code),
    land_kind text NOT NULL CHECK (land_kind IN ('starter','expansion','emergency','road')),
    starter_owner_id bigint UNIQUE,
    PRIMARY KEY (x, y),
    FOREIGN KEY (starter_owner_id, region) REFERENCES dao.characters(id, region),
    CHECK (starter_owner_id IS NULL OR land_kind = 'starter')
);
CREATE INDEX world_free_starter ON dao.world_tiles (region, y, x)
    WHERE land_kind = 'starter' AND starter_owner_id IS NULL;

INSERT INTO dao.world_tiles(x,y,region,land_kind)
SELECT x,y,
    CASE
        WHEN y < 25 THEN CASE WHEN x < 50 THEN 'north' ELSE 'mountains' END
        WHEN y < 50 THEN 'plains'
        WHEN y < 75 THEN CASE WHEN x < 50 THEN 'spirit_forest' ELSE 'marsh' END
        ELSE CASE WHEN x < 50 THEN 'wastes' ELSE 'spirit_valleys' END
    END,
    CASE
        WHEN x % 10 < 6 THEN 'starter'
        WHEN x % 10 < 8 THEN 'expansion'
        WHEN x % 10 = 8 THEN 'emergency'
        ELSE 'road'
    END
FROM generate_series(0,99) AS gx(x)
CROSS JOIN generate_series(0,99) AS gy(y);

-- Upgrade an existing foundation world without giving extra money or plots.
WITH people AS (
    SELECT id, region, row_number() OVER (PARTITION BY region ORDER BY id) AS n
    FROM dao.characters
), tiles AS (
    SELECT x,y,region,row_number() OVER (PARTITION BY region ORDER BY y,x) AS n
    FROM dao.world_tiles WHERE land_kind='starter'
)
UPDATE dao.world_tiles AS w
SET starter_owner_id = p.id
FROM people p JOIN tiles t ON t.region=p.region AND t.n=p.n
WHERE w.x=t.x AND w.y=t.y;

DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM dao.characters c
        WHERE NOT EXISTS (SELECT 1 FROM dao.world_tiles t WHERE t.starter_owner_id=c.id)
    ) THEN
        RAISE EXCEPTION 'Insufficient starter parcels to migrate existing characters';
    END IF;
END $$;
