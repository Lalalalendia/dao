//! Integer money; limits and fees shared by the server and simulation.
use crate::STARTER_ITEMS;

pub const MAX_QUANTITY: i32 = 1_000;
pub const MAX_PRICE_MINOR: i64 = 100_000;
pub const MAX_OPEN_ORDERS: i64 = 32;
pub const ORDER_LIFETIME: i64 = 86_400;
pub const MATCH_LIMIT: usize = 16;
pub const ROUTE_DAILY_CAPACITY: i32 = 200;
pub const FREIGHT_PER_STEP_MINOR: i64 = 10;
pub const SECONDS_PER_STEP: i64 = 21_600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub freight_unit_minor: i64,
    pub travel_seconds: i64,
    pub daily_capacity: i32,
}
fn center(region: &str) -> Option<(i32,i32)> {
    Some(match region {
        "north" => (0,0), "mountains" => (1,0), "plains" => (0,1),
        "spirit_forest" => (0,2), "marsh" => (1,2), "wastes" => (0,3),
        "spirit_valleys" => (1,3), _ => return None,
    })
}
pub fn route(from: &str, to: &str) -> Option<Route> {
    let a=center(from)?; let b=center(to)?;
    let steps=i64::from((a.0-b.0).abs()+(a.1-b.1).abs());
    Some(Route {freight_unit_minor:steps*FREIGHT_PER_STEP_MINOR,
        travel_seconds:steps*SECONDS_PER_STEP,
        daily_capacity:if steps==0 {1_000_000_000} else {ROUTE_DAILY_CAPACITY}})
}
/// Buy limit includes freight. The maker price is still the resting
/// order's limit, expressed in the appropriate delivery basis.
pub fn delivered_cross(bid:i64,ask:i64,freight:i64,buy_is_older:bool)->Option<i64>{
    if freight<0 {return None;}
    cross(bid.checked_sub(freight)?,ask,buy_is_older)
}

pub fn valid_item(code: &str) -> bool {
    STARTER_ITEMS.iter().any(|item| item.code == code)
}

pub fn value(price: i64, quantity: i32) -> Option<i64> {
    if !(1..=MAX_PRICE_MINOR).contains(&price) || !(1..=MAX_QUANTITY).contains(&quantity) {
        return None;
    }
    price.checked_mul(i64::from(quantity))
}

/// Seller pays 5% of gross, rounded upward to the smallest currency unit.
pub fn commission(gross: i64) -> Option<i64> {
    if gross <= 0 {
        return None;
    }
    Some(gross.checked_add(19)? / 20)
}

/// Execution uses the older (resting) order's limit price.
pub fn cross(bid: i64, ask: i64, buy_is_older: bool) -> Option<i64> {
    value(bid, 1)?;
    value(ask, 1)?;
    if bid < ask {
        return None;
    }
    Some(if buy_is_older { bid } else { ask })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_delivery_basis(){
        let r=route("north","spirit_valleys").unwrap();
        assert_eq!((r.freight_unit_minor,r.travel_seconds,r.daily_capacity),(40,86400,200));
        assert_eq!(route("plains","plains").unwrap().travel_seconds,0);
        assert!(route("invalid","plains").is_none());
        assert_eq!(delivered_cross(250,200,10,false),Some(200));
        assert_eq!(delivered_cross(250,200,10,true),Some(240));
        assert_eq!(delivered_cross(209,200,10,true),None);
        assert_eq!(delivered_cross(1,1,10,false),None);
    }
    #[test]
    fn amounts_and_fee() {
        assert_eq!(value(250, 4), Some(1000));
        assert_eq!(commission(1000), Some(50));
        assert_eq!(commission(21), Some(2));
        assert_eq!(commission(1), Some(1));
        assert_eq!(value(i64::MAX, 1), None);
        assert_eq!(value(100, 0), None);
        assert_eq!(value(100, 1001), None);
        assert_eq!(commission(i64::MAX), None);
    }
    #[test]
    fn limit_and_maker_price() {
        assert_eq!(cross(250, 200, false), Some(200));
        assert_eq!(cross(250, 200, true), Some(250));
        assert_eq!(cross(199, 200, true), None);
        assert_eq!(cross(200, 200, true), Some(200));
        assert!(valid_item("rice_seed"));
        assert!(!valid_item("PC"));
    }
}
