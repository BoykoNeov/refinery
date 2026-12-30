//! M98.2: the joined plant with its feed drum under a gas blanket,
//! `scenarios/crude_unit_hydrocracker_blanket.toml` (docs/DESIGN.md §98).
//!
//! 1. it is `crude_unit_hydrocracker_vent_control` with the blanket, the charge
//!    pump's suction limit and a pump on the gas oil draw;
//! 2. on a calm day nothing reads "cavitating", which on that plant the charge
//!    pump always does;
//! 3. the blanket lost: no charge, the drum over to its tank, and the charge back
//!    with the blanket;
//! 4. the draw's pump stopped: the drum runs empty, the plant runs on, and the
//!    charge comes back with the pump.

use crate::crude_unit_hydrocracker_offgas::body;
use crate::hydrocracker_mixed_plant::{bed_c, flow, node, plant, run, tripped, MINUTE};
use refinery_core::graph::NodeKind;
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::Pascal;
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_blanket.toml");
const OPEN: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_vent_control.toml");

#[test]
fn the_plant_is_the_vent_control_one_with_a_closed_drum() {
    let mut src = body(PLANT).to_string();
    let added = src.find("\n# --- the gas oil's pump, up into").unwrap();
    src.truncate(added);
    for (new, old, times) in [
        ("outlet = \"gas_oil_pump\"", "outlet = \"feed_drum\"", 1),
        ("blanket_bar = 3.5\n", "", 1),
        ("npsh_required_m = 5.0\n", "", 1),
        ("0.3215\n", "0.3345\n", 2),
        (
            "to = \"gas_oil_pump\"\nlength_m = 20.0\ndiameter_m = 0.2\nelevation_change_m = -15.0\n",
            "to = \"feed_drum\"\nlength_m = 20.0\ndiameter_m = 0.15\n",
            1,
        ),
    ] {
        assert_eq!(src.matches(new).count(), times, "{new}");
        src = src.replace(new, old);
    }
    assert!(src == body(OPEN), "something else differs");
}

fn cavitating(s: &Snapshot) -> Vec<&str> {
    s.nodes
        .iter()
        .filter(|n| n.cavitation.is_some_and(|c| c.cavitating))
        .filter(|n| matches!(n.kind, NodeKind::Pump { .. }))
        .map(|n| n.name.as_str())
        .collect()
}

fn calm(solver: &str) {
    let s = run(&mut plant(PLANT, solver), 60);
    assert!(cavitating(&s).is_empty(), "{:?}", cavitating(&s));
    let pump = node(&s, "charge_pump");
    // 3.5 bar and 2.5 m of gas oil, less the line's friction.
    assert!((pump.pressure_pa / 1e5 - 3.72).abs() < 0.01);
    assert!(pump.pump_suction.unwrap().head_fraction > 0.9999);
    assert!((flow(&s, "charge_inlet") - 14.5).abs() < 0.01);
    assert!((flow(&s, "gas_oil_to_drum") - 14.5).abs() < 0.01);
}

#[test]
fn slow_on_a_calm_day_nothing_cavitates_newton() {
    calm("newton");
    let s = run(&mut plant(OPEN, "newton"), 60);
    assert_eq!(cavitating(&s), ["charge_pump"], "premise");
}

#[test]
fn slow_on_a_calm_day_nothing_cavitates_simple() {
    calm("simple");
}

fn blanket(engine: &mut Engine, bar: f64) {
    let node = engine.graph.find_node("feed_drum").unwrap();
    let pressure = Pascal(bar * 1e5);
    engine
        .apply(Command::SetReservoirPressure { node, pressure })
        .unwrap();
}

fn draw_pump(engine: &mut Engine, on: bool) {
    let node = engine.graph.find_node("gas_oil_pump").unwrap();
    engine.apply(Command::SetPumpOn { node, on }).unwrap();
}

#[test]
fn slow_a_lost_blanket_takes_the_charge_and_gives_it_back() {
    let mut engine = plant(PLANT, "newton");
    run(&mut engine, 20);
    blanket(&mut engine, 1.01325);
    let s = run(&mut engine, 2);
    assert_eq!(cavitating(&s), ["charge_pump"]);
    assert!(node(&s, "charge_pump").pump_suction.unwrap().head_fraction < 1e-9);
    assert!(flow(&s, "charge_inlet").abs() < 1e-6);
    // Ten minutes and the drum is at the divert's level.
    let s = run(&mut engine, 12 * MINUTE);
    assert!(flow(&s, "divert_rundown") > 10.0);
    assert!(bed_c(&s, "gas_oil_bed") < 390.0);
    assert!(s.trips.iter().all(|t| !tripped(&s, &t.name)));
    blanket(&mut engine, 3.5);
    let s = run(&mut engine, 2);
    assert!(cavitating(&s).is_empty());
    assert!(flow(&s, "charge_inlet") > 14.0);
}

