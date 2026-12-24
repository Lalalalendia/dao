use dao_engine::{CropState, Planting, CROPS};

/// A deterministic calendar regression using the same Rust engine as the game.
/// This is NOT a port of the historical economic agent simulator.
fn main() {
    let mut checked = 0;
    for day in 0..365_i64 {
        for crop in CROPS {
            let p = Planting::new(crop, day * 86_400).unwrap();
            assert_eq!(p.state_at(p.mature_at() - 1), CropState::Growing);
            assert_eq!(p.state_at(p.mature_at()), CropState::Ready);
            assert_eq!(p.state_at(p.expires_at()), CropState::Spoiled);
            checked += 1;
        }
    }
    println!("Calendar regression: {checked} plantings, 365 days, 4 crops");
}
