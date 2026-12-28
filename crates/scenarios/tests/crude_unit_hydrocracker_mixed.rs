//! M92.5b: the joined plant with its hydrogen IN its oil,
//! `scenarios/crude_unit_hydrocracker_mixed.toml` (docs/DESIGN.md §89.15): the drum
//! plant's crude unit, its gas oil through a feed drum and a charge pump into a
//! mixed hydrocracker.
//!
//! What spreads between the two units, and what does not, each on both solvers:
//!
//! 1. the calm day, loaded at rest;
//! 2. the crude furnace 20 K hotter: the feed furnace's loop keeps it from the bed,
//!    and in manual lets it through;
//! 3. the crude feed halved: the bed's temperature holds, its cracking more than
//!    doubles;
//! 4. the bed's trip: the crude unit untouched, its gas oil diverted to its tank;
//! 5. the compressor stopped: the cracking stops at once and the feed furnace cuts
//!    itself back; in manual the bed's trip has to.

use crate::hydrocracker_mixed_plant::{bed_c, edge, flow, node, plant, run, tripped, MINUTE};
use refinery_core::graph::{ControlMode, ControlledValue, LoopId, NodeKind, TubeState};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::{Kelvin, KgPerSec};
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_mixed.toml");
const KELVIN: f64 = 273.15;
const BED: &str = "gas_oil_bed";
/// The bed's settled temperature [°C].
const BED_AT_REST_C: f64 = 395.46;
/// The charge loop's setpoint, the drum plant's [kg/s].
const CRUDE: f64 = 103.5692;
const GAS_OIL: usize = 4;
const LIGHT_ENDS: usize = 6;
const HYDROGEN: usize = 7;
/// The reactor's side of the plant, by pipe name: everything else is the crude unit's.
const REACTOR_PIPES: [&str; 19] = [
    "charge_suction",
    "charge_discharge",
    "charge_check_line",
    "charge_inlet",
    "furnace_inlet",
    "feed_furnace",
    "reactor_inlet",
    "reactor_outlet",
    "separator_inlet",
    "gas_line",
    "suction_line",
    "discharge_line",
    "check_line",
    "recycle_line",
    "makeup_line",
    "makeup_inlet",
    "liquid_line",
    "letdown_line",
    "product_line",
];

fn temp_c(s: &Snapshot, pipe: &str) -> f64 {
    edge(s, pipe).stream.temperature.value() - KELVIN
}

/// A pipe's flow of one cut [kg/s].
fn carried(s: &Snapshot, pipe: &str, cut: usize) -> f64 {
    flow(s, pipe) * edge(s, pipe).stream.composition.fractions()[cut]
}

/// The share of the gas oil that enters the bed and does not leave it.
fn cracked(s: &Snapshot) -> f64 {
    1.0 - carried(s, "reactor_outlet", GAS_OIL) / carried(s, "charge_inlet", GAS_OIL)
}

fn separator_bar(s: &Snapshot) -> f64 {
    node(s, "separator").pressure_pa / 1e5
}

fn tank(s: &Snapshot, name: &str) -> f64 {
    match &node(s, name).kind {
        NodeKind::Tank(t) => t.mass.value(),
        other => panic!("{name} is {other:?}"),
    }
}

/// The feed furnace: its duty [W], its coil [°C], and whether its tubes hold.
fn furnace(s: &Snapshot) -> (f64, f64, bool) {
    match &node(s, "feed_furnace").kind {
        NodeKind::Furnace {
            duty, coil, tubes, ..
        } => (
            duty.value(),
            coil.temperature.value() - KELVIN,
            matches!(tubes.state, TubeState::Intact),
        ),
        other => panic!("the feed furnace is {other:?}"),
    }
}

fn loop_id(engine: &Engine, name: &str) -> LoopId {
    let s = engine.snapshot();
    s.controls.iter().find(|c| c.name == name).unwrap().id
}

fn set_outlet(engine: &mut Engine, name: &str, celsius: f64) {
    let loop_id = loop_id(engine, name);
    engine
        .apply(Command::SetSetpoint {
            loop_id,
            value: ControlledValue::Temperature {
                k: Kelvin(celsius + KELVIN),
            },
        })
        .unwrap();
}

