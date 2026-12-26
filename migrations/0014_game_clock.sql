-- Authoritative database time. No client, HTTP, environment or session override.
CREATE FUNCTION dao.game_second() RETURNS bigint
LANGUAGE sql VOLATILE AS $$
 SELECT floor(extract(epoch FROM clock_timestamp()))::bigint
$$;
CREATE OR REPLACE VIEW dao.active_plots AS
SELECT p.id,p.character_id,p.slot,p.lease_id,l.ends_at AS lease_ends_at
FROM dao.plots p LEFT JOIN dao.land_leases l ON l.id=p.lease_id
WHERE p.lease_id IS NULL OR (l.released_at IS NULL AND l.ends_at>dao.game_second());
