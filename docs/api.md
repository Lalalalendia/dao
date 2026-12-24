# HTTP v1 (development)

| Method | Path | Purpose |
|---|---|---|
| GET | / | Foundation status |
| GET | /healthz | Liveness |
| GET | /readyz | PostgreSQL readiness |
| GET | /api/v1/rules | Server time, region/crop parameters |
| GET | /api/v1/character | Local character, 404 if absent |
| POST | /api/v1/character | Idempotent creation and starter grant |

Last two endpoints require explicit Authorization: Bearer DAO_DEV_TOKEN. The server binds to loopback only. No cookie, no client-provided subject, no real login. Do not publish this development API. GET has no writes. POST responds 200 whether newly created or already present; 401 missing/invalid token, 409 finite starter reserve exhausted, 503 storage unavailable. Production auth, CSRF/Origin for cookie sessions, rate limits, HTTPS, and idempotent general commands are pending.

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
For harvest or clear use {"kind":"harvest","planting_id":123} or {"kind":"clear","planting_id":123}. Obtain plot and planting IDs from the farm view. IDs are positive integers. A successful request_id (16–64 ASCII letters, digits, hyphens or underscores) is scoped to the character; an identical retry returns the original receipt, while changing the plot/action returns 409. Failures do not persist a receipt. 400 invalid command; 401 missing/invalid token for valid JSON; 404 missing character or inaccessible plot; 409 business conflict (occupied, not ready, spoiled, no seed, labor limit, mismatched planting or request ID); 503 DB error. Malformed JSON is rejected by Axum. All private reads are non-mutating. The UI holds its local token and pending command only in memory.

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
