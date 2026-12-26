# Initial real economy baseline
Source: PR #14, SHA 309127da8e226f9f67d453cf02192cab972b9877,
[DAO Playtest run 51947500657](https://github.com/Lalalalendia/dao/actions/runs/51947500657).
Six scenarios passed daily accounting, all with 14 NPCs. Counts below are
from the actual final job log lines (not estimated from an earlier simulator).

| Requested | Admitted | Days | Weather | Trades | Buy units filled | Buy units submitted | Accepted human commands | Rejected human commands |
|---:|---:|---:|---|---:|---:|---:|---:|---:|
|1|1|28|off|809|1011|2285|214|6|
|1|1|28|on|841|1049|2402|213|6|
|10|10|28|off|1142|1474|2748|2218|39|
|10|10|28|on|1213|1547|2682|2249|39|
|100|100|7|on|681|895|2199|6285|7|
|1000|986|3|on|840|1017|5718|30787|8|

Totals: 5526 trades, 41966 accepted human commands. No NPC missed ration
in any scenario; final human rice+wheat availability was 100%, no human
available cash below 800 minor at the sampled checkpoints. Fixed reserve
rejected exactly 14 admissions at 1000 requests. Zero reconciliation
errors by the per-day assertions. CSV artifact listing returned empty in
the connector despite upload step success, so no additional artifact-only
metrics are asserted here.

## Interpret with caution
Submitted buy units include reissued orders. 17.79% aggregate fill in
the 986-player case is not 82.21% unhappy players or food shortages.
The runs have different durations, all humans provision into plains, and
NPC/NPC trades can inflate aggregate liquidity. Short calendar runs do not
establish annual survival, liquidity or sustainable treasury circulation.
No change to live pricing, monetary issuance, NPC count or fee rates is
justified yet.

## Follow-up
Extended workflow: paired 365-day 1/10-player weather conditions, 28-day
100/986-player runs, and a 986-player demand-aware scripted seller variant
using real crossing bids. Fix harness's first-page-only sale selection
by traversing actual inventory pages. Record per actor type and SKU:
submitted, filled, cancelled/open volume, realized VWAP inputs, available
stock and holders, spoilage/production. Record human/NPC trade pairs,
region/profession cash/escrow and progression. Log checkpoints so results
are inspectable even if artifacts are unavailable. These are experimental
test policies only. Every scenario still uses real Storage and normal
resource limits, with no production economy rule changes.
