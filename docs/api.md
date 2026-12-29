# HTTP v1 (development)

| Method | Path | Purpose |
|---|---|---|
| GET | / | Foundation status |
| GET | /healthz | Liveness |
| GET | /readyz | PostgreSQL readiness |
| GET | /api/v1/rules | Server time, region/crop parameters |
| GET | /api/v1/character | Local character, 404 if absent |
| POST | /api/v1/character | Idempotent creation and starter grant |

Last two endpoints require explicit Authorization: Bearer with either the single DAO_DEV_TOKEN or one token from the configured DAO_DEV_ROSTER_FILE (exactly one mode). The server binds to loopback only. No cookie, no client-provided subject, no real login. Do not publish this development API. GET has no writes. POST responds 200 whether newly created or already present; 401 missing/invalid token, 409 finite starter reserve exhausted, 503 storage unavailable. Production auth, CSRF/Origin for cookie sessions, rate limits, HTTPS, and idempotent general commands are pending. The development roster maps each token to a stable server-selected local-playtest subject; duplicate tokens/IDs and ambiguous authorization headers are rejected. No request-supplied identity can override the token. All private routes share this adapter. The file is loaded at startup, must be private (0600 on Unix), and is never served or logged. Token rotation/removal takes effect on restart. The single-demo mode retains local:demo.

## WORLD-01 development endpoints

| Method | Path | Purpose |
|---|---|---|
| GET | /world | Interactive coordinate viewport (no world mutation) |
| GET | /api/v1/world/tiles?x=0&y=25&width=20&height=20 | Bounded public occupancy, no owner identities |
| GET | /api/v1/estate | Authenticated local character's protected parcel |

Coordinates are zero-based, 0–99. Window edges must stay inside the world; each dimension 1–20, invalid/missing input 400. Estate returns 404 before provisioning, 401 without a valid local token. Character creation returns 409 if the starter parcel pool is exhausted; all grants roll back in the same transaction.

## FARM-01 development endpoints

| Method | Path | Purpose |
|---|---|---|
| GET | /farm | Local browser farm |
| GET | /api/v1/farm | Private plots, active planting status, available stock and labor |
| POST | /api/v1/farm/command | Atomic plant, harvest or clear |

Farm API requires the same explicit bearer token. No client time, character ID or yield is accepted. Example body:
```json
{"request_id":"local-request-000001","plot_id":1,"action":{"kind":"plant","crop":"rice"}}
```
For harvest or clear use {"kind":"harvest","planting_id":123} or {"kind":"clear","planting_id":123}. Obtain plot and planting IDs from the farm view. IDs are positive integers. A successful request_id (16–64 ASCII letters, digits, hyphens or underscores) is scoped to the character; an identical retry returns the original receipt, while changing the plot/action returns 409. Failures do not persist a receipt. 400 invalid command; 401 missing/invalid token for valid JSON; 404 missing character or inaccessible plot; 409 business conflict (occupied, not ready, spoiled, no seed, labor limit, mismatched planting or request ID); 503 DB error. Malformed JSON is rejected by Axum. All private reads are non-mutating. Direct per-page entry keeps its token and pending command in memory. An explicit successful local home-page login may remember the bearer token in the current tab's sessionStorage on loopback only; no localStorage or cookies. Each private API request still verifies the bearer. Local logout clears this tab, not the server-side roster; other or duplicated tabs are not revoked. Pending commands remain in memory. Do not expose this development session mechanism publicly.

## STORAGE-01 development endpoints

| Method | Path | Purpose |
|---|---|---|
| GET | /storage | Browser warehouse and seed reproduction |
| GET | /api/v1/storage?after_id=0 | Private stock totals and up to 100 batches |
| GET | /api/v1/storage/ledger?after_id=0 | Private journal, up to 100 movements |
| POST | /api/v1/storage/command | Atomic seed production or disposal |

All API routes require the local bearer token; cursors are nonnegative numeric IDs (default 0); use next_after_id until null. Requests:
```json
{"request_id":"seed-production-0001","action":{"kind":"make_seeds","crop":"rice","runs":2}}
{"request_id":"discard-expired-0001","action":{"kind":"discard_expired"}}
```
Each recipe costs 5 fresh produce and one labor, outputs 4 new seeds with 180-day shelf life; 1–10 runs per command. Use earliest expiry first, then batch ID. A successful command is replayable by the same inventory request ID and action; a different action under that ID yields 409. Farm and inventory command ID namespaces are separate. A failed operation changes no stock or labor. Disposal is free, removes up to 100 expired lots and records every quantity; repeat with a **new** ID to remove more lots. No automatic cleanup worker yet. Expired goods are unusable even before disposal.

