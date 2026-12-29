//! M94: the joined plant with make-up gas on its crude column,
//! `scenarios/crude_unit_hydrocracker_nitrogen.toml` (docs/DESIGN.md §92).
//!
//! 1. it is `crude_unit_hydrocracker_relief` and the gas, nothing else, and at
//!    rest the gas is not there;
//! 2. the fault that stopped that plant until M97.1 (DEFERRED C38): the column in a vacuum,
//!    its feed restored at once. This one runs through it, and is brought back to
//!    its set by the operator's own keys.

use crate::hydrocracker_mixed_plant::{edge, flow, node, plant, run, tripped, MINUTE};
use refinery_core::graph::{ControlMode, ControlledValue};
use refinery_core::snapshot::{Command, CondenserOperation, Snapshot};
use refinery_core::units::{Kelvin, KgPerSec, Pascal, Watt};
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_nitrogen.toml");
const WITHOUT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_relief.toml");
const CHARGE: f64 = 103.5692;

/// The file's tables with `#` lines and its name and description left out.
fn declared(src: &str) -> Vec<&str> {
    src.split("\n[")
        .filter(|table| !table.starts_with("meta]"))
        .map(|table| table.split("\n#").next().unwrap().trim())
        .collect()
}

/// **The relief plant and the gas, nothing else.**
#[test]
fn the_plant_is_the_relief_one_with_make_up_gas() {
    let gas = ", make_up_gas = { supply = \"nitrogen_check\", vent = \"drum_vent\" }";
    assert_eq!(PLANT.matches(gas).count(), 1);
    let src = PLANT.replace(gas, "");
    let (with, without) = (declared(&src), declared(WITHOUT));
    let (with, without) = (&with[1..], &without[1..]);
    let added: Vec<_> = with.iter().filter(|t| !without.contains(t)).collect();
    assert!(
        added
            .iter()
            .all(|t| t.contains("nitrogen") || t.contains("drum_vent")),
        "{added:?}"
    );
    assert_eq!(
        added.len(),
        8,
        "the gas, three nodes, four pipes: {added:?}"
    );
    assert!(without.iter().all(|t| with.contains(t)));
}

fn condenser(s: &Snapshot) -> CondenserOperation {
    let operation = node(s, "column").column_operation.as_ref().unwrap();
    operation.holdup.unwrap().condenser.unwrap()
}

fn drum_bar(s: &Snapshot) -> f64 {
    condenser(s).overhead.unwrap().drum_pressure_pa / 1e5
}

fn at_rest(solver: &str) {
    let mut engine = plant(PLANT, solver);
    let mut without = plant(WITHOUT, solver);
    let (s, w) = (run(&mut engine, MINUTE), run(&mut without, MINUTE));
    assert_eq!(condenser(&s).make_up_gas.unwrap().held_kg, 0.0);
    for e in &w.edges {
        let (a, b) = (&e.stream, &edge(&s, &e.name).stream);
        let apart = (a.mass_flow.value() - b.mass_flow.value()).abs();
        assert!(apart < 1e-3, "{}: {apart} kg/s", e.name);
    }
}

#[test]
fn slow_the_gas_is_not_there_at_rest_newton() {
    at_rest("newton");
}

#[test]
fn slow_the_gas_is_not_there_at_rest_simple() {
    at_rest("simple");
}

fn mode(engine: &mut Engine, name: &str, mode: ControlMode) {
    let s = engine.snapshot();
    let loop_id = s.controls.iter().find(|c| c.name == name).unwrap().id;
    engine
        .apply(Command::SetControllerMode { loop_id, mode })
        .unwrap();
}

fn set(engine: &mut Engine, name: &str, value: ControlledValue) {
    let s = engine.snapshot();
    let loop_id = s.controls.iter().find(|c| c.name == name).unwrap().id;
    engine
        .apply(Command::SetSetpoint { loop_id, value })
        .unwrap();
}

fn feed(engine: &mut Engine, share: f64) {
    let kg_per_s = KgPerSec(share * CHARGE);
    set(engine, "charge_flow", ControlledValue::Flow { kg_per_s });
}

fn drum_target(engine: &mut Engine, bar: f64) {
    let pa = Pascal(bar * 1e5);
    set(engine, "column_pressure", ControlledValue::Pressure { pa });
}

fn water(engine: &mut Engine, celsius: f64) {
    let node = node(&engine.snapshot(), "column").id;
    engine
        .apply(Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(celsius + 273.15),
        })
        .unwrap();
}

