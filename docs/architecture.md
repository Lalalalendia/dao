# DAO architecture — foundation

One repository, independent local Axum binary and separate PostgreSQL database/schema dao. No TOR production changes. No microservices, Redis, WebSockets or per-plot ticks.

## Dependency direction
- contracts: authenticated subject and read DTOs. No HTTP, DB or TOR code.
- engine: pure deterministic time and balance rules.
- storage: owns PostgreSQL, transactions, migrations. Depends on engine/contracts.
- web: HTTP, dev authentication, mapping errors and binding dependencies.
- simulation: executes engine rules, initially calendar regression only.
- assets: plain HTML/CSS/JS; all authoritative writes go through server commands.

The local subject is fixed by the server, not a request parameter. Later choose either a versioned Rust package with an identity adapter in TOR or separately deployed service with validated short-lived signed identity claims. Do not copy TOR tables or consume its PC wallet. Link only after separate threat review and explicit integration decision.

## Data invariants
Money = integer hundredths; no floating point. World starter reserve begins at 100,000 stones (1,000 starter grants). Each grant reduces reserve, adds a wallet and creates the grant ledger entry atomically. This finite cap is a development bootstrap choice, not a final world allocation policy. The initial reserve is not from TOR. Starter items are explicit genesis grants; additional resource sinks/sources and inventory ledger are required before trade/production.
One subject = one character. Unique slots within each estate. Starting plots are logical slots tied to their character, within one physical estate tile after WORLD-01.
Perishable lots store immutable creation/expiry; when trade is added, transfer must preserve expiry and origin. Foundation only filters expired seeds in the read view; does not yet execute expiry cleanup.
UTC timestamps stored by DB; crop lifecycle calculated on access using checked arithmetic. The domain clock must be passed explicitly for deterministic replays. Real farm mutations, labor, hazard application and scheduled jobs are next.
No background loop currently. Future jobs use indexed due times, bounded batches, idempotent handlers, backpressure and catch-up. Budget game resources to protect TOR at eventual integration.

## Migration namespace
The SQLx 0.8 migration ledger is resolved using the connection search_path. A database role named dao combined with schema dao can move resolution away from public after the initial migration (SQLx issue #3523). Storage explicitly sets search_path to public on every pooled connection before migration; application SQL always uses dao.*. Do not copy or reset migration history, add IF NOT EXISTS to hide schema drift, or manually change already-applied migrations. The PostgreSQL regression checks one history record in public, absence of shadow history in dao, and concurrent reconnections. Use an isolated database, not TOR's migration ledger.

## Physical world v0.2
The initial map is 100 x 100, seven deterministic rectangular regions. Six thousand cells are reserved for starter estates, 2,000 for expansion, 1,000 for emergencies, 1,000 for roads. This is placeholder terrain geometry, not final visual geography. One cell equals a parcel containing four logical plots. All new characters currently start in the plains (1,500 starter parcels, greater than the finite 1,000-grant money reserve). The SQL migration backfills existing foundation characters once, without regranting resources. The Rust engine and persisted tile classification are checked for parity over all 10,000 coordinates. Starter parcel ownership is unique, region-consistent and part of the grant transaction. No expansion claim, regional relocation, route simulation or reserve release is enabled yet. Public map reads are bounded to 400 cells and hide owner identities.

## Farm v0.3 candidate
A planting snapshots its crop, yield, maturity, spoilage deadline and shelf life. Server time comes from PostgreSQL clock_timestamp after the actor lock. The 24-hour harvest grace is provisional; expired crops can only be cleared, for free. Yield is the base crop yield without regional modifiers or disasters yet. Harvested goods retain maturity as their age origin, not collection time. Seed selection uses first-expiring-first-out (fresh lots only); depleted lots are removed. A command receipt records seed/harvest inventory delta and historical batch ID. One active planting per plot, unique harvest origin and one command per planting/action prevent duplicates. One actor lock serializes farm writes, and the same lock must be used by future inventory/market mutations. Labor is 12 points per UTC day; plant and harvest cost one each; clear costs zero. No daily timer or background per-plot tick. Read snapshots use repeatable read and exclude expired lots; no cleanup yet. Successful idempotency receipts persist, including after replanting. There is no general trade or full inventory ledger yet. Balance parameters await playtesting.

## Inventory v0.3 — STORAGE-01
Migration 0004 snapshots all existing lots (including expired) as opening movements; old farm commands are not replayed. From then on starter grants, harvests, seed use, seed reproduction and spoilage use one shared quantity-write module, with a durable movement per batch/delta in the same transaction. Batch IDs in history intentionally survive batch deletion. Ledger is append-only for row updates/deletes; reconciliation compares sum(delta) with current quantity by batch and item. Application write helpers are the sole quantity writers; DB superusers and direct fixture SQL can bypass application rules, so reconciliation and restricted runtime DB credentials remain important. All commands acquire the same character lock as FARM-01. Reads do not mutate stock. New seed production is a genuine conversion (5:4), not a freshness reset for an existing item. Shelf life is 180 days; per-operation recipe limit 10. Disposal is explicit and bounded to 100 lots; no background loop or gradual quality degradation yet. Market transfers are not implemented and must preserve batch age, origin and journal conservation.
