# DAO development rules

- DAO is an independent game repository; no changes to TOR, its VPS, identity or payments without a separate integration decision.
- Engine is deterministic and independent of HTTP/SQL. Time is explicit, server-authoritative UTC seconds; do not tick every plot.
- Storage is the sole owner of SQL writes. Atomic commands, nonnegative integer money/quantities, immutable event identities, idempotency, and concurrent/restart tests are required.
- Separate game currency and accounts from TOR PC. A grant must have a finite source. No infinite NPC purchases or inventory, no expiry reset on transfer.
- Development authentication is local only. Do not expose it through a public reverse proxy. Production identity adapter must authenticate a verified issuer and subject; never trust a user-supplied ID.
- Use small PRs, preserve research provenance, keep raw datasets/archives outside Git. No secrets, novel source text, personal data or production dumps.
- Mark implementation complete only after tests on the final SHA. Do not claim human playtests or load-test results from economic simulations.