/// The feed furnace's loop taken off: it goes on firing what it fired.
fn fire_by_hand(engine: &mut Engine) {
    let loop_id = loop_id(engine, "feed_furnace_outlet");
    engine
        .apply(Command::SetControllerMode {
            loop_id,
            mode: ControlMode::Manual,
        })
        .unwrap();
}

/// No hydrogen on the crude unit's side, but in the flare that both units share.
fn no_hydrogen_in_the_crude_unit(s: &Snapshot) {
    let shared = ["vent_line", "flare_line"];
    for e in &s.edges {
        let of = |names: &[&str]| names.iter().any(|p| e.name.starts_with(p));
        if !of(&REACTOR_PIPES) && !of(&shared) {
            let x = e.stream.composition.fractions();
            assert_eq!(x[HYDROGEN], 0.0, "tick {}: {}", s.tick, e.name);
            assert_eq!(x[LIGHT_ENDS], 0.0, "tick {}: {}", s.tick, e.name);
        }
    }
}

/// Ten minutes at rest.
fn calm_day(solver: &str) {
    let mut engine = plant(PLANT, solver);
    for _ in 0..10 * MINUTE {
        let s = run(&mut engine, 1);
        let bed = bed_c(&s, BED);
        assert!(
            (bed - BED_AT_REST_C).abs() < 0.05,
            "tick {}: {bed} °C",
            s.tick
        );
    }
    let s = engine.snapshot();
    println!(
        "{solver} calm: bed {:.3} °C, draw {:.3} kg/s at {:.2} °C, recycle {:.3} kg/s, cracked {:.4}, {:.2} MW",
        bed_c(&s, BED),
        flow(&s, "gas_oil_draw"),
        temp_c(&s, "gas_oil_draw"),
        flow(&s, "recycle_line"),
        cracked(&s),
        furnace(&s).0 / 1e6
    );
    assert!((flow(&s, "gas_oil_draw") - 14.5).abs() < 0.01);
    assert!((flow(&s, "charge_inlet") - 14.5).abs() < 0.02);
    assert!((flow(&s, "recycle_line") - 2.043).abs() < 0.01);
    assert!((cracked(&s) - 0.233).abs() < 0.003);
    assert!((separator_bar(&s) - 150.0).abs() < 0.05);
    assert!(flow(&s, "divert_line").abs() < 1e-6);
    assert!(carried(&s, "product_line", LIGHT_ENDS) > 0.0);
    no_hydrogen_in_the_crude_unit(&s);
}

#[test]
fn slow_the_mixed_joined_plant_is_loaded_at_rest_newton() {
    calm_day("newton");
}

#[test]
fn slow_the_mixed_joined_plant_is_loaded_at_rest_simple() {
    calm_day("simple");
}

/// The crude furnace's outlet raised 20 K, twenty minutes: the gas oil arrives
/// 4.9 K hotter either way. The feed furnace on its loop fires less and the bed
/// moves under 0.1 K; fired by hand it passes the heat on.
fn crude_furnace_hotter(solver: &str) {
    let hotter = |by_hand: bool| {
        let mut engine = plant(PLANT, solver);
        let before = run(&mut engine, 20);
        if by_hand {
            fire_by_hand(&mut engine);
        }
        set_outlet(&mut engine, "outlet_temperature", 375.0);
        let half_way = run(&mut engine, 10 * MINUTE);
        (before, half_way, run(&mut engine, 10 * MINUTE))
    };
    let (held, by_hand) = std::thread::scope(|scope| {
        let held = scope.spawn(|| hotter(false));
        let by_hand = hotter(true);
        (held.join().unwrap(), by_hand)
    });
    let rise = |a: &Snapshot, b: &Snapshot| bed_c(b, BED) - bed_c(a, BED);
    for (name, (before, _, after)) in [("on its loop", &held), ("by hand", &by_hand)] {
        let draw = temp_c(after, "gas_oil_draw") - temp_c(before, "gas_oil_draw");
        println!(
            "{solver} {name}: draw +{draw:.2} K, bed {:+.3} K, fired {:.3} -> {:.3} MW",
            rise(before, after),
            furnace(before).0 / 1e6,
            furnace(after).0 / 1e6
        );
        assert!((draw - 4.89).abs() < 0.1);
        assert!(!tripped(after, "bed_high"));
    }
    let (before, _, after) = &held;
    assert!(rise(before, after).abs() < 0.1);
    let saved = furnace(before).0 - furnace(after).0;
    assert!((1.0e5..2.0e5).contains(&saved), "{saved} W");
    let (before, half_way, after) = &by_hand;
    assert_eq!(furnace(before).0, furnace(after).0);
    assert!((rise(before, after) - 2.1).abs() < 0.2);
    assert!(rise(half_way, after) > 1.0, "still rising");
}

