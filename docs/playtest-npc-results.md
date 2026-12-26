# NPC policy: first combined experiment
Source: PR #17 SHA 42bb4d6c6c1cca6381bd029c10d7788468bfb7f4,
[run 51979552201](https://github.com/Lalalalendia/dao/actions/runs/51979552201).
Six dedicated and six short economic scenarios passed accounting; main
CI failed the new optional-cadence audit (cast of human request key
segment "buy"). The combined production candidate is rejected on
economic evidence, independent of the SQL test defect.

Annual, weather on, baseline human strategy; money in minor units.

| Humans | Policy | Fiscal | Trades | Human buy filled/submitted | Human sell filled/offered | Tools bought | Pills bought | Human wallet sum | NPC missed rations | Treasury share |
|---:|---|---|---:|---|---|---:|---:|---:|---:|---:|
|1|old|baseline|6378|150/450|75/3960|0|10|544|0|91.68%|
|1|combined|baseline|5934|20/20|2/4095|1|9|126|0|91.95%|
|1|old|reduced_leak|8057|215/609|87/3903|0|5|608|0|21.96%|
|1|combined|reduced_leak|9334|20/20|2/4095|1|9|0|0|24.11%|
|10|old|baseline|8686|1394/1965|574/35618|1|94|8524|0|82.62%|
|10|combined|baseline|6357|501/639|101/34941|2|59|7602|234|61.35%|
|10|old|reduced_leak|10507|2185/2848|995/35458|2|127|38585|0|20.67%|
|10|combined|reduced_leak|8568|499/656|87/34713|2|51|7426|0|15.05%|

Old rows from PR #16 fiscal run 51960049368. Combined rows from final
checkpoint logs. A 100% fill ratio (20/20) after cash starvation is not
a market improvement compared to 150/450. Actual player sales fell
97.3% in solo and 82.4% in ten-player baseline fiscal tests.
Solo combined reduced-leak NPC deposits remaining 236 of 2160;
much faster extraction than old policy's 1928, further risk.
986-human demand-first 28-day run: 17973 trades, human buy
23994/43449, tool 197/197, pill 13/18116, human sells 23289/215235,
985/986 humans food-ready, 5 low-cash humans, zero missed NPC rations.
Human pill output 5402 but zero human offers; behavior is still a factor.

## Decision and next comparison
Restore original NPC behavior as server default. Preserve experiments
behind explicit build feature with disposable database checks. Isolate
offers ranking, production priority and procurement; also test supply
(offers plus production, without procurement restrictions). Re-run
matched baseline with same harness. Do not adopt a policy just because
it improves aggregate trade count or the ratio of filled demand.
Measure player sales/available cash, food, real tool and pill units,
remaining deposits, fees and spoiled quantities. One run per policy
is screening, not proof of statistical significance. Fiscal rebate
experiments remain separate. Next economic design should give humans
a real paid logistics role funded by actual delivery charges rather
than an unconditional buyer or artificial starter grants.
