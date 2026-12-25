use serde::{Deserialize,Serialize};
#[derive(Debug,Clone,Serialize)]
pub struct EventView{
    pub event_id:i64,pub region:Option<String>,pub kind:String,
    pub warning_at:i64,pub starts_at:i64,pub ends_at:i64,
    pub crop_bps:i32,pub capacity_loss_bps:i32,pub delay_seconds:i64,pub extraction_blocked:bool,
    pub status:String,
}
#[derive(Debug,Clone,Serialize)]
pub struct WeatherView{
    pub server_unix_seconds:i64,pub events:Vec<EventView>,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct WardView{
    pub region:String,pub server_unix_seconds:i64,pub protected_until:Option<i64>,
    pub current_mitigation_bps:Option<i32>,pub next_mitigation_bps:i32,
}
#[derive(Debug,Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WardCommand{pub request_id:String}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct WardReceipt{pub request_id:String,pub starts_at:i64,pub ends_at:i64}
