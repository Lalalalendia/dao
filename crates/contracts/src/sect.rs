use serde::{Deserialize,Serialize};
#[derive(Debug,Clone,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectCommand{pub request_id:String,pub action:SectAction}
#[derive(Debug,Clone,Deserialize)]
#[serde(tag="kind",rename_all="snake_case",deny_unknown_fields)]
pub enum SectAction{
    Create{name:String},Join{sect_id:i64},Leave{},TransferLeader{character_id:i64},
    DonateMoney{amount_minor:i64},DonateGoods{batch_id:i64,quantity:i32},
    ClaimRation{batch_id:i64,quantity:i32},DiscardExpired{},
    BuildWard{},RepairRoute{event_id:i64},
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct SectReceipt{
    pub request_id:String,pub kind:String,pub sect_id:i64,pub money_minor:i64,
    pub units:i32,pub shared_batch_id:Option<i64>,pub personal_batch_id:Option<i64>,pub occurred_at:i64,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct SectSummary{
    pub sect_id:i64,pub name:String,pub region:String,pub members:i64,pub dormant:bool,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct SectMember{pub character_id:i64,pub leader:bool}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct SectBatch{pub batch_id:i64,pub item_code:String,pub quantity:i32,
    pub created_at:i64,pub expires_at:Option<i64>,pub expired:bool}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct SectHome{
    pub summary:SectSummary,pub treasury_minor:i64,pub leader:bool,pub members:Vec<SectMember>,
    pub batches:Vec<SectBatch>,pub stock_units:i64,
    pub projects:ProjectView,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct SectView{
    pub server_unix_seconds:i64,pub region:String,pub rejoin_at:i64,
    pub donation_remaining_minor:i64,pub ration_remaining:i32,pub home:Option<SectHome>,
}

#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct RepairTarget{pub event_id:i64,pub kind:String,pub ends_at:i64}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct ProjectView{
    pub ward_until:Option<i64>,pub ward_possible:bool,pub repairable:Vec<RepairTarget>,
    pub completed:i64,pub score:i64,
}
#[derive(Debug,Clone,PartialEq,Eq,Serialize)]
pub struct SectRank{
    pub position:i64,pub sect_id:i64,pub name:String,pub region:String,
    pub completed:i64,pub score:i64,
}
