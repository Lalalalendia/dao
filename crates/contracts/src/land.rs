use serde::{Deserialize,Serialize};
#[derive(Debug,Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandCommand{pub request_id:String,pub action:LandAction}
#[derive(Debug,Clone,Deserialize)]
#[serde(tag="kind",rename_all="snake_case",deny_unknown_fields)]
pub enum LandAction{Rent{},Emergency{},Renew{lease_id:i64},Return{lease_id:i64}}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct LandReceipt{
    pub request_id:String,pub kind:String,pub lease_id:i64,pub fee_minor:i64,
    pub labor:i32,pub ends_at:i64,pub occurred_at:i64,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct LeaseView{
    pub lease_id:i64,pub kind:String,pub x:i32,pub y:i32,pub starts_at:i64,pub ends_at:i64,
    pub released_at:Option<i64>,pub release_reason:Option<String>,pub plots:i64,pub active:bool,
    pub lost_plantings:i64,pub can_return:bool,pub can_renew:bool,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct LandView{
    pub server_unix_seconds:i64,pub region:String,pub starter_plots:i64,pub active_plots:i64,
    pub free_expansion:i64,pub free_emergency:i64,pub can_rent:bool,pub can_emergency:bool,
    pub leases:Vec<LeaseView>,
}
