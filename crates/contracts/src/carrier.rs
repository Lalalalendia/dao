use serde::{Deserialize,Serialize};
#[derive(Debug,Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CarrierCommand{pub request_id:String,pub trade_id:i64}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct CarrierReceipt{
    pub request_id:String,pub trade_id:i64,pub claimed_at:i64,pub original_arrival_at:i64,
    pub arrival_at:i64,pub wage_minor:i64,pub labor:i32,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct CarrierOffer{
    pub trade_id:i64,pub item_code:String,pub quantity:i32,pub from_region:String,pub to_region:String,
    pub original_arrival_at:i64,pub arrival_at:i64,pub wage_minor:i64,pub labor:i32,pub claim_until:i64,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct CarrierJob{
    pub trade_id:i64,pub item_code:String,pub quantity:i32,pub to_region:String,
    pub claimed_at:i64,pub original_arrival_at:i64,pub arrival_at:i64,pub wage_minor:i64,pub labor:i32,
    pub status:String,pub settled_at:Option<i64>,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct CarrierView{
    pub server_unix_seconds:i64,pub region:String,pub labor_remaining:i32,
    pub active:i64,pub active_limit:i64,pub earned_minor:i64,pub offers:Vec<CarrierOffer>,pub jobs:Vec<CarrierJob>,
}
