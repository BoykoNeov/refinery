//! M93: the joined plant with a relief valve on its high-pressure separator,
//! `scenarios/crude_unit_hydrocracker_relief.toml` (docs/DESIGN.md §91).
//!
//! 1. it is `crude_unit_hydrocracker_mixed` and the valve, nothing else, and at
//!    rest the valve is shut and the plant runs as that one does;
//! 2. the cooling water lost to both units lifts both relief valves into the one
//!    flare, and holds the separator; the plant without the valve goes past it.

use crate::hydrocracker_mixed_plant::{bed_c, edge, flow, node, plant, run, tripped, MINUTE};
use refinery_core::graph::NodeKind;
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::KgPerSec;
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_relief.toml");
const WITHOUT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_mixed.toml");
const HYDROGEN: usize = 7;

fn separator_bar(s: &Snapshot) -> f64 {
    node(s, "separator").pressure_pa / 1e5
}

/// The file's tables with `#` lines and its name and description left out.
fn declared(src: &str) -> Vec<&str> {
    src.split("\n[")
        .filter(|table| !table.starts_with("meta]"))
        .map(|table| table.split("\n#").next().unwrap().trim())
        .collect()
}

/// **The mixed plant and the valve, nothing else**: a number changed in one file
/// and not the other would make their comparison about something else.
#[test]
fn the_plant_is_the_mixed_one_with_a_relief_valve() {
    let (with, without) = (declared(PLANT), declared(WITHOUT));
    let (with, without) = (&with[1..], &without[1..]);
    let added: Vec<_> = with.iter().filter(|t| !without.contains(t)).collect();
    assert!(added.iter().all(|t| t.contains("psv")), "{added:?}");
    assert_eq!(added.len(), 3, "the valve and its two pipes: {added:?}");
    assert!(without.iter().all(|t| with.contains(t)));
}

fn at_rest(solver: &str) {
    let mut engine = plant(PLANT, solver);
    let mut without = plant(WITHOUT, solver);
    let (s, w) = (run(&mut engine, MINUTE), run(&mut without, MINUTE));
    assert_eq!(flow(&s, "psv_inlet"), 0.0);
    for e in &w.edges {
        let (a, b) = (&e.stream, &edge(&s, &e.name).stream);
        let apart = (a.mass_flow.value() - b.mass_flow.value()).abs();
        assert!(apart < 1e-3, "{}: {apart} kg/s", e.name);
        // A pipe standing still keeps no temperature of its own worth comparing.
        if a.mass_flow.value().abs() < 1e-3 {
            continue;
        }
        let warmth = (a.temperature.value() - b.temperature.value()).abs();
        assert!(warmth < 1e-3, "{}: {warmth} K", e.name);
    }
}

#[test]
fn slow_the_valve_is_shut_at_rest_newton() {
    at_rest("newton");
}

#[test]
fn slow_the_valve_is_shut_at_rest_simple() {
    at_rest("simple");
}

/// Both units' cooling water, as a share of what each runs on.
fn water(engine: &mut Engine, share: f64) {
    let s = engine.snapshot();
    for (name, flow) in [("column", 1000.0), ("effluent_cooler", 300.0)] {
        engine
            .apply(Command::SetCoolingWaterFlow {
                node: node(&s, name).id,
                flow: KgPerSec(share * flow),
            })
            .unwrap();
    }
}

/// The water main lost for five minutes: the crude column's relief valve and the
/// separator's both lift, and the flare takes oil vapour and hydrogen at once.
/// Water back, both shut, and neither trip has fired.
fn water_lost(solver: &str) {
    let mut engine = plant(PLANT, solver);
    run(&mut engine, 20);
    water(&mut engine, 0.0);
    let (mut column_at, mut separator_at, mut top, mut most) = (0, 0, 0.0_f64, 0.0_f64);
    let mut both = false;
    let mut s = engine.snapshot();
    for tick in 0..8 * MINUTE {
        if tick == 5 * MINUTE {
            water(&mut engine, 1.0);
        }
        s = run(&mut engine, 1);
        let (column, separator) = (flow(&s, "flare_header"), flow(&s, "psv_flare_line"));
        if column > 0.0 && column_at == 0 {
            column_at = s.tick;
        }
        if separator > 0.0 && separator_at == 0 {
            separator_at = s.tick;
            assert!(separator_bar(&s) > 165.0);
            let gas = edge(&s, "psv_flare_line").stream.composition.fractions();
            assert!(gas[HYDROGEN] > 0.5, "{gas:?}");
        }
        both |= column > 1.0 && separator > 0.05;
        top = top.max(separator_bar(&s));
        most = most.max(separator);
        assert!(!tripped(&s, "bed_high") && !tripped(&s, "loop_pressure_low"));
    }
    println!(
        "{solver} water lost: column relief from tick {column_at}, separator's from {separator_at}, \
         separator at most {top:.2} bar, {most:.3} kg/s; at the end {:.2} bar, bed {:.2} °C",
        separator_bar(&s),
        bed_c(&s, "gas_oil_bed")
    );
    assert!(both, "both reliefs venting at once");
    assert!((20..20 + 2 * i64::from(MINUTE)).contains(&(column_at as i64)));
    assert!((20..20 + 2 * i64::from(MINUTE)).contains(&(separator_at as i64)));
    assert!((168.0..172.0).contains(&top), "{top}");
    assert!((0.1..0.2).contains(&most), "{most}");
    assert_eq!(flow(&s, "psv_flare_line"), 0.0, "shut again");
    assert_eq!(flow(&s, "flare_header"), 0.0, "and the column's");
    let NodeKind::ReliefValve { .. } = node(&s, "separator_psv").kind else {
        panic!("the separator's relief is a relief valve");
    };
}

#[test]
fn slow_the_cooling_water_lost_lifts_both_reliefs_newton() {
    water_lost("newton");
}

#[test]
fn slow_the_cooling_water_lost_lifts_both_reliefs_simple() {
    water_lost("simple");
}

/// The same five minutes without the valve: the separator runs on up.
#[test]
fn slow_without_the_valve_the_separator_runs_on_up() {
    let mut engine = plant(WITHOUT, "newton");
    run(&mut engine, 20);
    water(&mut engine, 0.0);
    let s = run(&mut engine, 5 * MINUTE);
    println!("without: {:.2} bar", separator_bar(&s));
    assert!(separator_bar(&s) > 173.0, "{}", separator_bar(&s));
}