## MARKET-01A development endpoints
`GET /market` is the local browser page. Authenticated `GET /api/v1/market?item_code=rice` returns the character's regional book (up to 100 bids/asks each), free/escrow cash and all own open orders (including expired). `GET /api/v1/market/trades` returns up to 100 recent personal trades. `POST /api/v1/market/command` accepts:
```json
{"request_id":"market-buy-00000001","action":{"kind":"buy","item_code":"rice","quantity":4,"limit_minor":200}}
{"request_id":"market-sell-0000001","action":{"kind":"sell","batch_id":123,"quantity":4,"limit_minor":180}}
{"request_id":"market-cancel-00001","action":{"kind":"cancel","order_id":12}}
{"request_id":"market-match-000001","action":{"kind":"match","order_id":12}}
```
Price is integer hundredths; 1–100000 minor units, quantity 1–1000, 32 open orders per character. Sale refers to a specific own batch; purchase reserves limit times quantity. Placement automatically matches up to 16 counterparties, or remains open. Match continues an own open order. Cancel releases the unfilled reserve, including expired orders. Successful commands replay exactly. Order lifetime at most 24 hours, shortened to sale lot expiry. Expired orders excluded from execution; no automatic cancellation yet. Errors 400 invalid command, 404 missing/inaccessible order, 409 insufficient cash/stock, expired/closed order, open-order limit or request conflict. Market command IDs are scoped separately from farm and storage. No cross-region matching or NPC market maker yet. UI local identity only.

## MARKET-01B: world delivery
New orders are global; orders already open before migration retain local-only scope. Buy limit includes freight, ask excludes freight. The public book exposes raw limit, effective_limit_minor relative to the viewer's region, freight_unit_minor, travel_seconds, worldwide. Displayed prices are indicative; current capacity and lot freshness are checked when matching. Trade price is the commodity price; freight_minor is the total transport charge, commission_minor is the seller fee. GET /api/v1/market/shipments returns up to 100 personal shipments, pending first. Inventory batches expose available_at (null when released), and stock exposes transit_units. Remote purchases are unusable until delivery completes. Server worker checks expired orders and due shipments every 30 seconds; each transaction handles at most 32 of each. No client time or worker endpoint.

## NPC-01
GET /npc is the local world population view. GET /api/v1/npcs returns the 14 internal agent slots (or empty array when never bootstrapped), region, profession, primary crop, turn count, schedule, missed rations and remaining extraction reserve. No account IDs, private balances, credentials or command endpoint are exposed. Player commands still use the fixed authenticated local demo subject. External identity adapters cannot construct the reserved npc namespace. `DAO_NPC_ENABLED=1` enables bootstrap and scheduling on the local server.

## CULT-01
GET /cultivation: local UI. Authenticated GET /api/v1/cultivation: profession (null until chosen), stage 0–5, XP, next threshold, current labor/training limits and regional player extraction reserves. POST /api/v1/cultivation/command: request_id (16–64 ASCII letters/digits/hyphen/underscore) plus one action:
- {"kind":"choose","profession":"farmer"} (one permanent choice)
- {"kind":"train","accelerated":false} (or true)
- {"kind":"breakthrough"}
- {"kind":"produce","profession":"miner","runs":3}
All decisions use DB time; no arbitrary XP, input, yield or actor fields. Same successful ID/action returns historical receipt; changed action under same ID returns 409. Invalid input 400, unauthenticated 401 for valid JSON, missing character 404; blocked progression, missing goods, exhausted labor/deposit or changed profession 409. NPC identities cannot use player cultivation.

## DISASTER-01
GET /disasters, GET /api/v1/disasters (public: published warnings, active events and seven days of recent ended events, bounded to 100). Unannounced future events are not returned. GET /api/v1/ward (private current protection) and POST /api/v1/ward (private install with {"request_id":"ward-install-00000001"}). Successful identical retries return original interval; overlapping new ward rejected (409). Expired/held/transit materials cannot be consumed. No public admin event creation or client clock. Farm yield_units remains the nominal planting yield; actual harvested units are returned in farm receipt. World book shows current weather-adjusted travel time, indicative; matching enforces current capacity and freshness. Set DAO_DISASTER_ENABLED=1 in local dev to generate events. Disabling scheduling does not erase existing events.

