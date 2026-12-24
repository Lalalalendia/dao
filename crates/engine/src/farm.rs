use crate::{CropSpec, CropState, CROPS};

pub const DAILY_LABOR: i32 = 12;
pub const ACTION_LABOR: i32 = 1;
pub const DAY_SECONDS: i64 = 86_400;

pub fn crop(code: &str) -> Option<CropSpec> {
    CROPS.iter().copied().find(|c| c.code == code)
}

pub fn day_number(now: i64) -> i64 {
    now.div_euclid(DAY_SECONDS)
}

pub fn valid_request_id(id: &str) -> bool {
    (16..=64).contains(&id.len())
        && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Both freshly scheduled and persisted plantings use these same boundaries.
pub fn state_at(planted_at: i64, mature_at: i64, expires_at: i64, now: i64) -> CropState {
    if now < planted_at {
        CropState::NotStarted
    } else if now < mature_at {
        CropState::Growing
    } else if now < expires_at {
        CropState::Ready
    } else {
        CropState::Spoiled
    }
}

pub fn state_name(state: CropState) -> &'static str {
    match state {
        CropState::NotStarted => "not_started",
        CropState::Growing => "growing",
        CropState::Ready => "ready",
        CropState::Spoiled => "spoiled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labor_day_is_utc() {
        assert_eq!(day_number(86_399), 0);
        assert_eq!(day_number(86_400), 1);
        assert_eq!(day_number(172_799), 1);
        assert_eq!(day_number(172_800), 2);
    }

    #[test]
    fn request_and_crop_validation() {
        assert!(valid_request_id("unique-action-0001"));
        assert!(!valid_request_id("short"));
        assert!(!valid_request_id("a b c d e f g h i j"));
        assert!(!valid_request_id(&"x".repeat(65)));
        assert_eq!(crop("rice"), Some(CROPS[0]));
        assert!(crop("rice_seed").is_none());
    }
}
