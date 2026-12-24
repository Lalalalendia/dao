//! Initial physical map. All coordinates and classifications are deterministic.
pub const MAP_SIZE: i32 = 100;
pub const MAX_WINDOW: i32 = 20;

pub fn valid_window(x: i32, y: i32, width: i32, height: i32) -> bool {
    x >= 0
        && y >= 0
        && (1..=MAX_WINDOW).contains(&width)
        && (1..=MAX_WINDOW).contains(&height)
        && x <= MAP_SIZE - width
        && y <= MAP_SIZE - height
}

pub fn tile_spec(x: i32, y: i32) -> Option<(&'static str, &'static str)> {
    if !valid_window(x, y, 1, 1) {
        return None;
    }
    let region = match (y, x < 50) {
        (0..=24, true) => "north",
        (0..=24, false) => "mountains",
        (25..=49, _) => "plains",
        (50..=74, true) => "spirit_forest",
        (50..=74, false) => "marsh",
        (_, true) => "wastes",
        (_, false) => "spirit_valleys",
    };
    let kind = match x % 10 {
        0..=5 => "starter",
        6..=7 => "expansion",
        8 => "emergency",
        _ => "road",
    };
    Some((region, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn bounded_windows() {
        assert!(valid_window(80, 80, 20, 20));
        assert!(!valid_window(81, 80, 20, 20));
        assert!(!valid_window(i32::MAX, 0, 20, 20));
        assert!(!valid_window(0, 0, 21, 20));
        assert!(!valid_window(0, 0, 0, 20));
        assert!(!valid_window(-1, 0, 1, 1));
    }

    #[test]
    fn finite_world_and_starter_capacity() {
        let mut regions = BTreeMap::new();
        let mut kinds = BTreeMap::new();
        let mut plains_starter = 0;
        for y in 0..MAP_SIZE {
            for x in 0..MAP_SIZE {
                let (region, kind) = tile_spec(x, y).unwrap();
                *regions.entry(region).or_insert(0) += 1;
                *kinds.entry(kind).or_insert(0) += 1;
                if region == "plains" && kind == "starter" {
                    plains_starter += 1;
                }
            }
        }
        assert_eq!(regions.len(), 7);
        assert_eq!(regions.values().sum::<i32>(), 10_000);
        assert_eq!(kinds["starter"], 6_000);
        assert_eq!(kinds["expansion"], 2_000);
        assert_eq!(kinds["emergency"], 1_000);
        assert_eq!(kinds["road"], 1_000);
        assert_eq!(plains_starter, 1_500);
        assert!(i64::from(plains_starter) >= crate::STARTER_RESERVE_MINOR / crate::STARTER_BALANCE_MINOR);
    }
}