#[test]
fn slow_the_feed_furnace_keeps_the_crude_furnaces_heat_from_the_bed_newton() {
    crude_furnace_hotter("newton");
}

#[test]
fn slow_the_feed_furnace_keeps_the_crude_furnaces_heat_from_the_bed_simple() {
    crude_furnace_hotter("simple");
}

/// The crude feed halved, twenty minutes. The drum's level loop brings the charge
/// down after it, the bed keeps its temperature within 1 K, and the oil, three times
/// as long in it, cracks more than twice as far. The recycle, unchanged, keeps the
/// furnace firing.
fn crude_feed_halved(solver: &str) {
    let mut engine = plant(PLANT, solver);
    let before = run(&mut engine, 20);
    let loop_id = loop_id(&engine, "charge_flow");
    engine
        .apply(Command::SetSetpoint {
            loop_id,
            value: ControlledValue::Flow {
                kg_per_s: KgPerSec(CRUDE / 2.0),
            },
        })
        .unwrap();
    let mut s = before.clone();
    for _ in 0..20 * MINUTE {
        s = run(&mut engine, 1);
        assert!((bed_c(&s, BED) - BED_AT_REST_C).abs() < 1.0, "{}", s.tick);
        assert!(flow(&s, "divert_line").abs() < 1e-6, "tick {}", s.tick);
    }
    let held = |s: &Snapshot| node(s, BED).residence_time_s.unwrap();
    println!(
        "{solver} feed halved: draw {:.2} kg/s at {:.1} °C, charge {:.2}, bed {:.2} °C, held {:.0} -> {:.0} s, cracked {:.3} -> {:.3}, {:.2} MW",
        flow(&s, "gas_oil_draw"),
        temp_c(&s, "gas_oil_draw"),
        flow(&s, "charge_inlet"),
        bed_c(&s, BED),
        held(&before),
        held(&s),
        cracked(&before),
        cracked(&s),
        furnace(&s).0 / 1e6
    );
    assert!((flow(&s, "gas_oil_draw") - 7.25).abs() < 0.01);
    assert!(temp_c(&s, "gas_oil_draw") > 410.0);
    assert!((flow(&s, "charge_inlet") - 5.89).abs() < 0.2);
    assert!((held(&s) / held(&before) - 3.15).abs() < 0.2);
    assert!((cracked(&s) - 0.577).abs() < 0.02);
    assert!(furnace(&s).0 > furnace(&before).0);
}

#[test]
fn slow_half_the_crude_cracks_twice_as_far_newton() {
    crude_feed_halved("newton");
}

#[test]
fn slow_half_the_crude_cracks_twice_as_far_simple() {
    crude_feed_halved("simple");
}

