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
