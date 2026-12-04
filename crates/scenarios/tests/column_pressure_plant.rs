//! M89.3 — the plant: `scenarios/crude_unit_pressure.toml` (docs/DESIGN.md
//! §86.3; plan `docs/plans/column-pressure-from-physics.md`, 1b.3). The
//! overfill plant (M75.4) with its pressure from physics: a PI loop on the
//! column's top pressure floods or frees its condenser's tubes (M89.1), the
//! condenser on 1 000 kg/s of cooling water rated in zones (M89.2), 15 % to
//! spare (the user's choice, 2026-12-04, from the measured trial in §86.3).
//!
//! Its stories, each on both solvers (one test per solver, so the halves run
//! in parallel): what its spare holds and what beats it; the water lost and
//! restored; winter water; the feed cut; the loop in manual. The books close
//! every tick of each.

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlMode, LoopId, NodeKind};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::traits::{ColumnPressureLevel, CondenserRating};
use refinery_core::units::{Kelvin, KgPerSec, Pascal, Watt};

use crate::column_cooling_water::zoned;
use crate::column_empty::{engine_of, holdup, reading, run, state, Books};
use crate::column_relief::SET;
use crate::product_pumps::on_solver;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_pressure.toml");
/// The plant's water: its inlet [K] and its flow [kg/s].
const T_IN: f64 = 308.15;
const WATER: f64 = 1000.0;
/// The condenser's spare, `margin`: the loop rests at `1/(1 + margin)` free.
const MARGIN: f64 = 0.15;
/// "Held": the pressure back within this of its set [Pa] after five minutes.
const HELD_PA: f64 = 100.0;
/// The relief's set [Pa] (the plant's `column_psv`).
const RELIEF: f64 = 3.52e5;

fn engine(solver: &str) -> Engine {
    engine_of(&on_solver(PLANT, solver)).unwrap()
}

fn pressure(engine: &Engine) -> f64 {
    reading(&engine.snapshot()).condenser.unwrap().pressure_pa
}

fn output(engine: &Engine) -> f64 {
    engine.snapshot().controls[0].output
}

fn column(engine: &Engine) -> refinery_core::graph::NodeId {
    engine.graph.find_node("column").unwrap()
}

fn flow(s: &Snapshot, pipe: &str) -> f64 {
    s.edges
        .iter()
        .find(|e| e.name == pipe)
        .unwrap()
        .stream
        .mass_flow
        .value()
}

/// The furnace's coil temperature [K].
fn coil(engine: &Engine) -> f64 {
    let node = engine.graph.find_node("furnace").unwrap();
    match &engine.graph.node(node).kind {
        NodeKind::Furnace { coil, .. } => coil.temperature.value(),
        _ => unreachable!("the furnace"),
    }
}

/// A run that closes the column's books every tick and keeps the worst.
struct Closed {
    books: Books,
    worst: (f64, f64),
}

impl Closed {
    fn of(engine: &Engine) -> Self {
        Self {
            books: Books::of(engine),
            worst: (0.0, 0.0),
        }
    }

    fn tick(&mut self, engine: &mut Engine) {
        let before = state(engine);
        run(engine, 1);
        let (mass, heat) = self.books.close(engine, &before);
        self.worst = (self.worst.0.max(mass.abs()), self.worst.1.max(heat.abs()));
    }

    fn check(&self, story: &str) {
        assert!(
            self.worst.0 < 1e-8 && self.worst.1 < 20.0,
            "{story}: books {:?}",
            self.worst
        );
    }
}

/// A water fault, applied by its command.
#[derive(Clone, Copy, Debug)]
enum Water {
    /// The inlet this many kelvin warmer than the plant's 35 °C.
    Warmer(f64),
    /// This share of the plant's flow.
    Share(f64),
}

fn water(engine: &mut Engine, fault: Water) {
    let node = column(engine);
    let command = match fault {
        Water::Warmer(k) => Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(T_IN + k),
        },
        Water::Share(share) => Command::SetCoolingWaterFlow {
            node,
            flow: KgPerSec(share * WATER),
        },
    };
    engine.apply(command).unwrap();
}

