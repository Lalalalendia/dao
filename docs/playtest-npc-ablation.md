# NPC ablation: measured decision
PR #17, SHA 304f9787d12adc8b77414587068ff586c9da9069,
[run 51989654108](https://github.com/Lalalalendia/dao/actions/runs/51989654108).
All nine NPC, six short and seven fiscal scenarios and standard CI passed.
Merged main 00c0d7c4b5b709f69879f2246069a59e7f9cd6ee with original
production NPC policy. No alternative adopted.

All annual scenarios: 365 days, weather on, baseline fees, baseline
human strategy, 14 NPCs. Wallet sum in minor units.
| Humans | Policy | Human buy filled/submitted | Human sell filled/offered | Tools bought | Pills bought | Human wallet sum | NPC missed rations | Human food ready | Treasury share |
|---:|---|---|---|---:|---:|---:|---:|---:|---:|
|1|baseline|150/450|75/3960|0|10|544|0|1|91.68%|
|1|offers|116/218|80/3917|1|15|17|8|1|92.04%|
|1|production|67/159|41/4020|0|15|517|0|1|83.02%|
|1|procurement|55/109|8/4046|1|3|121|5|1|69.59%|
|1|supply|89/124|58/4002|1|24|75|0|0|92.00%|
|10|baseline|1359/1833|548/36154|2|82|7371|0|10|78.39%|
|10|procurement|1340/1664|697/35261|2|97|35599|0|9|68.86%|
|10|supply|835/1081|333/35096|2|88|7893|0|10|87.16%|

Procurement alone improves ten-player wallet and sales but harms solo
income, and supply accelerates depletion (NPC reserves remaining 1134
solo / 900 ten, vs baseline 2026 / 1970). No broad policy improvement
justifies adoption. Single matched runs, not a statistically replicated
comparison. Preserve baseline. Next: paid expedited freight work for
human players from actual already collected freight, with exact
labor/escrow/settlement accounting; no direct rebates to sellers.
