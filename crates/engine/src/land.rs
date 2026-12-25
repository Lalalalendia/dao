//! Finite land rights; terms and rent are initial balance candidates.
pub const DAY:i64=86400;
pub const EXPANSION_TERM:i64=14*DAY;
pub const EMERGENCY_TERM:i64=7*DAY;
pub const RENEW_WINDOW:i64=2*DAY;
pub const RENT_MINOR:i64=140;
pub const SETUP_LABOR:i32=2;
pub const EMERGENCY_LABOR:i32=1;
pub const SETUP_INPUTS:[(&str,i32);3]=[("wood",2),("ore",1),("tool",1)];
pub const EXPANSION_PLOTS:i32=4;
pub const EMERGENCY_PLOTS:i32=1;
pub fn active(ends:i64,at:i64)->bool{at<ends}
pub fn renew_at(ends:i64,at:i64)->bool{active(ends,at)&&ends-at<=RENEW_WINDOW}
pub fn can_plant(maturity:i64,lease_ends:Option<i64>)->bool{lease_ends.is_none_or(|end|maturity<end)}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn boundaries(){
        assert!(!active(100,100));
        assert!(active(100,99));
        assert!(renew_at(3*DAY,DAY));
        assert!(!renew_at(3*DAY,DAY-1));
        assert!(!renew_at(100,100));
        assert!(!can_plant(100,Some(100)));
        assert!(can_plant(99,Some(100)));
        assert!(can_plant(i64::MAX,None));
        assert_eq!(RENT_MINOR,14*4*5/2);
    }
}