/// **The shipped plant is the tests' plant at 15 %** (M89.1's and M89.2's
/// fixture, the overfill plant with the loop and the water, its margin 0.15):
/// 30 ticks node for node, edge for edge, loop for loop, to the bit — the
/// file's `initial_output` is `1/1.15` written in full, and nothing else in
/// it moved. It runs at the levels it declares, `"controlled"` and the zones,
/// the condenser's share free at load the loop's rest.
#[test]
fn the_shipped_plant_is_the_tests_plant_at_fifteen_percent() {
    let mut shipped = engine("newton");
    let fixture_src = zoned(WATER, "auto").replace(
        "condenser_limit = { margin = 0.25,",
        "condenser_limit = { margin = 0.15,",
    );
    let fixture_src = fixture_src.replace(
        &format!("initial_output = {}", 1.0 / 1.25),
        &format!("initial_output = {}", 1.0 / (1.0 + MARGIN)),
    );
    assert!(fixture_src.contains("margin = 0.15,"));
    let mut fixture = engine_of(&fixture_src).unwrap();
    let declared = holdup(&shipped).condenser.unwrap();
    assert_eq!(declared.declared, ColumnPressureLevel::Controlled);
    assert_eq!(declared.free_share, 1.0 / (1.0 + MARGIN));
    assert_eq!(declared.water_flow, Some(KgPerSec(WATER)));
    for tick in 1..=30 {
        let a = run(&mut shipped, 1);
        let b = run(&mut fixture, 1);
        let json =
            |s: &Snapshot| serde_json::to_string(&(&s.nodes, &s.edges, &s.controls)).unwrap();
        assert_eq!(json(&a), json(&b), "tick {tick}");
    }
    let c = reading(&shipped.snapshot()).condenser.unwrap();
    assert_eq!(c.level, None, "runs at the level it declares");
    assert_eq!(c.water.unwrap().rating, CondenserRating::Zones);
}

/// **At rest the plant holds its set**: a minute, the column within 10 Pa of
/// 1.8 bar every tick, the loop near its rest `1/1.15`.
#[test]
fn at_rest_the_plant_holds_its_set() {
    let mut engine = engine("newton");
    for tick in 1..=600 {
        run(&mut engine, 1);
        let p = pressure(&engine);
        assert!((p - SET).abs() <= 10.0, "tick {tick}: {p}");
    }
    let u = output(&engine);
    assert!((u - 1.0 / (1.0 + MARGIN)).abs() < 0.01, "{u}");
}

/// One water fault from rest (100 ticks), five minutes under the loop:
/// (peak, the pressure at five minutes [Pa], the loop's output there).
fn fault_run(solver: &str, fault: Water) -> (f64, f64, f64) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let mut closed = Closed::of(&engine);
    water(&mut engine, fault);
    let mut peak = SET;
    for _ in 1..=3000 {
        closed.tick(&mut engine);
        peak = peak.max(pressure(&engine));
    }
    closed.check(&format!("{fault:?}"));
    let (p, u) = (pressure(&engine), output(&engine));
    println!(
        "M89_3 {solver} {fault:?}: peak {:.4} bar, 5 min {:.4} bar, output {u:.4}, books {:.2e} kg/s {:.2} W",
        peak / 1e5,
        p / 1e5,
        closed.worst.0,
        closed.worst.1
    );
    (peak, p, u)
}

/// Held: back within `HELD_PA` of the set, the loop short of fully free.
fn assert_held(solver: &str, fault: Water) {
    let (peak, p, u) = fault_run(solver, fault);
    assert!(peak > SET + 100.0, "{fault:?}: it moved, {peak}");
    assert!((p - SET).abs() < HELD_PA, "{fault:?}: {p}");
    assert!(u < 1.0, "{fault:?}: {u}");
}

/// Beaten: the loop fully free and the pressure settled above its set by
/// more than `above` [Pa], below the relief.
fn assert_beaten(solver: &str, fault: Water, above: f64) {
    let (_, p, u) = fault_run(solver, fault);
    assert_eq!(u, 1.0, "{fault:?}");
    assert!(p > SET + above && p < RELIEF, "{fault:?}: {p}");
}

/// **Its spare holds warmer water to 10 K and is beaten past 15 K** (the
/// trial's ladder, DESIGN §86.3): water 10 K warmer, the loop frees tubes and
/// brings the column back; 15 K warmer, every tube free and the pressure
/// settled ~0.04 bar above its set.
fn warmer_water(solver: &str) {
    assert_held(solver, Water::Warmer(10.0));
    assert_beaten(solver, Water::Warmer(15.0), 2000.0);
}

