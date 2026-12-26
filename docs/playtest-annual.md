# Annual economy observations and fiscal candidate
Source: PR #15 SHA 27306efa72e83c971e298c38d9c9806bc8fe1d62,
[extended run 51956183695](https://github.com/Lalalalendia/dao/actions/runs/51956183695).
All seven extended jobs passed conservation; PR #15 merged to main
at c47edc2c045ab5787997bf5e0214ae046ba10d05. Figures are from final checkpoint logs.

## Annual baseline
Amounts in minor units unless otherwise stated. Only already issued funds
in denominator, not unissued starter reserve.

| Humans | Weather | Trades | Human buy filled/submitted | NPC missed rations | Human available wallet sum | Market treasury | Land treasury | Issued | Govt share |
|---:|---|---:|---|---:|---:|---:|---:|---:|---:|
|1|off|6230|117/327|0|120|130840|2940|150000|89.19%|
|1|on|6378|150/450|0|544|134575|2940|150000|91.68%|
|10|off|8440|1473/2074|0|9743|181498|5320|240000|77.84%|
|10|on|8772|1491/2075|2|12566|193305|5320|240000|82.76%|

NPC-only trades: 6130, 6235, 7094, 7413 respectively. Final food
availability: 1/1, 1/1, 10/10, 9/10. Low-cash humans: one in each case.
Discarded units: 13392,12523,30748,28602. Tool buy fills by humans:
0/99,0/138,1/47,2/43. NPC tool holders: zero in all four annual runs.
NPC extraction deposits still 2012,2026,1938,1982 units of original 2160:
depletion is NOT the primary bottleneck under these policies. Players' and
NPCs' money moves into an inaccessible treasury because all commission and
freight are retained, and rent has no outflow.

## Matched 28-day scale
| Humans | Trades | Human buy filled/submitted | Human sell filled/offered | Pills bought/requested | Tools bought/requested |
|---:|---:|---|---|---|---|
|100|2821|2294/5461|2110/23934|3/1940|10/380|
|986|12531|18663/57104|18319/227315|3/19558|38/4036|

Both end with 100% human staple availability and no missed NPC ration.
At 986 humans there are 10277 human/human trades, 855 human/NPC,
423 NPC/human, 976 NPC/NPC. Submitted volume includes repeated reorders.
Many sell submissions are unsold; do not infer unique inventory from
cumulative offer volume. Pills produced by humans 5385 units, but human
agents offered none; this is also a test-agent choice/retention problem,
not proof that game production is insufficient.

## Matched seller-policy A/B at 986 humans
| Policy | Trades | Human buy filled/submitted | Human sell filled/offered | Tools bought/requested | Pills bought/requested | Human food ready | Human cash below 800 |
|---|---:|---|---|---|---|---|---:|
|Surplus-first|12531|18663/57104|18319/227315|38/4036|3/19558|986/986|0|
|Demand-first|18686|24358/43962|24192/216194|197/197|3/18231|983/986|2|

Matched horizon of 28 days, weather on, otherwise same server economy.
Human buy-volume execution rose from 32.68% to 55.41%, trades by 49.12%.
Human/human trades rose from 10277 to 16398. Actual tool production
rose from 964 to 1711 human units; pill offers remained zero and
human pill fills remained 3, despite 5394 produced in demand-first case.
Order submissions include repeated demand; 197/197 tools is not
evidence of unrestricted tool availability. Public treasuries hold
320472 versus 422838 minor after the two runs; greater turnover
increases leakage. This supports a market-aware UI and test strategy,
not a blanket claim that automated pricing fixes all balance problems.
A single concurrent run per variant does not establish variance.

## Fiscal experiment — test only
Compare baseline with freight (90% of actually paid freight credited to
seller after successful delivery, commission unchanged) and reduced_leak
(same freight return plus 80% of original commission, rounded down, on
successful local settlement or delivered shipment). Seller is a temporary
proxy for a carrier; NOT a finalized logistics profession. No rebate on
spoiled/pending shipments, no guaranteed buyer or additional grants.
Original orders, fees, prices, dispatch and delivery rules unchanged.
Return at most the corresponding collected charge, debit the same market
treasury, one immutable unique receipt per trade; wallet and treasury
audits include these explicit legs. Duplicate pass/restart must pay zero.
The experiment is restricted to the pre-existing disposable clock
fixture in the ignored integration test; no production code or migration
allows it. Economic output of these candidates is not yet known.

Compare human and NPC liquidity, tool/pill fills, NPC rations, food
availability, price/volume and treasury share after 365 days; report
retained fees and actual returned amounts. Avoid selecting by aggregate
trade count alone. Before deploying a fiscal change, design actual carrier
work and anti-collusion economics, test incentives/fee rounding and
maintain balanced journals. Do not solve shortage by unlimited buyback
or monetary expansion. Further NPC production and seller-policy changes
must be tested independently.
