use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryCommand {
    pub request_id: String,
    pub action: InventoryAction,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InventoryAction {
    MakeSeeds { crop: String, runs: i32 },
    DiscardExpired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InventoryReceipt {
    pub request_id: String,
    pub kind: String,
    pub crop: Option<String>,
    pub runs: i32,
    pub input_units: i32,
    pub output_units: i32,
    pub discarded_batches: i32,
    pub discarded_units: i64,
    pub output_batch_id: Option<i64>,
    pub occurred_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchView {
    pub batch_id: i64,
    pub item_code: String,
    pub quantity: i32,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub origin: String,
    pub expired: bool,
    pub reserved_units: i32,
    pub available_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemBalance {
    pub item_code: String,
    pub usable_units: i64,
    pub expired_units: i64,
    pub reserved_units: i64,
    pub transit_units: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InventoryView {
    pub server_unix_seconds: i64,
    pub labor_used: i32,
    pub labor_limit: i32,
    pub stock: Vec<ItemBalance>,
    pub batches: Vec<BatchView>,
    pub next_after_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MovementView {
    pub movement_id: i64,
    pub batch_id: i64,
    pub item_code: String,
    pub delta: i32,
    pub kind: String,
    pub operation_id: String,
    pub occurred_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MovementPage {
    pub movements: Vec<MovementView>,
    pub next_after_id: Option<i64>,
}
