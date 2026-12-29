//! M96.1: the joined plant with its reflux drum's vent on a pressure controller,
//! `scenarios/crude_unit_hydrocracker_vent_control.toml` (docs/DESIGN.md §95).
//!
//! 1. it is `crude_unit_hydrocracker_offgas` with that valve and its loop;
//! 2. on a lighter crude the drum stands on the loop's target, 1.25 bar, where
//!    the spring vent's stands at 1.29.

use crate::crude_unit_hydrocracker_offgas::{body, condenser, drum_bar, lighter, of_light};
use crate::hydrocracker_mixed_plant::{flow, plant, run, tripped, MINUTE};

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_vent_control.toml");
const SPRING: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_offgas.toml");

/// **M95's plant, its vent a valve, and one loop.**
#[test]
fn the_plant_is_the_offgas_one_with_a_controller() {
    let mut src = body(PLANT).to_string();
    let start = src.find("# The vent's own pressure loop").unwrap();
    let end = start + src[start..].find("initial_output = 0.0\n\n").unwrap();
    src.replace_range(start..end + "initial_output = 0.0\n\n".len(), "");
    let vent = "[nodes.drum_vent]\ntype = ";
    let new = format!("{vent}\"valve\"\nkv = 1500.0\nopening = 0.0\n");
    assert_eq!(src.matches(&new).count(), 1);
    src = src.replace(
        &new,
        &format!(
            "{vent}\"relief_valve\"\nkv = 1500.0\nset_pressure_bar = 1.25\naccumulation_bar = 0.10\n"
        ),
    );
    assert!(src == body(SPRING), "something else differs");
}

fn light_crude(solver: &str) {
    let mut engine = plant(PLANT, solver);
    let s = run(&mut engine, 20);
    let vent = condenser(&s).off_gas.unwrap();
    assert_eq!((vent.opening, vent.vent_kg_s), (0.0, 0.0), "shut at rest");
    lighter(&mut engine, 0.02);
    let mut most = 0.0_f64;
    for _ in 0..8 * MINUTE {
        most = most.max(drum_bar(&run(&mut engine, 1)));
    }
    let s = engine.snapshot();
    let vent = condenser(&s).off_gas.unwrap();
    println!(
        "M96.1 {solver}: drum {:.5} bar, at most {most:.4}; {:.2} kg/s of off-gas, {:.3} of it \
         light gas",
        drum_bar(&s),
        vent.oil_kg_s,
        of_light(&engine, &s, "drum_vent_flare_line")
    );
    assert!((drum_bar(&s) - 1.25).abs() < 0.001, "{}", drum_bar(&s));
    assert!(most < 1.265, "{most}");
    assert!((3.0..4.5).contains(&vent.oil_kg_s), "{vent:?}");
    assert_eq!(flow(&s, "flare_header"), 0.0, "the relief never lifted");
    assert!(!tripped(&s, "bed_high") && !tripped(&s, "loop_pressure_low"));
}

#[test]
fn slow_the_vents_loop_holds_the_drum_on_a_lighter_crude_newton() {
    light_crude("newton");
}

#[test]
fn slow_the_vents_loop_holds_the_drum_on_a_lighter_crude_simple() {
    light_crude("simple");
}
