-- Read-only audit for the fresh multi-identity benchmark world.
-- No fiscal experiment, sect, lease or carrier commands are issued.
WITH
legs AS (
  SELECT buyer_id AS id,buyer_wallet_delta AS delta FROM dao.market_cash_events
  UNION ALL SELECT seller_id,seller_wallet_delta FROM dao.market_cash_events
    WHERE seller_id IS NOT NULL
), cash AS (
  SELECT id,sum(delta) AS q FROM legs GROUP BY id
), goods AS (
  SELECT batch_id,character_id,item_code,sum(delta) AS q
    FROM dao.inventory_movements GROUP BY 1,2,3
), escrow AS (
  SELECT order_id,sum(escrow_delta) AS q FROM dao.market_cash_events GROUP BY 1
), held AS (
  SELECT batch_id,owner_id,sum(remaining) AS q FROM dao.market_orders
    WHERE side='sell' AND status='open' GROUP BY 1,2
)
SELECT json_build_object(
 'humans',(SELECT count(*) FROM dao.characters WHERE NOT is_npc),
 'npcs',(SELECT count(*) FROM dao.npc_agents),
 'grants',(SELECT count(*) FROM dao.ledger WHERE kind='starter_grant'),
 'money',(SELECT starter_reserve_minor+market_treasury_minor+land_treasury_minor+carrier_escrow_minor+
     (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
     (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders)+
     (SELECT COALESCE(sum(treasury_minor),0) FROM dao.sects) FROM dao.world WHERE id=1),
 'starter_reserve',(SELECT starter_reserve_minor FROM dao.world WHERE id=1),
 'human_orders',(SELECT count(*) FROM dao.market_orders o JOIN dao.characters c ON c.id=o.owner_id WHERE NOT c.is_npc),
 'human_commands',(SELECT count(*) FROM dao.market_commands m JOIN dao.characters c ON c.id=m.owner_id WHERE NOT c.is_npc),
 'human_open',(SELECT count(*) FROM dao.market_orders o JOIN dao.characters c ON c.id=o.owner_id WHERE NOT c.is_npc AND o.status='open'),
 'human_trades',(SELECT count(*) FROM dao.market_trades t JOIN dao.characters b ON b.id=t.buyer_id JOIN dao.characters s ON s.id=t.seller_id WHERE NOT b.is_npc OR NOT s.is_npc),
 'human_bad_wallet',(SELECT count(*) FROM dao.wallets w JOIN dao.characters c ON c.id=w.character_id WHERE NOT c.is_npc AND w.balance_minor<>10000),
 'bad_plots',(SELECT count(*) FROM dao.characters c WHERE (SELECT count(*) FROM dao.plots p WHERE p.character_id=c.id AND p.lease_id IS NULL)<>4),
 'bad_cash',(SELECT count(*) FROM dao.wallets w JOIN dao.ledger l ON l.character_id=w.character_id AND l.kind='starter_grant' LEFT JOIN cash c ON c.id=w.character_id WHERE w.balance_minor<>l.amount_minor+COALESCE(c.q,0)),
 'bad_goods',(SELECT count(*) FROM goods g FULL JOIN dao.inventory_batches b ON b.id=g.batch_id AND b.character_id=g.character_id AND b.item_code=g.item_code WHERE COALESCE(g.q,0)<>COALESCE(b.quantity,0)),
 'bad_escrow',(SELECT count(*) FROM dao.market_orders o LEFT JOIN escrow e ON e.order_id=o.id WHERE o.reserved_minor<>COALESCE(e.q,0)),
 'bad_held_goods',(SELECT count(*) FROM held h FULL JOIN dao.inventory_batches b ON b.id=h.batch_id AND b.character_id=h.owner_id WHERE COALESCE(h.q,0)<>COALESCE(b.reserved_units,0)),
 'bad_npc_turns',(SELECT count(*) FROM dao.npc_agents a WHERE a.turns<>(SELECT count(*) FROM dao.npc_turns t WHERE t.slot=a.slot) OR a.missed_rations<>(SELECT count(*) FROM dao.npc_turns t WHERE t.slot=a.slot AND NOT t.ate))
);
