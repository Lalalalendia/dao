//! Integer weather effects and a reproducible candidate calendar.
pub const DAY:i64=86400;
pub const WEEK:i64=7*DAY;
pub const WARD_SECONDS:i64=7*DAY;
pub const WARD_LABOR:i32=2;
pub const WARD_INPUTS:[(&str,i32);3]=[("wood",2),("ore",1),("tool",1)];

#[derive(Debug,Clone,Copy)]
pub struct Hazard{
    pub code:&'static str,pub days:i64,pub crop_bps:i32,pub capacity_loss:i32,
    pub delay_seconds:i64,pub extraction_blocked:bool,
}
pub const HAZARDS:[Hazard;9]=[
    Hazard{code:"drought",days:3,crop_bps:-3000,capacity_loss:1000,delay_seconds:3600,extraction_blocked:false},
    Hazard{code:"flood",days:2,crop_bps:-4000,capacity_loss:4000,delay_seconds:21600,extraction_blocked:false},
    Hazard{code:"frost",days:3,crop_bps:-3500,capacity_loss:2000,delay_seconds:7200,extraction_blocked:false},
    Hazard{code:"locusts",days:2,crop_bps:-4500,capacity_loss:0,delay_seconds:0,extraction_blocked:false},
    Hazard{code:"disease",days:4,crop_bps:-2500,capacity_loss:0,delay_seconds:0,extraction_blocked:false},
    Hazard{code:"beasts",days:3,crop_bps:-2000,capacity_loss:3000,delay_seconds:10800,extraction_blocked:true},
    Hazard{code:"vein_collapse",days:5,crop_bps:-3500,capacity_loss:2000,delay_seconds:10800,extraction_blocked:true},
    Hazard{code:"spiritual_storm",days:5,crop_bps:-4000,capacity_loss:5000,delay_seconds:43200,extraction_blocked:true},
    Hazard{code:"spiritual_rain",days:2,crop_bps:2000,capacity_loss:0,delay_seconds:0,extraction_blocked:false},
];
#[derive(Debug,Clone,Copy)]
pub struct Scheduled{
    pub part:i32,pub region:Option<&'static str>,pub kind:Hazard,
    pub warning:i64,pub start:i64,pub end:i64,
}
pub fn schedule(cycle:i64,warning:i64)->Vec<Scheduled>{
    let region=crate::REGIONS[(cycle.rem_euclid(7)) as usize];
    let h=HAZARDS[((cycle.div_euclid(7)+cycle).rem_euclid(9)) as usize];
    let start=warning+DAY;
    let mut result=vec![Scheduled{part:0,region:Some(region),kind:h,warning,start,end:start+h.days*DAY}];
    if cycle.rem_euclid(4)==3{
        let h=HAZARDS[if h.code=="flood"{3}else{1}];
        let start=start+DAY;
        result.push(Scheduled{part:1,region:Some(region),kind:h,warning,start,end:start+h.days*DAY});
    }
    if cycle.rem_euclid(26)==25{
        let h=HAZARDS[7];
        result.push(Scheduled{part:2,region:None,kind:h,warning,start,end:start+h.days*DAY});
    }
    result
}
/// Exposure is measured against the crop's normal growth duration, capped
/// at one full exposure per event. Negative effects on protected seconds
/// are halved; a later ward cannot undo previous damage. Sum before caps.
pub fn exposure_bps(effect:i32,seconds:i64,protected:i64,growth:i64)->i64{
    weighted_exposure(effect,seconds,i128::from(protected.clamp(0,seconds.max(0)))*5000,growth)
}
pub fn weighted_exposure(effect:i32,seconds:i64,mitigation_bps_seconds:i128,growth:i64)->i64{
    if seconds<=0||growth<=0{return 0;}
    let total=i128::from(seconds)*10000;
    let weighted=if effect<0{total-mitigation_bps_seconds.clamp(0,total)}else{total};
    (i128::from(effect)*i128::from(seconds.min(growth))*weighted/(total*i128::from(growth))) as i64
}
pub fn adjusted_yield(base:i32,total_bps:i64)->i32{
    (i64::from(base)*(10000+total_bps).clamp(2000,12500)/10000).max(1) as i32
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn combined_and_protected(){
        assert_eq!(exposure_bps(-4000,1800,0,1800),-4000);
        assert_eq!(exposure_bps(-4000,1800,900,1800),-3000);
        assert_eq!(exposure_bps(-4000,900,900,1800),-1000);
        assert_eq!(exposure_bps(-4000,86400,86400,1800),-2000);
        assert_eq!(exposure_bps(-4000,86400,43200,1800),-3000);
        assert_eq!(adjusted_yield(10,-7000),3);
        assert_eq!(adjusted_yield(10,-18000),2);
        assert_eq!(adjusted_yield(10,4000),12);
        assert_eq!(adjusted_yield(6,0),6);
        assert_eq!(exposure_bps(2000,1800,1800,1800),2000);
        assert_eq!(adjusted_yield(10,0),10);
    }
    #[test]fn calendar(){
        let a=schedule(3,100000);
        assert_eq!(a.len(),2);
        assert_eq!(a[0].region,a[1].region);
        assert!(a[1].start<a[0].end);
        let b=schedule(25,100000);
        assert!(b.iter().any(|e|e.region.is_none()));
        assert!(b.iter().all(|e|e.warning<e.start&&e.start<e.end));
        let covered=(0..63).flat_map(|i|schedule(i,100000)).map(|e|e.kind.code).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(covered.len(),HAZARDS.len());
    }
}