#[test]
fn slow_its_spare_holds_warmer_water_newton() {
    warmer_water("newton");
}

#[test]
fn slow_its_spare_holds_warmer_water_simple() {
    warmer_water("simple");
}

/// **Its spare holds half the water and is beaten at a quarter**: half, the
/// loop frees tubes and brings the column back; a quarter, every tube free
/// and the pressure settled ~0.03 bar above its set.
fn less_water(solver: &str) {
    assert_held(solver, Water::Share(0.5));
    assert_beaten(solver, Water::Share(0.25), 2000.0);
}

#[test]
fn slow_its_spare_holds_half_the_water_newton() {
    less_water("newton");
}

#[test]
fn slow_its_spare_holds_half_the_water_simple() {
    less_water("simple");
}

/// **The water lost, then restored**: its cooling cut for a minute, the loop
/// frees every tube at once and the pressure climbs past the relief's set,
/// the relief venting to the flare; restored, the condenser takes the
/// pressure back and the loop, unwound, brings it to its set within five
/// minutes, the relief shut.
fn water_lost(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let node = column(&engine);
    let mut closed = Closed::of(&engine);
    engine
        .apply(Command::SetCondenserCooling { node, on: false })
        .unwrap();
    let mut vented = 0.0_f64;
    for _ in 1..=600 {
        closed.tick(&mut engine);
        vented = vented.max(flow(&engine.snapshot(), "flare_header"));
    }
    let lost = pressure(&engine);
    assert_eq!(output(&engine), 1.0);
    engine
        .apply(Command::SetCondenserCooling { node, on: true })
        .unwrap();
    let mut lowest = f64::MAX;
    for _ in 1..=3000 {
        closed.tick(&mut engine);
        lowest = lowest.min(pressure(&engine));
    }
    closed.check("water lost");
    let (back, u) = (pressure(&engine), output(&engine));
    let shut = flow(&engine.snapshot(), "flare_header");
    println!(
        "M89_3 {solver} water lost 60 s: {:.4} bar, vented up to {vented:.1} kg/s; restored 5 min: {:.4} bar (lowest {:.4}), output {u:.4}, flare {shut:.2e} kg/s, books {:.2e} kg/s {:.2} W",
        lost / 1e5,
        back / 1e5,
        lowest / 1e5,
        closed.worst.0,
        closed.worst.1
    );
    assert!(lost > RELIEF, "{lost}");
    assert!(vented > 1.0, "{vented}");
    assert!((back - SET).abs() < HELD_PA, "{back}");
    assert!(u < 1.0, "{u}");
    assert!(shut.abs() < 1e-6, "{shut}");
}

#[test]
fn slow_the_water_lost_and_restored_newton() {
    water_lost("newton");
}

#[test]
fn slow_the_water_lost_and_restored_simple() {
    water_lost("simple");
}

/// **Winter water**: the inlet at 1 °C, the condenser condenses more, the
/// pressure dips below its set — what M75's could not do (fork B) — and the
/// loop floods tubes to bring it back within five minutes.
fn winter(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let rest = output(&engine);
    let mut closed = Closed::of(&engine);
    let node = column(&engine);
    engine
        .apply(Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(274.15),
        })
        .unwrap();
    let mut lowest = SET;
    for _ in 1..=3000 {
        closed.tick(&mut engine);
        lowest = lowest.min(pressure(&engine));
    }
    closed.check("winter");
    let (p, u) = (pressure(&engine), output(&engine));
    println!(
        "M89_3 {solver} winter: lowest {:.4} bar, 5 min {:.4} bar, output {rest:.4} -> {u:.4}, books {:.2e} kg/s {:.2} W",
        lowest / 1e5,
        p / 1e5,
        closed.worst.0,
        closed.worst.1
    );
    assert!(lowest < SET - 100.0, "{lowest}");
    assert!((p - SET).abs() < HELD_PA, "{p}");
    assert!(u < rest - 0.1, "{u} against {rest}");
}

#[test]
fn slow_winter_water_newton() {
    winter("newton");
}

#[test]
fn slow_winter_water_simple() {
    winter("simple");
}

