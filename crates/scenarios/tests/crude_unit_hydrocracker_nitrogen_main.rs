//! M99: the joined plant with a gas supply behind its feed drum's blanket,
//! `scenarios/crude_unit_hydrocracker_nitrogen_main.toml` (docs/DESIGN.md §99).
//!
//! 1. it is `crude_unit_hydrocracker_blanket` with the drum's gas counted, two
//!    valves and two loops for it, and one nitrogen main for both units, which the
//!    crude column takes through a regulator;
//! 2. on a calm day it runs as that plant does, both valves shut;
//! 3. the main lost: nothing until the drum breathes, then a pressure nothing makes
//!    up, where the same swing with the main up ends at 3.5 bar;
//! 4. the main lost with the drum's vent open: the charge pump is short of suction
//!    and the charge falls, and the main brings it back;
//! 5. the same main lost takes the crude column's cover from a vacuum.

use crate::crude_unit_hydrocracker_offgas::body;
use crate::hydrocracker_mixed_plant::{flow, node, plant, run, tripped, MINUTE};
use refinery_core::graph::{GasSpace, NodeKind};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::Pascal;
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_nitrogen_main.toml");
const HELD: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_blanket.toml");

#[test]
fn the_plant_is_the_blanket_one_with_a_gas_supply() {
    let mut src = body(PLANT).to_string();
    let added = src.find("\n# --- the feed drum's own gas").unwrap();
    src.truncate(added);
    for (new, old) in [
        (
            "vent = \"drum_vent\", regulated_bar = 1.15 }",
            "vent = \"drum_vent\" }",
        ),
        (
            "blanket = { supply = \"blanket_supply\", vent = \"blanket_vent\" }\n",
            "",
        ),
        ("pressure_bar = 8.0\n", "pressure_bar = 1.15\n"),
    ] {
        assert_eq!(src.matches(new).count(), 1, "{new}");
        src = src.replace(new, old);
    }
    assert!(src == body(HELD), "something else differs");
}

fn drum(s: &Snapshot) -> (f64, &GasSpace) {
    let NodeKind::Tank(tank) = &node(s, "feed_drum").kind else {
        panic!("a tank")
    };
    let bar = tank.blanket.unwrap().value() / 1e5;
    (bar, tank.gas_space.as_deref().unwrap())
}

fn main_at(engine: &mut Engine, bar: f64) {
    let node = engine.graph.find_node("nitrogen_main").unwrap();
    let pressure = Pascal(bar * 1e5);
    engine
        .apply(Command::SetReservoirPressure { node, pressure })
        .unwrap();
}

fn send(engine: &mut Engine, json: &str) {
    engine.apply(serde_json::from_str(json).unwrap()).unwrap();
}

/// The drum's vent wide open by hand (loop 11, `blanket_vent_pressure`).
fn vent_open(engine: &mut Engine) {
    let vent = engine.graph.find_node("blanket_vent").unwrap();
    send(
        engine,
        r#"{"cmd":"set_controller_mode","loop_id":11,"mode":"manual"}"#,
    );
    engine
        .apply(Command::SetValveOpening {
            node: vent,
            opening: 1.0,
        })
        .unwrap();
}

/// The charge pump's head left at its suction [-].
fn head(s: &Snapshot) -> f64 {
    node(s, "charge_pump").pump_suction.unwrap().head_fraction
}

fn calm(solver: &str) {
    let mut held = plant(HELD, solver);
    let mut engine = plant(PLANT, solver);
    let was = run(&mut held, 120);
    let s = run(&mut engine, 120);
    let (bar, gas) = drum(&s);
    assert!((bar - 3.5).abs() < 0.001, "{bar}");
    // Its oil makes 1.90 bar of that; the nitrogen the rest, by the ideal gas law
    // over 4 m² × 3.5 m: 1.60e5 · 14 · 0.028 / (8.314 · 648.2) = 11.6 kg.
    assert!(
        (gas.mass.value() - 11.6).abs() < 0.1,
        "{}",
        gas.mass.value()
    );
    for pipe in ["blanket_inlet", "blanket_vent_line", "nitrogen_inlet"] {
        // A drum that cools by a hundredth of a degree is topped up by a trace.
        assert!(flow(&s, pipe).abs() < 1e-4, "{pipe}: {}", flow(&s, pipe));
    }
    for pipe in ["charge_inlet", "gas_oil_to_drum", "gas_oil_draw"] {
        let (now, then) = (flow(&s, pipe), flow(&was, pipe));
        assert!((now - then).abs() < 0.01, "{pipe}: {now} {then}");
    }
}

#[test]
fn slow_a_calm_day_is_the_blanket_plants_newton() {
    calm("newton");
}

#[test]
fn slow_a_calm_day_is_the_blanket_plants_simple() {
    calm("simple");
}

/// The charge pump stopped for ten minutes and started, with the main up or lost;
/// the drum's gas before the pump starts, and eight minutes after.
fn breathe(solver: &str, main_bar: f64) -> [(f64, f64); 2] {
    let mut engine = plant(PLANT, solver);
    run(&mut engine, 20);
    main_at(&mut engine, main_bar);
    let pump = engine.graph.find_node("charge_pump").unwrap();
    let set = |engine: &mut Engine, on| {
        engine.apply(Command::SetPumpOn { node: pump, on }).unwrap();
    };
    let of = |s: &Snapshot| (drum(s).0, drum(s).1.mass.value());
    // Lost, and nothing to see.
    let s = run(&mut engine, 100);
    assert!((of(&s).0 - 3.5).abs() < 0.001);
    set(&mut engine, false);
    let up = of(&run(&mut engine, 10 * MINUTE));
    set(&mut engine, true);
    [up, of(&run(&mut engine, 8 * MINUTE))]
}

