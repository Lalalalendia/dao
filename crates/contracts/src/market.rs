use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketCommand {
    pub request_id: String,
    pub action: MarketAction,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MarketAction {
    Buy { item_code: String, quantity: i32, limit_minor: i64 },
    Sell { batch_id: i64, quantity: i32, limit_minor: i64 },
    Cancel { order_id: i64 },
    Match { order_id: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarketReceipt {
    pub request_id: String,
    pub order_id: i64,
    pub action: String,
    pub trades: i32,
    pub filled_units: i32,
    pub occurred_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrderView {
    pub order_id: i64,
    pub side: String,
    pub item_code: String,
    pub region: String,
    pub limit_minor: i64,
    pub remaining: i32,
    pub expires_at: i64,
    pub mine: bool,
    pub worldwide: bool,
    pub effective_limit_minor: i64,
    pub freight_unit_minor: i64,
    pub travel_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarketView {
    pub server_unix_seconds: i64,
    pub region: String,
    pub available_minor: i64,
    pub reserved_minor: i64,
    pub bids: Vec<OrderView>,
    pub asks: Vec<OrderView>,
    pub own_open: Vec<OrderView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TradeView {
    pub trade_id: i64,
    pub item_code: String,
    pub quantity: i32,
    pub price_minor: i64,
    pub commission_minor: i64,
    pub freight_minor: i64,
    pub seller_region: String,
    pub buyer_region: String,
    pub arrival_at: i64,
    pub side: String,
    pub occurred_at: i64,
}

#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct ShipmentView {
    pub trade_id:i64,
    pub item_code:String,
    pub from_region:String,
    pub to_region:String,
    pub quantity:i32,
    pub arrival_at:i64,
    pub status:String,
}

#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct ItemOverview {
    pub item_code:String,
    pub stock_units:i64,
    pub bid_units:i64,
    pub best_bid_minor:Option<i64>,
    pub ask_units:i64,
    pub best_ask_minor:Option<i64>,
}

#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct MarketOverview {
    pub server_unix_seconds:i64,
    pub region:String,
    pub items:Vec<ItemOverview>,
}

/// Consistent first-page market screen.
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct MarketRefresh {
    pub book:MarketView,
    pub warehouse:crate::inventory::InventoryView,
    pub overview:MarketOverview,
    pub trades:Vec<TradeView>,
    pub delivery:Vec<ShipmentView>,
}
