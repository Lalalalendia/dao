# Research provenance

Historical TOR ECON-SIM v1–v9 and HTML prototype v0.1 predate DAO. Their original archives are retained outside Git; do not copy all daily CSV files into repository history. They contain simulated agents, not real player telemetry. The archive data and original HTML are **not embedded in this foundation commit**. The manifest identifies verified local originals for later import/release storage.

## Reference v9
388 annual runs, 141620 model days, 15431095 spot executions. Seven exchange tests; cash residual within 5.27e-9; commodity/cache residual within 1.04e-10. One simulated player: 14 producers + budget guard 61.5% annual buy fulfillment / 70.7% last month; seven warehouse traders 4.6% / 0% in baseline. 14 NPCs and 100 stones each are working candidates, not an optimum. NPC count also changed world capital. No real human playtest, permanent escrow book, dynamic NPC transition or server capacity test.

## Reference prototype
4 crops, 13 commodities, 7 regions, 14 NPCs, 100 stones, four plots, 17 initial seeds. Growth 30 min / 2 h / 4 h / 8 h; base yield 10/6/8/8. Uncollected mature crop spoils after 24 h. Seed recipe 5 crop units -> 4 seeds. Inventory expiry: rice 14 d, herb 3 d, wheat 21 d, bamboo 10 d, seeds 180 d, pills 45 d. 5% sales fee. NPC actions every 6 game hours. Cross-profession farming efficiency 60%; prototype uses double ingredients for off-profession crafting. Current Rust foundation copies starter inventory and crop time rules, not the complete economy.

Rechecked original JS engine: 11 unit tests and 9 annual stress runs passed (3285 days); all nine reached maximum stage, annual spoilage 17242–18000. Previous browser test used injected markup because local URL navigation was blocked. Real localStorage persistence was not independently verified. These are prototype results, not tests of the new Rust server.
