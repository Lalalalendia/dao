//! Fixed useful work, not discretionary cash transfers.
pub const WARD_SECONDS:i64=604800;
pub const WARD_MITIGATION_BPS:i32=5000;
pub const MIN_WARD_MEMBERS:i64=2;
pub const PAY_PER_LABOR:i64=25;
pub const RANK_LABOR_CAP:i64=50;
#[derive(Clone,Copy,Debug)]
pub struct Work{
    pub labor:i32,
    pub inputs:&'static [(&'static str,i32)],
}
impl Work{
    pub fn wage(self)->i64{i64::from(self.labor)*PAY_PER_LABOR}
    pub fn units(self)->i32{self.inputs.iter().map(|(_,n)|*n).sum()}
}
pub const WARD:Work=Work{labor:4,inputs:&[("wood",6),("ore",3),("tool",2)]};
pub const REPAIR:Work=Work{labor:3,inputs:&[("wood",4),("ore",2),("tool",1)]};
pub fn score(labor:i64)->i64{labor.clamp(0,RANK_LABOR_CAP)}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn fixed_cost(){
        assert_eq!((WARD.wage(),WARD.units()),(100,11));
        assert_eq!((REPAIR.wage(),REPAIR.units()),(75,7));
        assert_eq!(score(1000),50);
        assert_eq!(score(-1),0);
    }
}