/// The feed furnace's setpoint raised 30 K, fifteen minutes. The bed trips at
/// 420 °C and turns at once; its charge shut, the drum fills until its divert valve
/// sends the gas oil to the crude unit's tank, uncracked. Every pipe of the crude
/// unit runs as it did before: what it makes has another place to go.
fn bed_trips(solver: &str) {
    let mut engine = plant(PLANT, solver);
    let before = run(&mut engine, 20);
    set_outlet(&mut engine, "feed_furnace_outlet", 414.8);
    let (mut fired_at, mut diverted_at, mut peak) = (0, 0, 0.0_f64);
    let mut s = before.clone();
    for _ in 0..15 * MINUTE {
        s = run(&mut engine, 1);
        peak = peak.max(bed_c(&s, BED));
        if fired_at == 0 && tripped(&s, "bed_high") {
            fired_at = s.tick;
            assert!(bed_c(&s, BED) >= 420.0);
        }
        if diverted_at == 0 && flow(&s, "divert_line") > 1e-3 {
            diverted_at = s.tick;
        }
    }
    let (duty, _, intact) = furnace(&s);
    println!(
        "{solver} bed trip: fired at tick {fired_at}, peak {peak:.2} °C, now {:.2}; diverting from tick {diverted_at}, {:.2} kg/s; separator {:.2} bar",
        bed_c(&s, BED),
        flow(&s, "divert_rundown"),
        separator_bar(&s)
    );
    assert!((490..510).contains(&fired_at));
    assert!(peak < 420.5, "it turns at once: {peak}");
    assert!(bed_c(&s, BED) < 410.0);
    assert!(tripped(&s, "loop_pressure_low"));
    assert!(separator_bar(&s) < 2.0);
    assert!(duty == 0.0 && intact);
    assert!(flow(&s, "charge_inlet").abs() < 1e-3);
    assert!(diverted_at > fired_at, "the drum never diverts");
    let minutes = (diverted_at - fired_at) as f64 / f64::from(MINUTE);
    assert!((7.0..9.0).contains(&minutes), "{minutes} min");
    assert!(flow(&s, "divert_rundown") > 13.0);
    assert!(tank(&s, "gas_oil_tank") - tank(&before, "gas_oil_tank") > 1000.0);
    no_hydrogen_in_the_crude_unit(&s);

    // The crude unit, against the same time without the trip: Newton only, one
    // plant's worth of time saved on the other.
    if solver == "newton" {
        let mut calm = plant(PLANT, solver);
        let calm = run(&mut calm, 20 + 15 * MINUTE);
        assert_eq!(calm.tick, s.tick);
        for e in &calm.edges {
            let reactor = REACTOR_PIPES.iter().any(|p| e.name.starts_with(p));
            let shared = ["vent_line", "flare_line", "divert_"]
                .iter()
                .any(|p| e.name.starts_with(p));
            if reactor || shared {
                continue;
            }
            let (a, b) = (&e.stream, &edge(&s, &e.name).stream);
            let flows = (a.mass_flow.value() - b.mass_flow.value()).abs();
            let warmth = (a.temperature.value() - b.temperature.value()).abs();
            assert!(flows < 1e-3, "{}: {flows} kg/s", e.name);
            assert!(warmth < 1e-3, "{}: {warmth} K", e.name);
        }
    }
}

#[test]
fn slow_the_beds_trip_sends_the_gas_oil_to_its_tank_newton() {
    bed_trips("newton");
}

#[test]
fn slow_the_beds_trip_sends_the_gas_oil_to_its_tank_simple() {
    bed_trips("simple");
}

fn stop_the_compressor(engine: &mut Engine) {
    let node = node(&engine.snapshot(), "compressor").id;
    engine
        .apply(Command::SetCompressorOn { node, on: false })
        .unwrap();
}

/// The compressor stopped, ten minutes. No hydrogen reaches the bed: it cracks
/// nothing within a minute and cools towards its feed. The charge goes on, and the
/// feed furnace's loop takes nearly all the fire away.
fn compressor_stops(solver: &str) {
    let mut engine = plant(PLANT, solver);
    run(&mut engine, 20);
    stop_the_compressor(&mut engine);
    let minute = run(&mut engine, MINUTE);
    assert!(cracked(&minute).abs() < 1e-3, "{}", cracked(&minute));
    let mut hottest = 0.0_f64;
    let mut s = minute;
    for _ in 0..9 * MINUTE {
        s = run(&mut engine, 1);
        hottest = hottest.max(furnace(&s).1);
    }
    println!(
        "{solver} compressor stopped: bed {:.2} °C, coil at most {hottest:.1}, {:.3} MW, charge {:.2} kg/s, separator {:.2} bar",
        bed_c(&s, BED),
        furnace(&s).0 / 1e6,
        flow(&s, "charge_inlet"),
        separator_bar(&s)
    );
    assert!((bed_c(&s, BED) - 389.3).abs() < 0.5);
    assert!((furnace(&s).0 - 0.25e6).abs() < 0.03e6);
    assert!(hottest < 420.0);
    assert!((flow(&s, "charge_inlet") - 14.5).abs() < 0.05);
    assert!((separator_bar(&s) - 150.0).abs() < 0.5);
    assert!(!tripped(&s, "bed_high") && !tripped(&s, "loop_pressure_low"));
}

