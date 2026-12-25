//! M92.4e: the first standalone hydrocracker with its hydrogen IN its oil,
//! `scenarios/hydrocracker_mixed.toml` (docs/DESIGN.md §89.12): three beds, cold
//! recycle gas between them, methane in the makeup.
//!
//! 1. the calm day, and the purge shut: the recycle dirtier, the makeup smaller,
//!    the oil a little less cracked;
//! 2. the quenches lost: the third bed climbs to its trip, the loop vents, the oil
//!    and the furnace stop, and the bed turns;
//! 3. the makeup lost: the pressure falls to its own trip, and the gas left goes
//!    round and cools the beds.
//!
//! The two losses are run on the second layout too (`hydrocracker_mixed_hot_gas_plant.rs`).

use refinery_core::graph::{ControlMode, NodeKind, TripState};
use refinery_core::snapshot::{Command, EdgeSnapshot, NodeSnapshot, Snapshot};
use refinery_core::Engine;

pub(crate) const PLANT: &str = include_str!("../../../scenarios/hydrocracker_mixed.toml");
const KELVIN: f64 = 273.15;
/// One minute of ticks (`dt = 0.5 s`).
pub(crate) const MINUTE: u32 = 120;
const VGO: usize = 0;
const HYDROGEN: usize = 4;
const MOLAR_MASS: [f64; 6] = [0.40, 0.20, 0.11, 0.05, 0.002016, 0.016043];

pub(crate) fn plant(src: &str, solver: &str) -> Engine {
    let src = src.replace("flow = \"newton\"", &format!("flow = \"{solver}\""));
    refinery_scenarios::build_engine(&refinery_scenarios::load_str(&src).unwrap()).unwrap()
}

pub(crate) fn node<'a>(s: &'a Snapshot, name: &str) -> &'a NodeSnapshot {
    s.nodes.iter().find(|n| n.name == name).unwrap()
}

pub(crate) fn edge<'a>(s: &'a Snapshot, name: &str) -> &'a EdgeSnapshot {
    s.edges.iter().find(|e| e.name == name).unwrap()
}

pub(crate) fn flow(s: &Snapshot, name: &str) -> f64 {
    edge(s, name).stream.mass_flow.value()
}

/// A bed's own temperature [°C].
pub(crate) fn bed_c(s: &Snapshot, name: &str) -> f64 {
    match &node(s, name).kind {
        NodeKind::BedReactor { bed, .. } => bed.temperature.value() - KELVIN,
        other => panic!("{name} is {other:?}"),
    }
}

/// Hydrogen's share of the recycle gas [mol%].
pub(crate) fn purity(s: &Snapshot) -> f64 {
    let moles = |c: usize| edge(s, "gas_line").stream.composition.fractions()[c] / MOLAR_MASS[c];
    100.0 * moles(HYDROGEN) / (0..6).map(moles).sum::<f64>()
}

/// The feed's share left uncracked in the oil that leaves the third bed.
pub(crate) fn uncracked(s: &Snapshot) -> f64 {
    let y = edge(s, "reactor_outlet").stream.composition.fractions();
    y[VGO] / y[..4].iter().sum::<f64>()
}

pub(crate) fn drum_bar(s: &Snapshot) -> f64 {
    node(s, "drum").pressure_pa / 1e5
}

pub(crate) fn tripped(s: &Snapshot, name: &str) -> bool {
    let trip = s.trips.iter().find(|t| t.name == name).unwrap();
    matches!(trip.state, TripState::Tripped { .. })
}

pub(crate) fn run(engine: &mut Engine, ticks: u32) -> Snapshot {
    for tick in 0..ticks {
        engine.tick().unwrap_or_else(|e| panic!("tick {tick}: {e}"));
    }
    engine.snapshot()
}

pub(crate) fn shut(engine: &mut Engine, valve: &str, held_by: Option<&str>) {
    let s = engine.snapshot();
    if let Some(name) = held_by {
        let loop_id = s.controls.iter().find(|c| c.name == name).unwrap().id;
        engine
            .apply(Command::SetControllerMode {
                loop_id,
                mode: ControlMode::Manual,
            })
            .unwrap();
    }
    engine
        .apply(Command::SetValveOpening {
            node: node(&s, valve).id,
            opening: 0.0,
        })
        .unwrap();
}

/// The quench loops read the drum their cold gas comes from until it flows.
#[test]
fn the_quench_is_read_off_the_drum_before_it_flows() {
    let s = plant(PLANT, "newton").snapshot();
    let quench = |name: &str| {
        let c = s.controls.iter().find(|c| c.name == name).unwrap();
        c.quench.unwrap()
    };
    for name in ["bed2_temperature", "bed3_temperature"] {
        let reading = quench(name);
        assert_eq!(reading.quench_k.value(), 33.0 + KELVIN, "{name}");
        assert!((reading.joins_k.value() - 400.0 - KELVIN).abs() < 1e-9);
    }
}

