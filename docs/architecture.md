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
One subject = one character. Unique slots within each estate. In foundation, slots are logical, not physical map tiles. Starting plot ownership is tied to character.
Perishable lots store immutable creation/expiry; when trade is added, transfer must preserve expiry and origin. Foundation only filters expired seeds in the read view; does not yet execute expiry cleanup.
UTC timestamps stored by DB; crop lifecycle calculated on access using checked arithmetic. The domain clock must be passed explicitly for deterministic replays. Real farm mutations, labor, hazard application and scheduled jobs are next.
No background loop currently. Future jobs use indexed due times, bounded batches, idempotent handlers, backpressure and catch-up. Budget game resources to protect TOR at eventual integration.

## Migration namespace
The SQLx 0.8 migration ledger is resolved using the connection search_path. A database role named dao combined with schema dao can move resolution away from public after the initial migration (SQLx issue #3523). Storage explicitly sets search_path to public on every pooled connection before migration; application SQL always uses dao.*. Do not copy or reset migration history, add IF NOT EXISTS to hide schema drift, or manually change already-applied migrations. The PostgreSQL regression checks one history record in public, absence of shadow history in dao, and concurrent reconnections. Use an isolated database, not TOR's migration ledger.
