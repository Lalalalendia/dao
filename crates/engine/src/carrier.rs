//! Paid expedition of real pending consignments. Not a monetary grant.
pub const MIN_REMAINING:i64=14400;
pub const MAX_SAVED:i64=21600;
pub const MAX_ACTIVE:i64=2;
pub const WAGE_PER_LABOR:i64=50;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Quote{pub arrival_at:i64,pub wage_minor:i64,pub labor:i32}
pub fn quote(quantity:i32,freight:i64,original:i64,at:i64)->Option<Quote>{
    if !(1..=1000).contains(&quantity)||freight<=0||at<0{return None;}
    let remaining=original.checked_sub(at)?;
    if remaining<MIN_REMAINING{return None;}
    let labor=if quantity<=10{1}else if quantity<=40{2}else{3};
    // Keep at least 10% of freight in the treasury and bound wages by
    // real labor, including when a single large shipment is expedited.
    let wage=(freight.checked_mul(9)?/10).min(i64::from(labor)*WAGE_PER_LABOR);
    if wage<=0{return None;}
    Some(Quote{arrival_at:original- (remaining/4).min(MAX_SAVED),wage_minor:wage,labor})
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn boundaries_and_wage(){
        assert_eq!(quote(3,30,21600,0),Some(Quote{arrival_at:16200,wage_minor:27,labor:1}));
        assert_eq!(quote(200,8000,172800,0),Some(Quote{arrival_at:151200,wage_minor:150,labor:3}));
        assert_eq!(quote(11,110,14400,0),Some(Quote{arrival_at:10800,wage_minor:99,labor:2}));
        assert!(quote(1,10,14399,0).is_none());
        assert!(quote(1,0,21600,0).is_none());
        assert!(quote(1,1,21600,0).is_none());
        assert!(quote(0,100,21600,0).is_none());
        assert!(quote(1,i64::MAX,21600,0).is_none());
    }
}