/// **The feed cut by 40 %, the firing with it**: the crude's supply down to
/// 12 bar — the lowest it takes, its 270 °C crude boiling below 11.9 bar — and
/// the furnace from 20 to 12 MW, so its outlet holds near its 355 °C and the
/// story stays the column's. Less vapour reaches the condenser, the pressure
/// dips below its set and the loop floods tubes to bring it back.
fn feed_cut(solver: &str) {
    let mut engine = engine(solver);
    let rest_flow = flow(&run(&mut engine, 100), "crude_line");
    let rest = output(&engine);
    let mut closed = Closed::of(&engine);
    let source = engine.graph.find_node("crude_source").unwrap();
    let furnace = engine.graph.find_node("furnace").unwrap();
    engine
        .apply(Command::SetReservoirPressure {
            node: source,
            pressure: Pascal(12.0e5),
        })
        .unwrap();
    engine
        .apply(Command::SetFurnaceDuty {
            node: furnace,
            duty: Watt(12.0e6),
        })
        .unwrap();
    let (mut lowest, mut hottest) = (SET, 0.0_f64);
    for _ in 1..=6000 {
        closed.tick(&mut engine);
        lowest = lowest.min(pressure(&engine));
        hottest = hottest.max(coil(&engine));
    }
    closed.check("feed cut");
    let cut_flow = flow(&engine.snapshot(), "crude_line");
    let (p, u) = (pressure(&engine), output(&engine));
    println!(
        "M89_3 {solver} feed cut: crude {rest_flow:.2} -> {cut_flow:.2} kg/s, lowest {:.4} bar, 10 min {:.4} bar, output {rest:.4} -> {u:.4}, coil at most {:.1} °C, books {:.2e} kg/s {:.2} W",
        lowest / 1e5,
        p / 1e5,
        hottest - 273.15,
        closed.worst.0,
        closed.worst.1
    );
    let share = cut_flow / rest_flow;
    assert!((0.55..0.65).contains(&share), "{share}");
    assert!(lowest < SET - 1000.0, "{lowest}");
    assert!((p - SET).abs() < HELD_PA, "{p}");
    assert!(u < rest - 0.15, "{u} against {rest}");
    assert!(hottest < 273.15 + 400.0, "{hottest}");
}

#[test]
fn slow_the_feed_cut_newton() {
    feed_cut("newton");
}

#[test]
fn slow_the_feed_cut_simple() {
    feed_cut("simple");
}

/// **In manual the share stays where it was**: the loop put in MANUAL at
/// rest, its output held; water 10 K warmer — which the loop holds in AUTO —
/// takes the pressure up and it stays up; back in AUTO, the loop takes over
/// without a bump and brings the column back to its set.
fn manual(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let mut closed = Closed::of(&engine);
    let mode = |engine: &mut Engine, mode| {
        engine
            .apply(Command::SetControllerMode {
                loop_id: LoopId(0),
                mode,
            })
            .unwrap()
    };
    mode(&mut engine, ControlMode::Manual);
    let held = output(&engine);
    water(&mut engine, Water::Warmer(10.0));
    for tick in 1..=3000 {
        closed.tick(&mut engine);
        assert_eq!(output(&engine), held, "tick {tick}");
    }
    let off = pressure(&engine);
    mode(&mut engine, ControlMode::Auto);
    closed.tick(&mut engine);
    let first = output(&engine);
    for _ in 1..=3000 {
        closed.tick(&mut engine);
    }
    closed.check("manual");
    let (p, u) = (pressure(&engine), output(&engine));
    println!(
        "M89_3 {solver} manual: held {held:.4}, 5 min {:.4} bar; AUTO first {first:.4}, 5 min {:.4} bar, output {u:.4}, books {:.2e} kg/s {:.2} W",
        off / 1e5,
        p / 1e5,
        closed.worst.0,
        closed.worst.1
    );
    assert!(off > SET + 1000.0, "{off}");
    assert!(
        (first - held).abs() < 0.01,
        "a bump: {first} against {held}"
    );
    assert!((p - SET).abs() < HELD_PA, "{p}");
    assert!(u > held, "{u} against {held}");
}

#[test]
fn slow_in_manual_the_share_stays_newton() {
    manual("newton");
}

#[test]
fn slow_in_manual_the_share_stays_simple() {
    manual("simple");
}
