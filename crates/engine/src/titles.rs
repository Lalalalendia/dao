//! Bounded title bonuses. Unlock thresholds live in the migration catalog.
pub const SLOT_COUNT:i32=3;
pub const SWITCH_SECONDS:i64=21600;
pub const RANK_DAY_CAP:i64=50;

pub fn farmer_yield(base:i32,tier:i32)->i32{
    base+base*tier.clamp(0,3)/10
}
pub fn seed_shelf(base:i64,tier:i32)->i64{
    base+30*86400*i64::from(tier.clamp(0,3))
}
/// No free production. Bonus applies only to the primary profession.
pub fn artisan_discount(tier:i32)->i32{
    [0,20,35,50][tier.clamp(0,3) as usize]
}
pub fn artisan_labor(labor:i32,runs:i32,tier:i32,primary:bool)->i32{
    if primary{((labor*(100-artisan_discount(tier))+99)/100).max(runs)}else{labor}
}
pub fn ward_strength(tier:i32)->i32{
    5000+1000*tier.clamp(0,3)
}
pub fn accelerated_xp(base:i32,tier:i32,accelerated:bool,remaining:i32)->i32{
    if accelerated{(base+tier.clamp(0,3)).min(remaining)}else{base}
}
pub fn rank_score(stage:i32,earned_tiers:i64,productive_days:i64)->i64{
    100*i64::from(stage.clamp(0,5))+10*earned_tiers.clamp(0,15)+productive_days.clamp(0,RANK_DAY_CAP)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn bounded_bonuses(){
        assert_eq!(farmer_yield(10,1),11);
        assert_eq!(farmer_yield(10,3),13);
        assert_eq!(seed_shelf(180*86400,3),270*86400);
        assert_eq!(artisan_labor(6,3,3,true),3);
        assert_eq!(artisan_labor(10,3,3,false),10);
        assert_eq!(artisan_labor(2,1,3,true),1);
        assert_eq!(artisan_labor(6,3,1,true),5);
        assert_eq!(artisan_labor(6,3,2,true),4);
        for tier in 0..=3{
            assert!(artisan_labor(6,3,tier,true)<=artisan_labor(2,1,tier,true)*3);
            assert!(artisan_labor(6,3,tier,true)<=artisan_labor(4,2,tier,true)+artisan_labor(2,1,tier,true));
        }
        assert_eq!(ward_strength(3),8000);
        assert_eq!(accelerated_xp(3,3,true,1),1);
        assert_eq!(accelerated_xp(1,3,false,8),1);
        assert_eq!(rank_score(5,15,1000),700);
    }
}
