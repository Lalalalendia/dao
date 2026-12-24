//! Integer money; limits and fees shared by the server and simulation.
use crate::STARTER_ITEMS;

pub const MAX_QUANTITY: i32 = 1_000;
pub const MAX_PRICE_MINOR: i64 = 100_000;
pub const MAX_OPEN_ORDERS: i64 = 32;
pub const ORDER_LIFETIME: i64 = 86_400;
pub const MATCH_LIMIT: usize = 16;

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
