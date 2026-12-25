//! Voluntary progression and shared profession recipe policy.
use crate::npc::{recipe,Recipe};
pub const THRESHOLDS:[i32;6]=[0,8,25,60,120,200];
pub const DAILY_TRAINING:i32=2;
pub const PROFESSIONS:[&str;5]=["farmer","miner","woodcutter","alchemist","artificer"];
pub const DEPOSIT:i32=7200;

pub fn next_threshold(stage:i32)->Option<i32>{
    if stage<0{return None;}
    THRESHOLDS.get(stage as usize+1).copied()
}
pub fn training_gain(stage:i32,xp:i32,accelerated:bool)->Option<i32>{
    let next=next_threshold(stage)?;
    if xp<THRESHOLDS[stage as usize]||xp>=next{return None;}
    Some((next-xp).min(if accelerated{3}else{1}))
}
pub fn valid_profession(p:&str)->bool{PROFESSIONS.contains(&p)}
/// Full farming remains available even without a profession. Farming
/// specialists receive an experimental 20% integer yield bonus at planting.
pub fn crop_yield(base:i32,primary:Option<&str>)->i32{
    if primary==Some("farmer"){base+base/5}else{base}
}
/// A secondary recipe is three full runs for ten labor instead of six:
/// precisely 60% of primary output per labor, without fractional items.
pub fn production(primary:Option<&str>,stage:i32,role:&str,runs:i32)->Option<(Recipe,i32)>{
    let r=recipe(role)?;
    let labor=if primary==Some(role)&&(1..=3).contains(&runs){r.labor*runs}
      else if primary!=Some(role)&&primary.is_some_and(valid_profession)&&stage>=1&&runs==3{10}
      else{return None;};
    Some((r,labor))
}
pub fn breakthrough_cost(stage:i32)->Option<(i32,i32)>{
    next_threshold(stage)?;
    Some((stage+2,if stage==0{0}else{1}))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn thresholds_and_costs(){
        assert_eq!(next_threshold(0),Some(8));
        assert_eq!(next_threshold(4),Some(200));
        assert_eq!(next_threshold(5),None);
        assert_eq!(training_gain(0,7,true),Some(1));
        assert_eq!(training_gain(0,8,true),None);
        assert_eq!(training_gain(1,7,false),None);
        assert_eq!(training_gain(5,200,false),None);
        assert_eq!(breakthrough_cost(0),Some((2,0)));
        assert_eq!(breakthrough_cost(4),Some((6,1)));
    }
    #[test]fn skill_efficiency(){
        assert_eq!(production(Some("miner"),0,"miner",3).unwrap().1,6);
        assert_eq!(production(Some("farmer"),1,"miner",3).unwrap().1,10);
        assert!(production(Some("farmer"),0,"miner",3).is_none());
        assert!(production(None,1,"miner",3).is_none());
        assert!(production(Some("farmer"),1,"miner",1).is_none());
        assert!(production(Some("miner"),0,"miner",i32::MAX).is_none());
        assert_eq!(crop_yield(10,Some("farmer")),12);
        assert_eq!(crop_yield(6,Some("miner")),6);
    }
}
