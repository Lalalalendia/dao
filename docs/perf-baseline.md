# Measured release baseline (PERF-01)
PR #20, exact SHA ab4214a88d00e0f09e36c1cd0e6cc59d21b2d838,
[performance run 52350257788](https://github.com/Lalalalendia/dao/actions/runs/52350257788).
Merged main 8b8238697a3ac350c929d4f0bdce449e68f9ff19.
All five workflow groups passed, including 4 populated storage jobs and
1 localhost HTTP job. 7 actual game days; 14 NPCs; eight SQL connections.
32 closed-loop workers, values in milliseconds (nearest-rank P95).
| Operation | 1 human | 10 | 100 | 986 |
|---|---:|---:|---:|---:|
| Character |2.754|3.156|2.917|6.972|
| Farm |6.210|7.870|6.741|17.314|
| Storage |7.000|7.648|6.337|15.026|
| Market book |11.318|13.926|13.424|62.377|
| Market overview |9.793|14.977|17.300|135.861|
| Market refresh (5 reads) |34.410|45.096|43.178|243.872|
| World tiles |10.762|10.278|10.838|21.469|
| Leaderboard |2.058|2.664|7.017|52.164|
| Land |25.106|28.217|24.348|55.589|
| Exact market replay |13.653|16.038|13.689|29.648|

986-human fixture: 24993 orders, 3183 open, 2622 trades, 17564 batches,
9480 plantings. At 32 workers: market refresh 143.23 operations/s, 221.995
ms P50, 243.872 P95, 256.143 P99; create/cancel 141.57 pairs/s (283.14
commands/s), 237.406 ms pair P95. All 986 eligible writers, 2958 pairs,
2958 replays, no errors or accounting changes. Local HTTP one-identity
32-client P95: book 15.467 ms, overview 11.406 ms, land 42.613 ms,
exact replay 22.066 ms. Sequential HTTP write pairs 208.16/s.
Different runner CPUs across populations (AMD EPYC and Intel Xeon);
not a controlled cross-population hardware comparison. Real latency,
not a production SLA; no external network or multi-account HTTP auth.
Prioritize overview and five-read fan-out; preserve accounting and
market semantics, measure exact equivalence and A/B on the same fixture.

## Multi-identity HTTP baseline (PERF-11)
PR #31, exact head 5dc61acdeff5473d542a1daccb5cc37816711fc0;
[DAO Multi HTTP run 52559004311](https://github.com/Lalalalendia/dao/actions/runs/52559004311).
Merged main 5357ab50af6a22f69799fa5c6147bab7e0e19779. Both CI groups passed.
986 humans and 14 NPCs, 1,972 initial human orders, eight DB connections,
release Axum on loopback, three approximately 10-second mixed windows.

| P95 (ms) / clients | 32 | 64 | 128 |
|---|---:|---:|---:|
| Character | 89.823 | 192.215 | 399.494 |
| Farm | 95.779 | 194.002 | 399.541 |
| Storage | 95.725 | 190.910 | 399.905 |
| Market refresh | 133.681 | 231.985 | 436.790 |
| World tiles | 93.898 | 195.682 | 403.224 |
| Leaderboard | 94.441 | 190.588 | 395.180 |
| Create/cancel pair | 231.726 | 427.148 | 806.109 |
| HTTP requests | 3523 | 3553 | 3646 |
| Trade pairs | 392 | 416 | 448 |
| Wall ms | 10090.034 | 10178.871 | 10488.862 |

10,722 measured HTTP requests, 1,256 completed pairs, all 986 distinct
human identities touched in every window, zero unexpected errors. All
account balances, inventory and orders passed HTTP verification and
independent SQL reconciliation. About 348–349 requests/s; tail latency
rises with concurrency. Fresh seeded book, no matched human trades in
stress phase; the separate two-account smoke covers a genuine trade.
Not a production SLA, mature database comparison, internet measurement,
or a human playtest.