fn a_swing_with_and_without_the_main(solver: &str) {
    let kept = breathe(solver, 8.0);
    let lost = breathe(solver, 1.01325);
    // Out by the vent either way: about half the gas, the drum at its target.
    for [(bar, kg), _] in [kept, lost] {
        assert!((bar - 3.7).abs() < 0.03, "{bar}");
        assert!((5.0..7.0).contains(&kg), "{kg}");
    }
    let ((bar, kg), was) = (kept[1], kept[0].1);
    assert!((bar - 3.5).abs() < 0.01 && kg > was + 0.2, "{bar} {kg}");
    let ((bar, kg), was) = (lost[1], lost[0].1);
    assert!((kg - was).abs() < 0.05, "none in: {kg} of {was}");
    assert!((3.0..3.4).contains(&bar), "{bar}");
}

#[test]
fn slow_the_main_is_missed_when_the_drum_breathes_newton() {
    a_swing_with_and_without_the_main("newton");
}

#[test]
fn slow_the_main_is_missed_when_the_drum_breathes_simple() {
    a_swing_with_and_without_the_main("simple");
}

fn an_open_vent(solver: &str) {
    let mut engine = plant(PLANT, solver);
    run(&mut engine, 20);
    vent_open(&mut engine);
    // The main feeds the leak, and the charge never knows.
    let s = run(&mut engine, 5 * MINUTE);
    let (bar, _) = drum(&s);
    assert!((bar - 3.5).abs() < 0.03, "{bar}");
    assert!(flow(&s, "blanket_inlet") > 0.05);
    assert!(head(&s) > 0.999);
    // Lost: the drum goes to its oil's own pressure and under it, the oil cooling
    // as it boils off.
    main_at(&mut engine, 1.01325);
    let s = run(&mut engine, 15 * MINUTE);
    let (bar, _) = drum(&s);
    assert!((1.6..1.85).contains(&bar), "{bar}");
    assert_eq!(flow(&s, "blanket_inlet"), 0.0);
    assert!(head(&s) < 0.9, "{}", head(&s));
    // Short of suction and not boiling: the oil standing over it is still there.
    assert!(!node(&s, "charge_pump").cavitation.unwrap().cavitating);
    assert!(flow(&s, "charge_inlet") < 12.5);
    assert!(s.trips.iter().all(|t| !tripped(&s, &t.name)));
    // Back, against the vent still open.
    main_at(&mut engine, 8.0);
    let s = run(&mut engine, 2 * MINUTE);
    assert!(drum(&s).0 > 2.5, "{}", drum(&s).0);
    assert!(head(&s) > 0.999);
    assert!(flow(&s, "charge_inlet") > 14.5);
}

#[test]
fn slow_a_lost_main_and_an_open_vent_take_the_charge_newton() {
    an_open_vent("newton");
}

#[test]
fn slow_a_lost_main_and_an_open_vent_take_the_charge_simple() {
    an_open_vent("simple");
}

/// Cold water, half the crude and the pressure loop by hand pull the crude column
/// down (§92). Its reflux drum [bar] two minutes later.
fn pulled_down(main_bar: f64) -> f64 {
    let mut engine = plant(PLANT, "newton");
    run(&mut engine, 20);
    main_at(&mut engine, main_bar);
    for json in [
        r#"{"cmd":"set_controller_mode","loop_id":0,"mode":"manual"}"#,
        r#"{"cmd":"set_cooling_water_inlet","node":3,"temperature":278.15}"#,
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"variable":"flow","kg_per_s":51.8}}"#,
    ] {
        send(&mut engine, json);
    }
    let s = run(&mut engine, 2 * MINUTE);
    let column = node(&s, "column").column_operation.as_ref().unwrap();
    let condenser = column.holdup.as_ref().unwrap().condenser.as_ref().unwrap();
    let overhead = condenser.overhead.as_ref().unwrap();
    overhead.drum_pressure_pa / 1e5
}

/// One main, both units: the regulator holds the column's side at 1.15 bar with 8
/// behind it, and passes on what the main has when that is less.
#[test]
fn slow_the_same_main_keeps_the_column_out_of_a_vacuum() {
    let kept = pulled_down(8.0);
    assert!((1.13..1.15).contains(&kept), "{kept}");
    let lost = pulled_down(1.01325);
    assert!((0.99..1.012).contains(&lost), "{lost}");
}

/// A regulator takes its pressure off a main at more, never off one at less.
#[test]
fn a_regulator_over_its_main_is_refused() {
    for bar in ["8.0", "9.0", "0.0"] {
        let src = PLANT.replace("regulated_bar = 1.15", &format!("regulated_bar = {bar}"));
        let file = refinery_scenarios::load_str(&src).expect("it parses");
        let says = refinery_scenarios::build_engine(&file)
            .err()
            .expect("refused")
            .to_string();
        assert!(says.contains("regulated_bar"), "{bar}: {says}");
    }
}
