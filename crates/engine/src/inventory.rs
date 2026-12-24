use crate::farm::{crop, DAILY_LABOR};

pub const SEED_SHELF_SECONDS: i64 = 15_552_000;
pub const SEED_INPUT: i32 = 5;
pub const SEED_OUTPUT: i32 = 4;
pub const MAX_RECIPE_RUNS: i32 = 10;
pub const PAGE_SIZE: i64 = 100;
pub const DISCARD_BATCH_LIMIT: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedRecipe {
    pub input: &'static str,
    pub output: &'static str,
    pub input_units: i32,
    pub output_units: i32,
    pub labor: i32,
}

pub fn seed_recipe(code: &str, runs: i32) -> Option<SeedRecipe> {
    if !(1..=MAX_RECIPE_RUNS.min(DAILY_LABOR)).contains(&runs) {
        return None;
    }
    let spec = crop(code)?;
    Some(SeedRecipe {
        input: spec.code,
        output: spec.seed_code,
        input_units: runs.checked_mul(SEED_INPUT)?,
        output_units: runs.checked_mul(SEED_OUTPUT)?,
        labor: runs,
    })
}

pub fn usable(expires_at: Option<i64>, now: i64) -> bool {
    expires_at.map_or(true, |expiry| expiry > now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CROPS, STARTER_ITEMS};

    #[test]
    fn recipe_is_bounded_and_matches_catalog() {
        for c in CROPS {
            let recipe = seed_recipe(c.code, 3).unwrap();
            assert_eq!(recipe.input, c.code);
            assert_eq!(recipe.output, c.seed_code);
            assert_eq!((recipe.input_units, recipe.output_units, recipe.labor), (15, 12, 3));
            assert_eq!(STARTER_ITEMS.iter().find(|i| i.code == c.seed_code).unwrap().shelf_seconds,
                       SEED_SHELF_SECONDS);
        }
        assert!(seed_recipe("rice_seed", 1).is_none());
        for n in [-1, 0, MAX_RECIPE_RUNS + 1, i32::MAX] {
            assert!(seed_recipe("rice", n).is_none());
        }
    }

    #[test]
    fn expiry_boundary() {
        assert!(usable(None, i64::MAX));
        assert!(usable(Some(100), 99));
        assert!(!usable(Some(100), 100));
        assert!(!usable(Some(100), 101));
    }
}
