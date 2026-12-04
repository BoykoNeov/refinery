//! M89.3 — the plant: `scenarios/crude_unit_pressure.toml` (docs/DESIGN.md
//! §86.3; plan `docs/plans/column-pressure-from-physics.md`, 1b.3). The
//! overfill plant (M75.4) with its pressure from physics: a PI loop on the
//! column's top pressure floods or frees its condenser's tubes (M89.1), the
//! condenser on 1 000 kg/s of cooling water rated in zones (M89.2), 15 % to
//! spare (the user's choice, 2026-12-04, from the measured trial in §86.3).
//!
//! Its stories, each on both solvers (one test per solver, so the halves run
//! in parallel): what its spare holds and what beats it; the water lost and
//! restored; winter water; the feed halved, the furnace's firing following
//! it or held; the pressure loop in manual. The books close every tick of
//! each.

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlMode, ControlledValue, LoopId, NodeKind};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::traits::{ColumnPressureLevel, CondenserRating};
use refinery_core::units::{Kelvin, KgPerSec};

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

/// **The plant rests where the plant without its feed loops rests** (the
/// tests' fixture at 15 %, M89.1's and M89.2's: the overfill plant with the
/// pressure loop and the water, its feed set by its lines alone — the plant
/// the margin's trial ran on, §86.3). The feed valve and its loop pass the
/// same crude, and the furnace's loop starts from the same 20 MW, so for ten
/// minutes from load the crude, the column's pressure and its loop's share
/// stay with the fixture's; the furnace's outlet parts only as the fixture's
/// drifts down off 355 °C while the loop holds it there. It runs at the levels
/// it declares, `"controlled"` and the zones, the condenser's share free at
/// load the loop's rest, `1/1.15` written in full.
#[test]
fn slow_the_plant_rests_where_the_plant_without_feed_loops_rests() {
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
    let outlet = |s: &Snapshot| {
        s.nodes
            .iter()
            .find(|n| n.name == "furnace")
            .unwrap()
            .temperature_k
    };
    let mut worst = [0.0_f64; 4];
    for tick in 1..=6000 {
        let a = run(&mut shipped, 1);
        let b = run(&mut fixture, 1);
        let gaps = [
            (flow(&a, "charge_line") - flow(&b, "crude_line")).abs(),
            (pressure(&shipped) - pressure(&fixture)).abs(),
            (a.controls[0].output - b.controls[0].output).abs(),
            (outlet(&a) - outlet(&b)).abs(),
        ];
        for (w, g) in worst.iter_mut().zip(gaps) {
            *w = w.max(g);
        }
        if tick == 600 {
            println!("M89_3 rest, the first minute: crude {:.2e} kg/s, pressure {:.2} Pa, share {:.2e}, outlet {:.3} K", worst[0], worst[1], worst[2], worst[3]);
            assert!(worst[3] < 0.6, "outlet {}", worst[3]);
        }
    }
    println!(
        "M89_3 rest, ten minutes: crude {:.2e} kg/s, pressure {:.2} Pa, share {:.2e}, outlet {:.3} K (ours {:.2} °C, the fixture's {:.2} °C)",
        worst[0],
        worst[1],
        worst[2],
        worst[3],
        outlet(&shipped.snapshot()) - 273.15,
        outlet(&fixture.snapshot()) - 273.15
    );
    assert!(worst[0] < 0.01, "crude {}", worst[0]);
    assert!(worst[1] < 10.0, "pressure {}", worst[1]);
    assert!(worst[2] < 0.01, "share {}", worst[2]);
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

/// The plant's loops, as the file declares them.
const PRESSURE_LOOP: LoopId = LoopId(0);
const CHARGE_LOOP: LoopId = LoopId(1);
const OUTLET_LOOP: LoopId = LoopId(2);
/// The crude the charge loop holds at rest [kg/s].
const CHARGE: f64 = 103.5692;
/// The furnace loop's outlet [K]: 355 °C.
const OUTLET: f64 = 628.15;

fn loop_output(engine: &Engine, id: LoopId) -> f64 {
    engine.snapshot().controls[id.0 as usize].output
}

fn furnace_outlet(engine: &Engine) -> f64 {
    let s = engine.snapshot();
    s.nodes
        .iter()
        .find(|n| n.name == "furnace")
        .unwrap()
        .temperature_k
}

/// What a feed-halved run read: the pressure's lowest [Pa], the furnace's
/// outlet at its hottest [K], the coil at its hottest [K], the pressure
/// loop's share at rest and at the end, the furnace loop's output at the end.
struct Halved {
    lowest: f64,
    hottest_outlet: f64,
    hottest_coil: f64,
    rest_share: f64,
    end_share: f64,
    end_firing: f64,
    end_outlet: f64,
}

/// The feed halved from rest (100 ticks) by the charge loop's setpoint, the
/// furnace loop in AUTO (`follows`) or put in MANUAL first, its output held;
/// 20 minutes. Every tick: the books close; past two minutes the charge
/// holds its half within 0.01 kg/s, its valve trimming by less than 1e-5 a
/// tick.
fn feed_halved(solver: &str, follows: bool) -> Halved {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let rest_share = output(&engine);
    let mut closed = Closed::of(&engine);
    if !follows {
        engine
            .apply(Command::SetControllerMode {
                loop_id: OUTLET_LOOP,
                mode: ControlMode::Manual,
            })
            .unwrap();
    }
    let firing = loop_output(&engine, OUTLET_LOOP);
    engine
        .apply(Command::SetSetpoint {
            loop_id: CHARGE_LOOP,
            value: ControlledValue::Flow {
                kg_per_s: KgPerSec(CHARGE / 2.0),
            },
        })
        .unwrap();
    let (mut lowest, mut hottest_outlet, mut hottest_coil) = (SET, 0.0_f64, 0.0_f64);
    let mut valve = loop_output(&engine, CHARGE_LOOP);
    // The valve's largest step a tick past two minutes: a trim as the line
    // downstream warms or cools, never the shut-open flapping of a loop
    // tuned past its tick (0.01 per kg/s did, §86.3).
    let mut trim = 0.0_f64;
    for tick in 1..=12000 {
        closed.tick(&mut engine);
        lowest = lowest.min(pressure(&engine));
        hottest_outlet = hottest_outlet.max(furnace_outlet(&engine));
        hottest_coil = hottest_coil.max(coil(&engine));
        let opening = loop_output(&engine, CHARGE_LOOP);
        if tick > 1200 {
            let charge = flow(&engine.snapshot(), "charge_line");
            assert!(
                (charge - CHARGE / 2.0).abs() < 0.01,
                "tick {tick}: {charge}"
            );
            trim = trim.max((opening - valve).abs());
        }
        valve = opening;
        if !follows {
            assert_eq!(loop_output(&engine, OUTLET_LOOP), firing, "tick {tick}");
        }
    }
    closed.check("feed halved");
    assert!(trim < 1e-5, "the valve trims {trim} a tick");
    let read = Halved {
        lowest,
        hottest_outlet,
        hottest_coil,
        rest_share,
        end_share: output(&engine),
        end_firing: loop_output(&engine, OUTLET_LOOP),
        end_outlet: furnace_outlet(&engine),
    };
    let p = pressure(&engine);
    println!(
        "M89_3 {solver} feed halved, firing {}: valve {valve:.4} (trim at most {trim:.1e} a tick), lowest {:.4} bar, 20 min {:.4} bar, share {rest_share:.4} -> {:.4}, outlet at most {:.2} °C, at 20 min {:.2} °C, coil at most {:.1} °C, firing {firing:.4} -> {:.4} of 40 MW, books {:.2e} kg/s {:.2} W",
        if follows { "following" } else { "held" },
        lowest / 1e5,
        p / 1e5,
        read.end_share,
        hottest_outlet - 273.15,
        furnace_outlet(&engine) - 273.15,
        hottest_coil - 273.15,
        read.end_firing,
        closed.worst.0,
        closed.worst.1
    );
    assert!((p - SET).abs() < HELD_PA, "{p}");
    read
}

/// **The feed halved, the firing following it**: the charge loop's setpoint
/// to half, the furnace loop in AUTO. Less vapour reaches the condenser, so
/// the pressure dips below its set and the pressure loop floods tubes to hold
/// it; the furnace, its crude halved, runs hot at first, and its loop brings
/// the firing down to about half and its outlet back to 355 °C — 5.5 K over at
/// most (DESIGN §86.3's tuning).
fn feed_follows(solver: &str) {
    let read = feed_halved(solver, true);
    assert!(read.lowest < SET - 1000.0, "{}", read.lowest);
    assert!(read.end_share < read.rest_share - 0.2, "{}", read.end_share);
    assert!(read.end_firing < 0.3, "{}", read.end_firing);
    assert!(
        read.hottest_outlet < OUTLET + 7.0,
        "{}",
        read.hottest_outlet
    );
    assert!(
        (read.end_outlet - OUTLET).abs() < 0.5,
        "{}",
        read.end_outlet
    );
}

#[test]
fn slow_the_feed_halved_the_firing_following_newton() {
    feed_follows("newton");
}

#[test]
fn slow_the_feed_halved_the_firing_following_simple() {
    feed_follows("simple");
}

/// **The feed halved, the firing held** — a fault spreading: the furnace loop
/// in MANUAL, its firing where it was, the crude halved through it. The
/// furnace's outlet climbs some 65 K in 20 minutes (its coil still far below
/// its 550 °C limit), the column takes a feed that hot, and its pressure loop
/// still holds the set, flooding fewer tubes than with the firing following.
fn feed_firing_held(solver: &str) {
    let read = feed_halved(solver, false);
    let followed = feed_halved(solver, true);
    assert!(
        read.hottest_outlet > OUTLET + 60.0,
        "{}",
        read.hottest_outlet
    );
    assert!(read.hottest_coil < 273.15 + 450.0, "{}", read.hottest_coil);
    assert!(
        read.end_share > followed.end_share + 0.02,
        "{} against {}",
        read.end_share,
        followed.end_share
    );
}

#[test]
fn slow_the_feed_halved_the_firing_held_newton() {
    feed_firing_held("newton");
}

#[test]
fn slow_the_feed_halved_the_firing_held_simple() {
    feed_firing_held("simple");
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
                loop_id: PRESSURE_LOOP,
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
