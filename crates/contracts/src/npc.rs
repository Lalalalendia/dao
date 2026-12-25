use serde::Serialize;

#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct NpcView {
    pub slot:i32,
    pub region:String,
    pub role:String,
    pub primary_crop:String,
    pub turns:i64,
    pub next_due:i64,
    pub last_turn_at:Option<i64>,
    pub missed_rations:i64,
    pub resource_remaining:i32,
}
