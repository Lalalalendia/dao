# DAO roadmap

Status: implementation in independent repository, foundation candidate; acceptance requires CI on exact commit. No TOR integration yet.

| Package | Scope | Acceptance |
|---|---|---|
| DAO-FOUNDATION-01 | Workspace, database, local API, starter reserve/grant, time rules, CI | Real PostgreSQL, concurrent grant once, restart, unauthorized request and reserve exhaustion tests |
| DAO-WORLD-01 | Seven regions, 100 × 100 physical tiles, protected four-plot estate, finite reserve land | Unique land claims, visible map, concurrent ownership tests |
| DAO-FARM-01 | Four crops, timestamp-based planting, harvest, expired crops, daily labor | Atomic seed consumption, harvest once, expiry and restart tests |
| DAO-STORAGE-01 | Batches, FIFO, seed reproduction 5:4, spoilage audit | No duplicate goods, expiry retained, source/sink ledger |
| DAO-MARKET-01A | Regional persistent limit book, reservation, 5% commission, spot settlement | No self trade, double spend, negative balances or expiry reset |
| DAO-MARKET-01B | World book, route capacity, shipping, automatic expiry release | Transit conservation, delivery and spoilage tests |
| DAO-NPC-01 | 14 producers, six-hour schedule, demand-aware production | Solo and 10-player scenarios, no infinite goods or funds |
| DAO-CULT-01 | Recipes, six stages, voluntary accelerated growth, professions | Resource sinks, side skills 60% candidate, measured progression |
| DAO-DISASTER-01 | Warnings, combinations, recovery, limited reserves | Crisis replays, no catastrophic loss of starter plots |
| DAO-TITLE-01 | Hidden titles, three active slots, global leaderboard | No duplicate award or money-transfer ranking points |
| DAO-SECT-01A/B | Shared treasury, rotating stocks, paid tasks, collective wards and repairs | Accounting, access rules, no mandatory work |
| DAO-LAND-01 | Individual prepaid and emergency leases, renewal, expiry and plot reclamation | Finite parcels, starter protection, historical receipts, no double claim, rent reconciliation |
| DAO-PLAYTEST-01A | Real PostgreSQL economy, virtual days, admission ceiling and short matrix | Per-day accounting, 1/10/100/1000 requests, measured economic outcomes |
| DAO-PLAYTEST-01B | Annual economics, matched 28-day scale runs, per-item/cohort diagnostics, scripted seller A/B | Extended reports, zero accounting discrepancies, identifiable bottlenecks |
| DAO-ECON-FISCAL-PILOT | Test-only fiscal recycling A/B using settled charges | Compare yearly liquidity, useful goods, rations, and exact conservation |
| DAO-ECON-NPC-01 | Test-only ablation of procurement, feasible offers, production priority and combined supply | Baseline default unchanged; compare human sales, cash, rations, actual tool/pill volumes and reconciliation |
| DAO-CARRIER-01 | Optional paid expedition of real shipments using existing freight and shared labor | Real accelerated delivery, escrow, one payment or refund, no own trade or minting; annual income comparison |
| DAO-PLAYTEST-01C | Market overview and automated real-browser gameplay | Directional book, expiry, auth, responsive layout and browser commands against disposable PostgreSQL |
| DAO-PERF-01 | Release-mode populated PostgreSQL and localhost HTTP latency baseline | 1/10/100/986 admitted humans, 1/8/32 concurrent workers, P50/P95/P99, throughput, exact conservation |
| DAO-PERF-02 | One consistent market screen transaction; split directional bid/ask query | Exact same-fixture read equivalence, P95/P99 and throughput A/B, full browser regression |
| DAO-PERF-03–07 | Mixed-load baseline, lock profiling, rejected single gate, equal-capacity pools and background progress | Recorded experiments; shared pool remains default |
| DAO-PERF-08–09 | Queued background advisory lock, 500 ms lock timeout | 14/14 NPC turns during saturated test; real PostgreSQL timeout/rollback/reuse tests |
| DAO-PERF-10 | Server background sweep with bounded advisory wait, interleaved queues and soft budget | Exact scheduler under mixed load, bounded attempts, no replay, full CI before acceptance |
| DAO-PLAYTEST-01D-A | Local multi-identity roster, HTTP ownership/isolation and real two-account trade | Distinct verified subjects, no cross-account writes, replay, restart, rotation; loopback only |
| DAO-PERF-11 | Multi-identity release HTTP mixed load with a seeded book | 986 humans + 14 NPCs, 32/64/128 clients, per-account verification, independent SQL reconciliation |
| DAO-PLAYTEST-01D-B | Local player entry, tab session, usable navigation and pilot protocol | Real browser login/provision, 10 private sections, tab isolation, logout/history/401, existing manual mode |
| DAO-PLAYTEST-01D-B2 | Reproducible local pilot launcher, dedicated persistent DB and private roster | Guarded init, distinct identities, stop/restart with persisted planting and idempotent replay |
| DAO-PLAYTEST-01D-B3 | Native Windows x64 pilot bundle and profile-local launcher | Exact SHA, explicit file allowlist and SHA-256 manifest, native startup guard and wrapper checks; actual Docker Desktop pilot still required |
| DAO-PLAYTEST-01D-C | Human playtest, measured bottleneck corrections and remaining economy balance | Real feedback and sustainable income evidence; see [pilot protocol](human-playtest.md) |
| DAO-TOR-01 | Integration identity, routing, isolation, migration and rollback | Separate approval, verified SHA and full TOR regression |

MVP: WORLD/FARM/STORAGE/MARKET/NPC plus modest cultivation. Land trading, sects, advanced contracts, credit, insurance, PvP and monetization are not launch blockers. Keep one world and no seasonal wipe; no permanent connection required. Balance is provisional until human testing.
