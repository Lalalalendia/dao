use serde::{Deserialize,Serialize};
#[derive(Debug,Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CultCommand{pub request_id:String,pub action:CultAction}
#[derive(Debug,Clone,Deserialize)]
#[serde(tag="kind",rename_all="snake_case",deny_unknown_fields)]
pub enum CultAction{
    Choose{profession:String},
    Train{accelerated:bool},
    Breakthrough,
    Produce{profession:String,runs:i32},
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct CultReceipt{
    pub request_id:String,pub action:String,pub profession:Option<String>,
    pub stage:i32,pub xp:i32,pub labor:i32,pub output_item:Option<String>,
    pub output_units:i32,pub occurred_at:i64,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct CultView{
    pub region:String,pub profession:Option<String>,pub stage:i32,pub xp:i32,
    pub next_threshold:Option<i32>,pub training_used:i32,pub training_limit:i32,
    pub labor_used:i32,pub labor_limit:i32,pub ore_remaining:i32,pub wood_remaining:i32,
    pub artisan_tier:i32,pub cultivator_tier:i32,
}
