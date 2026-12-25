//! Initial community limits; balance is deliberately provisional.
pub const MAX_MEMBERS:i64=20;
pub const FOUNDING_MINOR:i64=1000;
pub const TREASURY_CAP:i64=12000;
pub const DONATION_DAY_CAP:i64=500;
pub const WAREHOUSE_CAP:i64=200;
pub const LOT_CAP:i64=100;
pub const RATION_DAY_CAP:i32=3;
pub const REJOIN_SECONDS:i64=86400;
pub const DISCARD_LIMIT:i64=32;
pub fn valid_name(name:&str)->bool{
    name==name.trim() && (3..=40).contains(&name.chars().count()) &&
    name.len()<=160 && name.chars().all(|c|c.is_alphanumeric()||c==' '||c=='-') &&
    name.chars().any(|c|c.is_alphanumeric())
}
pub fn ration_item(code:&str)->bool{matches!(code,"rice"|"wheat")}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn bounds(){
        assert!(valid_name("Облачная долина"));
        for name in ["","  Dao","Dao ","<script>","a\nb","---","ab"]{assert!(!valid_name(name));}
        assert!(!valid_name(&"a".repeat(41)));
        assert!(ration_item("rice")&&ration_item("wheat")&&!ration_item("pill"));
        assert!(FOUNDING_MINOR<=TREASURY_CAP&&DONATION_DAY_CAP<TREASURY_CAP);
    }
}