## TITLE-01
GET /titles and authenticated GET /api/v1/titles show only earned titles, current tier/bonus, next threshold for discovered titles, hidden count and three slots. POST /api/v1/titles accepts {"request_id":"title-slot-00000001","slot":1,"code":"farmer"} or code:null to clear. Only earned titles, no duplicates, six-hour cooldown per changed slot, successful replay returns original receipt. No progress, actor, tier or clock fields. GET /api/v1/leaderboard (optional ?profession=farmer) returns up to 100 scored human characters, deterministic ties by score/stage/character ID. Public entries contain numeric game character ID, not external identity, email, wallet or subject.

Cultivation view includes artisan_tier/cultivator_tier for exact active-bonus previews. Ward view exposes current_mitigation_bps (null without ward) and next_mitigation_bps; equipping a title does not alter an existing ward.

## SECT-01A
GET /sects and public GET /api/v1/sects (first 100 summaries, including dormant groups; no treasury/stock/member IDs). Authenticated GET /api/v1/sect returns own membership, private treasury/stock, member game IDs and per-character remaining daily caps; no external identities. POST /api/v1/sect accepts request_id plus one action: create{name}, join{sect_id}, leave, transfer_leader{character_id}, donate_money{amount_minor}, donate_goods{batch_id,quantity}, claim_ration{batch_id,quantity}, discard_expired. JSON action kind snake_case; no client-supplied actor, treasury or clock. Private operations require membership and same region. Invalid input 400, unauthenticated 401, permission 403, missing group 404, limits/conflicts 409. Same-ID same-action returns original receipt; no rank credit for donations, withdrawals or membership.

## SECT-01B
POST /api/v1/sect additionally accepts build_ward or repair_route{event_id}. Successful project receipt money_minor is the wage credited to the acting member; units is total shared inputs consumed. Same request ID replays the original receipt even after the event or membership ends. Member home.projects includes ward_until, eligibility (event/membership, not stock or labor), repairable active local event targets, completed and score. GET /api/v1/sect-rank: public top 100 active sects with completed work, no cash, stock or member IDs.

## LAND-01
GET /land, authenticated GET/POST /api/v1/land. Actions rent{}, emergency{}, renew{lease_id}, return{lease_id} use the standard request_id/action envelope. Empty actions reject unknown fields. Receipt fee_minor is the rent paid; ends_at is the original receipt's term boundary. Private view gives active counts, free parcels, current eligibility and last 20 lease records; eligibility is not a quote of stock, wallet or labor sufficiency. PlotView adds lease_ends_at (null for permanent plots); expired plots excluded from farm, character and estate counts immediately. Farm commands replay prior receipts even after expiration, but new commands on expired/returned plots reject 409. Planting requires maturity strictly before lease end. Public map retains occupancy-only fields and marks held lease parcels occupied until reclamation. No client time, NPC leases, public grants or land transfer.

## CARRIER-01
GET /carrier and authenticated GET/POST /api/v1/carrier. POST strict JSON {request_id,trade_id}. The receipt records the actual accepted ETA, original ETA, fixed wage in minor units, labor and claim timestamp. Offers are indicative quotes (first 50 local-origin eligible shipments), recalculated under lock. A job is pending until the normal shipment maintenance commits; paid if delivered, refunded if spoiled. View includes private jobs (last 50, pending first), total earned and labor/active limits; no counterparty IDs. Replays return the original receipt even after settlement. No client-supplied wage, time or identity. Market trade history retains original quoted ETA; shipment view and pending lot use accelerated ETA.

## Market overview
Authenticated GET /api/v1/market/overview returns one read-only snapshot for all 12 items, including usable unreserved personal stock, bid/ask volume (capped by remaining lane capacity independently per item and direction), best delivery-adjusted seller/buyer limit or null. Own orders, expired orders, old local-only orders outside region, saturated lanes and incoming lots that cannot survive delivery are excluded. This is indicative, not a binding execution quote: outgoing lot age, shared lane capacity across products, price-time matching and fees still apply. No order placement or price change. The original book and transaction routes are unchanged.

## Combined market refresh
Authenticated GET `/api/v1/market/refresh?item_code=rice` returns `{book, warehouse, overview, trades, delivery}` using the existing individual response schemas in one read-only repeatable-read PostgreSQL snapshot. The book, warehouse and overview share the same `server_unix_seconds`. Warehouse is first page; existing pagination endpoints remain supported. Unknown item is 400; unknown query fields are rejected, unauthorized requests 401. Subject still comes exclusively from the development authentication adapter. Read-only indicative data, not a binding trade quote. Existing market, inventory, overview, trades and shipments routes remain available.
