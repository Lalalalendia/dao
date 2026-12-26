# Fiscal pilot: measured results
Source: PR #16, exact SHA cc40da25483b3a04e2d4a5a0b73981b2f8f610b8,
[run 51960049368](https://github.com/Lalalalendia/dao/actions/runs/51960049368).
All seven scenarios, short matrix and main CI succeeded. Same
365-day horizon, disasters enabled, 14 NPCs, unchanged human baseline policy.
All sums below are in minor units. Issued capital: 150000 or 240000,
excluding unissued starter reserve.

| Humans | Policy | Trades | Human buy filled/submitted | Human wallet | Human escrow | NPC wallet | NPC escrow | Market treasury | Land treasury | Treasury share |
|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
|1|baseline|6378|150/450|544|0|11941|0|134575|2940|91.68%|
|1|freight|7500|174/515|835|0|63833|1707|79845|3780|55.75%|
|1|reduced_leak|8057|215/609|608|0|114648|1804|29160|3780|21.96%|
|10|baseline|8686|1394/1965|8524|0|29905|2276|191855|6440|82.62%|
|10|freight|9910|1713/2367|29870|760|84410|2072|116008|5880|50.79%|
|10|reduced_leak|10507|2185/2848|38585|1160|143568|6075|41352|8260|20.67%|

All six annual jobs: no missed NPC ration. Final human food availability:
1/1 in each solo case, 9/10 in each ten-player case. Final low-cash
human count: solo 1/0/1; ten-player 2/2/2. Human tool purchases:
0/138, 0/158, 0/174, 1/47, 1/52, 2/35 respectively.
Human pill purchases: 10/169, 8/189, 5/218, 94/535, 112/623, 127/620.
NPC tool holders zero in all six final snapshots. Money returned from
settled freight and commission: solo freight 81639/0, reduced 91674/62953;
ten-player freight 109521/0, reduced 120204/90840. All replay, exact-rate,
conservation and immutable receipt checks passed.

## Decision
Fiscal recycling materially preserves circulating capital, but the
seller proxy concentrates returned money in NPC wallets. The reduced
leak scenario leaves the solo player only 608 minor and does not resolve
tools. Do not deploy a blanket rebate or select the policy based solely
on trade count. Keep the fiscal experiment separate from production
rules. Test specialist procurement/production and actual opposing
demand first (ECON-NPC-01). Follow up with a genuine funded logistics
service and incentive/abuse tests before a production fiscal change.
Concurrent single runs differ; baseline variation between PR #15 and
#16 is expected and must be considered. This is not a forecast of real
player behavior.
