use serde::Serialize;

pub mod world;
pub mod farm;
pub mod inventory;
pub mod market;
pub mod npc;
pub mod cultivation;
pub mod disaster;
pub mod titles;
pub mod sect;
pub mod projects;
pub mod land;
pub mod carrier;

pub const STARTER_BALANCE_MINOR: i64 = 10_000;
pub const STARTER_PLOTS: i32 = 4;
pub const STARTER_RESERVE_MINOR: i64 = 10_000_000;
pub const DEFAULT_REGION: &str = "plains";
pub const NPC_TARGET: u32 = 14;
pub const UNHARVESTED_GRACE_SECONDS: i64 = 86_400;
pub const REGIONS: [&str; 7] = [
    "plains", "spirit_forest", "mountains", "marsh",
    "wastes", "north", "spirit_valleys",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CropSpec {
    pub code: &'static str,
    pub seed_code: &'static str,
    pub growth_seconds: i64,
    pub base_yield: i32,
    pub shelf_seconds: i64,
}

pub const CROPS: [CropSpec; 4] = [
    CropSpec { code: "rice", seed_code: "rice_seed", growth_seconds: 1800, base_yield: 10, shelf_seconds: 1_209_600 },
    CropSpec { code: "herb", seed_code: "herb_seed", growth_seconds: 7200, base_yield: 6, shelf_seconds: 259_200 },
    CropSpec { code: "wheat", seed_code: "wheat_seed", growth_seconds: 14400, base_yield: 8, shelf_seconds: 1_814_400 },
    CropSpec { code: "bamboo", seed_code: "bamboo_seed", growth_seconds: 28800, base_yield: 8, shelf_seconds: 864_000 },
];

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ItemGrant {
    pub code: &'static str,
    pub quantity: i32,
    /// Zero = non-perishable.
    pub shelf_seconds: i64,
}

pub const STARTER_ITEMS: [ItemGrant; 12] = [
    ItemGrant { code: "rice", quantity: 8, shelf_seconds: CROPS[0].shelf_seconds },
    ItemGrant { code: "herb", quantity: 3, shelf_seconds: CROPS[1].shelf_seconds },
    ItemGrant { code: "wheat", quantity: 5, shelf_seconds: CROPS[2].shelf_seconds },
    ItemGrant { code: "bamboo", quantity: 2, shelf_seconds: CROPS[3].shelf_seconds },
    ItemGrant { code: "rice_seed", quantity: 6, shelf_seconds: inventory::SEED_SHELF_SECONDS },
    ItemGrant { code: "herb_seed", quantity: 4, shelf_seconds: inventory::SEED_SHELF_SECONDS },
    ItemGrant { code: "wheat_seed", quantity: 4, shelf_seconds: inventory::SEED_SHELF_SECONDS },
    ItemGrant { code: "bamboo_seed", quantity: 3, shelf_seconds: inventory::SEED_SHELF_SECONDS },
    ItemGrant { code: "ore", quantity: 2, shelf_seconds: 0 },
    ItemGrant { code: "wood", quantity: 3, shelf_seconds: 0 },
    ItemGrant { code: "pill", quantity: 1, shelf_seconds: 3_888_000 },
    ItemGrant { code: "tool", quantity: 1, shelf_seconds: 0 },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropState {
    NotStarted,
    Growing,
    Ready,
    Spoiled,
}

/// Only timestamp math. No background tick, OS clock or database dependency.
#[derive(Debug, Clone, Copy)]
pub struct Planting {
    planted_at: i64,
    mature_at: i64,
    expires_at: i64,
}

impl Planting {
    pub fn new(crop: CropSpec, planted_at: i64) -> Option<Self> {
        if planted_at < 0 || crop.growth_seconds <= 0 {
            return None;
        }
        let mature_at = planted_at.checked_add(crop.growth_seconds)?;
        let expires_at = mature_at.checked_add(UNHARVESTED_GRACE_SECONDS)?;
        Some(Self { planted_at, mature_at, expires_at })
    }

    pub fn state_at(self, now: i64) -> CropState {
        farm::state_at(self.planted_at, self.mature_at, self.expires_at, now)
    }

    pub fn mature_at(self) -> i64 {
        self.mature_at
    }

    pub fn expires_at(self) -> i64 {
        self.expires_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_for_all_crops() {
        for crop in CROPS {
            let p = Planting::new(crop, 100).unwrap();
            assert_eq!(p.state_at(99), CropState::NotStarted);
            assert_eq!(p.state_at(100), CropState::Growing);
            assert_eq!(p.state_at(p.mature_at() - 1), CropState::Growing);
            assert_eq!(p.state_at(p.mature_at()), CropState::Ready);
            assert_eq!(p.state_at(p.expires_at() - 1), CropState::Ready);
            assert_eq!(p.state_at(p.expires_at()), CropState::Spoiled);
        }
    }

    #[test]
    fn overflow_and_negative_time_rejected() {
        assert!(Planting::new(CROPS[0], i64::MAX).is_none());
        assert!(Planting::new(CROPS[0], -1).is_none());
    }

    #[test]
    fn starter_rules_match_reference() {
        assert_eq!(REGIONS.len(), 7);
        assert_eq!(STARTER_PLOTS, 4);
        assert_eq!(STARTER_BALANCE_MINOR, 10_000);
        assert_eq!(
            STARTER_ITEMS.iter().filter(|x| x.code.ends_with("_seed")).map(|x| x.quantity).sum::<i32>(),
            17
        );
    }
}