#[test]
fn slow_the_compressor_stopped_leaves_the_oil_uncracked_newton() {
    compressor_stops("newton");
}

#[test]
fn slow_the_compressor_stopped_leaves_the_oil_uncracked_simple() {
    compressor_stops("simple");
}

/// The same with the feed furnace fired by hand: it heats the oil alone, 15 kg/s
/// instead of 17, and the bed after it, until the bed's trip puts it out with the
/// coil 100 K short of bursting. Newton only: with the reactor at rest and venting the
/// game solver takes some 20 s on each of a run of ticks (DEFERRED B82).
#[test]
fn slow_the_compressor_stopped_with_the_furnace_by_hand_trips_the_bed() {
    let mut engine = plant(PLANT, "newton");
    run(&mut engine, 20);
    fire_by_hand(&mut engine);
    stop_the_compressor(&mut engine);
    let mut s = engine.snapshot();
    while !tripped(&s, "bed_high") {
        s = run(&mut engine, 1);
        assert!(s.tick < 400, "{} °C", bed_c(&s, BED));
    }
    let at = s.tick;
    let s = run(&mut engine, 2 * MINUTE);
    let (duty, coil, intact) = furnace(&s);
    println!(
        "by hand: tripped at tick {at}, coil {coil:.1} °C, bed {:.2}",
        bed_c(&s, BED)
    );
    assert!((250..300).contains(&at));
    assert!(duty == 0.0 && intact);
    assert!((coil - 553.0).abs() < 10.0);
}

/// The emergency stop, and the reactor put back to work eight seconds later
/// (M91.7, docs/DESIGN.md §88.7): the loop still at its pressure, the vent just
/// shut and the charge line dead. The first descent of the solve stalled there
/// after one step; the guarded one takes its direction from the far side.
/// Newton only: it is that solver's search.
#[test]
fn the_reactor_restarted_straight_after_its_emergency_stop_runs_on() {
    let mut engine = plant(PLANT, "newton");
    let trips: Vec<_> = engine.snapshot().trips.iter().map(|t| t.id).collect();
    run(&mut engine, 10);
    for &trip_id in &trips {
        engine.apply(Command::ManualTrip { trip_id }).unwrap();
    }
    run(&mut engine, 15);
    for &trip_id in &trips {
        engine.apply(Command::ResetTrip { trip_id }).unwrap();
    }
    for name in [
        "separator_pressure",
        "charge_oil_flow",
        "feed_furnace_outlet",
    ] {
        let loop_id = loop_id(&engine, name);
        let mode = ControlMode::Auto;
        engine
            .apply(Command::SetControllerMode { loop_id, mode })
            .unwrap();
    }
    let s = run(&mut engine, 40);
    assert!(!tripped(&s, "bed_high") && !tripped(&s, "loop_pressure_low"));
    assert!(separator_bar(&s) > 100.0, "{}", separator_bar(&s));
}

/// The feed furnace asked for 400 °C, 15 K more than it holds, and the plant left
/// alone (M91.7, docs/DESIGN.md §88.7): the bed trips, and 13 minutes later the
/// loop is down at the flare's pressure, its compressor still running and drawing a
/// little flare gas back through the open vent. The more it draws the harder it
/// pulls, and on one tick that small backflow is no longer an answer: the next
/// stands eight times higher. The re-solves have to get there (from then on the
/// loop swings between the two). Newton only: the re-solves are the engine's.
#[test]
fn slow_the_vented_loop_tips_over_to_drawing_the_flare_back() {
    let mut engine = plant(PLANT, "newton");
    run(&mut engine, 240);
    set_outlet(&mut engine, "feed_furnace_outlet", 400.0);
    let mut s = run(&mut engine, 2920);
    assert!(tripped(&s, "bed_high") && separator_bar(&s) < 1.1);
    let (mut from, mut to) = (0.0, -flow(&s, "vent_line"));
    for _ in 0..40 {
        if to > 3.0 * f64::max(from, 0.004) {
            break;
        }
        s = run(&mut engine, 1);
        (from, to) = (to, -flow(&s, "vent_line"));
    }
    println!("tick {}: {from:.5} to {to:.5} kg/s", s.tick);
    assert!((0.004..0.006).contains(&from), "{from}");
    assert!((to - 0.0392).abs() < 0.001, "{to}");
}