/// From a drum a tenth full, to have it empty in two minutes.
#[test]
fn slow_a_stopped_draw_pump_empties_the_drum_and_the_plant_runs_on() {
    let mut engine = plant(
        &PLANT.replace("initial_level_m = 2.5\n", "initial_level_m = 0.25\n"),
        "newton",
    );
    run(&mut engine, 20);
    draw_pump(&mut engine, false);
    let s = run(&mut engine, 3 * MINUTE);
    let NodeKind::Tank(drum) = &node(&s, "feed_drum").kind else {
        panic!("a tank")
    };
    assert!(drum.mass.value() < 1e-6, "{}", drum.mass.value());
    assert_eq!(flow(&s, "gas_oil_to_drum"), 0.0, "the fall alone is short");
    assert!(flow(&s, "charge_inlet").abs() < 1e-6);
    assert!((node(&s, "feed_drum").pressure_pa - 3.5e5).abs() < 1.0);
    draw_pump(&mut engine, true);
    let s = run(&mut engine, 2 * MINUTE);
    assert!(flow(&s, "gas_oil_to_drum") > 14.0);
    assert!(flow(&s, "charge_inlet") > 4.0);
}

/// **The last tick's draw is any part of a draw, and none of them stops the
/// plant.** Started a centimetre deep, the drum comes to its last tick with 1.2
/// to 14 kg/s to give. Newton gave up on those from 1.2 to 3.3.
#[test]
fn slow_the_drum_runs_dry_from_any_level() {
    for level in [
        "0.01028", "0.01036", "0.01043", "0.01047", "0.01057", "0.0115",
    ] {
        let mut engine = plant(
            &PLANT.replace(
                "initial_level_m = 2.5\n",
                &format!("initial_level_m = {level}\n"),
            ),
            "newton",
        );
        run(&mut engine, 1);
        draw_pump(&mut engine, false);
        for t in 2..=14 {
            engine
                .tick()
                .unwrap_or_else(|e| panic!("{level} m, tick {t}: {e}"));
        }
        let s = engine.snapshot();
        assert!(flow(&s, "charge_inlet").abs() < 1e-6, "{level} m");
    }
}

/// **A dry drum with its feed coming back.** The charge valve wide by hand, half
/// the crude and no cooling on the crude column: the drum runs dry and passes on
/// what it is given, its pump throttled by its own suction. With the crude back,
/// at tick 2 360, Newton stopped the plant: the suction had 60 bar to shed by a
/// curve that starts a bar further down, and its shortest step passed the foot
/// by. No shorter run comes to it: the oil has to warm for a quarter of an hour.
#[test]
fn slow_a_dry_drum_takes_its_feed_back() {
    let mut engine = plant(PLANT, "newton");
    let send = |engine: &mut Engine, json: &str| {
        engine.apply(serde_json::from_str(json).unwrap()).unwrap();
    };
    run(&mut engine, 240);
    for json in [
        r#"{"cmd":"set_controller_mode","loop_id":4,"mode":"manual"}"#,
        r#"{"cmd":"set_valve_opening","node":19,"opening":0.9}"#,
        r#"{"cmd":"set_condenser_cooling","node":3,"on":false}"#,
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"variable":"flow","kg_per_s":51.8}}"#,
    ] {
        send(&mut engine, json);
    }
    run(&mut engine, 2300 - 240);
    for json in [
        r#"{"cmd":"set_condenser_cooling","node":3,"on":true}"#,
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"variable":"flow","kg_per_s":103.6}}"#,
    ] {
        send(&mut engine, json);
    }
    let s = run(&mut engine, 120);
    // Dry, and passing on all it is given.
    let NodeKind::Tank(drum) = &node(&s, "feed_drum").kind else {
        panic!("a tank")
    };
    assert!(drum.mass.value() < 10.0, "{}", drum.mass.value());
    let (given, sent) = (flow(&s, "gas_oil_to_drum"), flow(&s, "charge_inlet"));
    assert!(
        given > 13.0 && (given - sent).abs() < 0.05,
        "{given} {sent}"
    );
    let fraction = node(&s, "charge_pump").pump_suction.unwrap().head_fraction;
    assert!((0.7..0.9).contains(&fraction), "{fraction}");
}
