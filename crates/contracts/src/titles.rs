use serde::{Deserialize,Serialize};
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct EarnedTitle{
    pub code:String,pub name:String,pub tier:i32,pub progress:i64,pub next_threshold:Option<i64>,
    pub earned_at:i64,pub bonus:String,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct TitleSlot{pub slot:i32,pub code:Option<String>,pub switch_at:i64}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct TitleView{
    pub server_unix_seconds:i64,pub earned:Vec<EarnedTitle>,pub slots:Vec<TitleSlot>,
    pub hidden_count:i32,pub score:i64,
}
#[derive(Debug,Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquipTitle{pub request_id:String,pub slot:i32,pub code:Option<String>}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct EquipReceipt{pub request_id:String,pub slot:i32,pub code:Option<String>,pub switch_at:i64}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct RankEntry{
    pub position:i64,pub character_id:i64,pub region:String,pub profession:Option<String>,
    pub stage:i32,pub earned_tiers:i64,pub productive_days:i64,pub score:i64,
}
