use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FarmCommand {
    pub request_id: String,
    pub plot_id: i64,
    pub action: FarmAction,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FarmAction {
    Plant { crop: String },
    Harvest { planting_id: i64 },
    Clear { planting_id: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FarmReceipt {
    pub request_id: String,
    pub plot_id: i64,
    pub planting_id: i64,
    pub kind: String,
    pub crop: String,
    pub item_code: String,
    pub inventory_delta: i32,
    pub occurred_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlantingView {
    pub planting_id: i64,
    pub crop: String,
    pub planted_at: i64,
    pub mature_at: i64,
    pub expires_at: i64,
    pub yield_units: i32,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlotView {
    pub plot_id: i64,
    pub slot: i32,
    pub lease_ends_at: Option<i64>,
    pub planting: Option<PlantingView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StockView {
    pub item_code: String,
    pub quantity: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FarmView {
    pub server_unix_seconds: i64,
    pub labor_used: i32,
    pub labor_limit: i32,
    pub next_labor_reset_at: i64,
    pub plots: Vec<PlotView>,
    /// Only usable, non-expired items. This read does not delete expired lots.
    pub stock: Vec<StockView>,
}