/// The calm day beside the same plant with its purge shut from the start,
/// thirty minutes of each.
#[test]
fn slow_a_shut_purge_saves_makeup_and_dirties_the_recycle() {
    let settle = |purge: bool| {
        let mut engine = plant(PLANT, "newton");
        if !purge {
            shut(&mut engine, "purge_valve", None);
        }
        run(&mut engine, 30 * MINUTE)
    };
    let (open, closed) = std::thread::scope(|scope| {
        let open = scope.spawn(|| settle(true));
        (open.join().unwrap(), settle(false))
    });
    for s in [&open, &closed] {
        println!(
            "{:.2} mol% hydrogen, makeup {:.3} kg/s, uncracked {:.4}, beds {:.2} {:.2} {:.2}",
            purity(s),
            flow(s, "makeup_line"),
            uncracked(s),
            bed_c(s, "bed1"),
            bed_c(s, "bed2"),
            bed_c(s, "bed3")
        );
        assert!((drum_bar(s) - 150.0).abs() < 0.1);
        assert!((bed_c(s, "bed2") - 400.0).abs() < 0.1);
        assert!((bed_c(s, "bed3") - 400.0).abs() < 0.1);
        assert!(flow(s, "quench_line2") > 0.3 && flow(s, "quench_line3") > 0.5);
    }
    assert!((uncracked(&open) - 0.389).abs() < 0.005);
    assert!((purity(&open) - 84.5).abs() < 0.3);
    assert!((purity(&open) - purity(&closed) - 3.0).abs() < 0.5);
    let makeup = |s| flow(s, "makeup_line");
    assert!((makeup(&open) - makeup(&closed) - 0.6).abs() < 0.05);
    assert!((0.002..0.02).contains(&(uncracked(&closed) - uncracked(&open))));
}

/// Both quenches shut and stuck, the beds born near where the loss
/// has taken them after eight minutes, to spare the test the climb.
pub(crate) fn the_quenches_lost(src: &str, solver: &str) {
    let born = |src: &str, volume: &str, at: &str| {
        let from = format!("catalyst_volume_m3 = {volume}\nbed_temperature_c = 400.0");
        let to = format!("catalyst_volume_m3 = {volume}\nbed_temperature_c = {at}");
        assert!(src.contains(&from));
        src.replacen(&from, &to, 1)
    };
    let hot = born(&born(src, "30.0", "412.0"), "35.0", "419.0");
    let mut engine = plant(&hot, solver);
    shut(&mut engine, "quench_valve2", Some("quench_flow2"));
    shut(&mut engine, "quench_valve3", Some("quench_flow3"));
    let mut ticks = 0;
    while !tripped(&engine.snapshot(), "bed3_high") {
        run(&mut engine, 1);
        ticks += 1;
        assert!(
            ticks < 3 * MINUTE,
            "{:.2}",
            bed_c(&engine.snapshot(), "bed3")
        );
    }
    let at = bed_c(&engine.snapshot(), "bed3");
    println!("{solver}: tripped after {ticks} ticks at {at:.3} °C");
    let mut hottest = at;
    let mut s = engine.snapshot();
    for _ in 0..MINUTE + MINUTE / 2 {
        s = run(&mut engine, 1);
        hottest = hottest.max(bed_c(&s, "bed3"));
    }
    println!(
        "hottest {hottest:.3}, now {:.3}, drum {:.1} bar",
        bed_c(&s, "bed3"),
        drum_bar(&s)
    );
    assert!(hottest < 421.0, "{hottest}");
    assert!(bed_c(&s, "bed3") < hottest - 0.1);
    assert!(drum_bar(&s) < 110.0 && flow(&s, "vent_line") > 1.0);
    assert!(flow(&s, "charge_line").abs() < 1e-6);
    // Gas alone over the catalyst: nothing left to crack.
    assert_eq!(node(&s, "bed1").reaction_heat_w, Some(0.0));
}

#[test]
fn slow_the_quenches_lost_trip_the_third_bed_newton() {
    the_quenches_lost(PLANT, "newton");
}

#[test]
fn slow_the_quenches_lost_trip_the_third_bed_simple() {
    the_quenches_lost(PLANT, "simple");
}

pub(crate) fn the_makeup_lost(src: &str, solver: &str, ticks: u32) {
    let mut engine = plant(src, solver);
    shut(&mut engine, "makeup_valve", Some("loop_pressure"));
    let mut fired = 0;
    while !tripped(&engine.snapshot(), "loop_pressure_low") {
        run(&mut engine, 1);
        fired += 1;
        assert!(
            fired < 3 * MINUTE,
            "{:.1} bar",
            drum_bar(&engine.snapshot())
        );
    }
    let hot = engine.snapshot();
    let s = run(&mut engine, ticks);
    println!(
        "{solver}: tripped after {fired} ticks; then {:.1} bar, recycle {:.2} kg/s, bed 1 {:.1} °C",
        drum_bar(&s),
        flow(&s, "discharge_line"),
        bed_c(&s, "bed1")
    );
    assert!(["bed1_high", "bed2_high", "bed3_high"]
        .iter()
        .all(|t| !tripped(&s, t)));
    assert!(drum_bar(&s) > 75.0 && drum_bar(&s) < 100.0);
    assert!(flow(&s, "discharge_line") > 6.0, "the gas goes on round");
    assert!(flow(&s, "charge_line").abs() < 1e-6);
    for bed in ["bed1", "bed2", "bed3"] {
        assert!(bed_c(&s, bed) < bed_c(&hot, bed), "{bed}");
    }
}

#[test]
fn slow_the_makeup_lost_cools_the_beds_newton() {
    the_makeup_lost(PLANT, "newton", 5 * MINUTE);
}

#[test]
fn slow_the_makeup_lost_cools_the_beds_simple() {
    the_makeup_lost(PLANT, "simple", MINUTE);
}