/// The crude furnace out, half the feed, winter water, and the pressure loop left
/// in manual.
fn into_the_cold(engine: &mut Engine) {
    run(engine, 20);
    mode(engine, "column_pressure", ControlMode::Manual);
    mode(engine, "outlet_temperature", ControlMode::Manual);
    let node = node(&engine.snapshot(), "furnace").id;
    engine
        .apply(Command::SetFurnaceDuty {
            node,
            duty: Watt(0.0),
        })
        .unwrap();
    feed(engine, 0.5);
    water(engine, 5.0);
}

/// **Through the fault, and back to its set**: eight minutes cold, everything
/// put back at once, and ten minutes on the drum stands over its set, the gas
/// left at the vent's covering tubes the condenser cannot spare. The operator
/// raises the target past the vent's set, which sends the gas to the flare, and
/// puts it back.
fn through_it(solver: &str) {
    let mut engine = plant(PLANT, solver);
    into_the_cold(&mut engine);
    let mut lowest = f64::MAX;
    for _ in 0..8 * MINUTE {
        lowest = lowest.min(drum_bar(&run(&mut engine, 1)));
    }
    let cold = condenser(&engine.snapshot()).make_up_gas.unwrap();
    feed(&mut engine, 1.0);
    water(&mut engine, 35.0);
    mode(&mut engine, "column_pressure", ControlMode::Auto);
    mode(&mut engine, "outlet_temperature", ControlMode::Auto);
    let s = run(&mut engine, 10 * MINUTE);
    let (back, left) = (drum_bar(&s), condenser(&s).make_up_gas.unwrap());
    drum_target(&mut engine, 1.32);
    // Out to the last of it, and no more than there was.
    let mut vented = 0.0;
    for _ in 0..5 * MINUTE {
        vented += flow(&run(&mut engine, 1), "drum_vent_flare_line") * 0.5;
    }
    let s = engine.snapshot();
    let cleared = condenser(&s).make_up_gas.unwrap();
    let gone = left.held_kg - cleared.held_kg;
    assert!((vented - gone).abs() < 1e-9, "{vented} kg out, {gone} gone");
    drum_target(&mut engine, 1.23);
    let s = run(&mut engine, 5 * MINUTE);
    println!(
        "M94 {solver}: lowest {lowest:.4} bar, {:.2} kg over {:.3} of the tubes; back {back:.4} \
         bar with {:.2} kg left; cleared to {:.3} kg; at the end {:.4} bar",
        cold.held_kg,
        cold.covered_share,
        left.held_kg,
        cleared.held_kg,
        drum_bar(&s)
    );
    assert!(lowest > 1.02 && lowest < 1.09, "{lowest}");
    assert!((0.3..0.7).contains(&cold.covered_share), "{cold:?}");
    assert!((1.24..1.27).contains(&back), "{back}");
    assert!(cleared.held_kg < 0.1, "{cleared:?}");
    assert!((drum_bar(&s) - 1.23).abs() < 0.002, "{}", drum_bar(&s));
    assert_eq!(flow(&s, "flare_header"), 0.0, "the relief never lifted");
    assert!(!tripped(&s, "bed_high") && !tripped(&s, "loop_pressure_low"));
}

#[test]
fn slow_the_plant_runs_through_the_vacuum_fault_newton() {
    through_it("newton");
}

#[test]
fn slow_the_plant_runs_through_the_vacuum_fault_simple() {
    through_it("simple");
}

/// The same fault without the gas: the column is pulled to a fifth of a bar.
/// The feed's return stopped the plant there (C38) until M97.1 (docs/DESIGN.md
/// §96); it runs now, but only the operator's keys take the column out of the
/// vacuum, which the gas keeps it from.
#[test]
fn slow_without_the_gas_the_column_is_left_in_a_vacuum() {
    let mut engine = plant(WITHOUT, "newton");
    into_the_cold(&mut engine);
    let s = run(&mut engine, 15 * MINUTE);
    let lowest = drum_bar(&s);
    feed(&mut engine, 1.0);
    let fed = drum_bar(&run(&mut engine, 5 * MINUTE));
    water(&mut engine, 35.0);
    mode(&mut engine, "column_pressure", ControlMode::Auto);
    mode(&mut engine, "outlet_temperature", ControlMode::Auto);
    let back = drum_bar(&run(&mut engine, 5 * MINUTE));
    println!("M94 without: {lowest:.3} bar, fed again {fed:.3}, put back {back:.4}");
    assert!(lowest < 0.3, "{lowest}");
    assert!(fed < 0.5, "{fed}");
    assert!((back - 1.23).abs() < 0.01, "{back}");
}
