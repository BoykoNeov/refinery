//! M90.2 — the plant: `scenarios/crude_unit_overhead.toml` (docs/DESIGN.md
//! §87.2; plan `docs/plans/column-pressure-from-physics.md`, Level 3). The
//! pressure plant (M89.3, `crude_unit_pressure.toml`, untouched) measured
//! where a real crude unit measures it: the pressure loop holds the reflux
//! drum at 1.23 bar, and the column's top runs 0.57 bar above it (Ludwig
//! vol. 2, Table 11-14), at the pressure plant's 1.8 bar.
//!
//! Its stories, each on both solvers (one test per solver, so the halves run
//! in parallel): at rest beside the pressure plant; what its spare holds and
//! what beats it; the water lost and restored, the relief lifting with the
//! drop read (its vent taken off the line's vapour); winter water; the feed
//! halved, the gap closing as the vapour's square; the pressure loop in
//! manual; the pressure loop in manual on cold water, a vacuum at the drum;
//! every cap loads and runs. The books close every tick of each.

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlMode, ControlledValue, LoopId};
use refinery_core::snapshot::{Command, CondenserOperation, OverheadOperation, Snapshot};
use refinery_core::units::{Kelvin, KgPerSec};

use crate::column_empty::{engine_of, holdup, reading, run, state, Books};
use crate::column_relief::vent;
use crate::product_pumps::on_solver;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_overhead.toml");
const PRESSURE_PLANT: &str = include_str!("../../../scenarios/crude_unit_pressure.toml");
/// The drum's set [Pa]: the column's `pressure_bar`, the loop's setpoint.
const SET: f64 = 1.23e5;
/// The drop at rest [Pa], `overhead_drop_bar`.
const DROP: f64 = 0.57e5;
/// The top at rest [Pa]: the pressure plant's.
const TOP: f64 = SET + DROP;
/// The relief's set [Pa] (the plant's `column_psv`).
const RELIEF: f64 = 3.52e5;
/// The plant's water: its inlet [K] and its flow [kg/s].
const T_IN: f64 = 308.15;
/// The condenser's spare, `margin`: the loop rests at `1/(1 + margin)` free.
const MARGIN: f64 = 0.15;
/// "Held": the drum back within this of its set [Pa] after five minutes.
const HELD_PA: f64 = 100.0;
/// The plant's loops, as the file declares them.
const PRESSURE_LOOP: LoopId = LoopId(0);
const CHARGE_LOOP: LoopId = LoopId(1);
/// The crude the charge loop holds at rest [kg/s].
const CHARGE: f64 = 103.5692;
/// The slate's molar masses [kg/mol], as the file declares them.
const MOLAR_MASS: [f64; 6] = [0.095, 0.13, 0.17, 0.22, 0.3, 0.55];

fn engine_from(src: &str, solver: &str) -> Engine {
    engine_of(&on_solver(src, solver)).unwrap()
}

fn engine(solver: &str) -> Engine {
    engine_from(PLANT, solver)
}

fn condenser(s: &Snapshot) -> CondenserOperation {
    reading(s)
        .condenser
        .expect("the column declares its condenser")
}

fn overhead(s: &Snapshot) -> OverheadOperation {
    condenser(s).overhead.expect("the drop is read")
}

/// (the top's pressure, the drum's) [Pa].
fn pressures(engine: &Engine) -> (f64, f64) {
    let c = condenser(&engine.snapshot());
    let drum = c.overhead.map_or(c.pressure_pa, |o| o.drum_pressure_pa);
    (c.pressure_pa, drum)
}

fn drum(engine: &Engine) -> f64 {
    pressures(engine).1
}

fn output(engine: &Engine, id: LoopId) -> f64 {
    engine.snapshot().controls[id.0 as usize].output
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

/// The line's resistance by hand from one reading: `G = Δp·ρ/ṁ²`.
fn resistance(o: &OverheadOperation) -> f64 {
    o.drop_pa * o.line_density_kg_m3 / o.line_flow_kg_s.powi(2)
}

/// The line's law by hand on a reading, `G·ṁ²/ρ` [Pa].
fn by_hand(g: f64, o: &OverheadOperation) -> f64 {
    g * o.line_flow_kg_s.powi(2) / o.line_density_kg_m3
}

/// A run that closes the column's books every tick, keeps the worst, and
/// checks every tick that the drop is the top less the drum and the line's
/// law on the vapour it carries, on the resistance its first tick read.
struct Closed {
    books: Books,
    worst: (f64, f64),
    resistance: f64,
    worst_law: f64,
}

impl Closed {
    fn of(engine: &Engine) -> Self {
        Self {
            books: Books::of(engine),
            worst: (0.0, 0.0),
            resistance: resistance(&overhead(&engine.snapshot())),
            worst_law: 0.0,
        }
    }

    fn tick(&mut self, engine: &mut Engine) -> Snapshot {
        let before = state(engine);
        let s = run(engine, 1);
        let (mass, heat) = self.books.close(engine, &before);
        self.worst = (self.worst.0.max(mass.abs()), self.worst.1.max(heat.abs()));
        let c = condenser(&s);
        let o = c.overhead.expect("the drop is read");
        assert_eq!(o.drop_pa, c.pressure_pa - o.drum_pressure_pa);
        self.worst_law = self
            .worst_law
            .max((o.drop_pa - by_hand(self.resistance, &o)).abs());
        s
    }

    fn check(&self, story: &str) {
        assert!(
            self.worst.0 < 1e-8 && self.worst.1 < 20.0,
            "{story}: books {:?}",
            self.worst
        );
        assert!(self.worst_law < 0.5, "{story}: the law {}", self.worst_law);
    }
}

/// **At rest the drum holds its set and the top runs where the pressure
/// plant's does**: twenty seconds beside the pressure plant, the drum within
/// 10 Pa of 1.23 bar, the top within 100 Pa of the pressure plant's top, the
/// drop within 0.5 % of 0.57 bar; the charge the same within 0.01 kg/s, the
/// feed valve where its loop rests in both. The vessel is the pressure
/// plant's: its design pressure on its top, 1.8 + 1.72 bar.
#[test]
fn at_rest_the_top_runs_where_the_pressure_plant_runs() {
    let mut ours = engine("newton");
    let mut theirs = engine_from(PRESSURE_PLANT, "newton");
    let declared = holdup(&ours).condenser.unwrap();
    assert!((declared.design_pressure.value() - (TOP + 1.72e5)).abs() < 1e-6);
    assert_eq!(
        declared.design_pressure,
        holdup(&theirs).condenser.unwrap().design_pressure
    );
    for tick in 1..=200 {
        let a = run(&mut ours, 1);
        let b = run(&mut theirs, 1);
        let (top, drum) = pressures(&ours);
        let o = overhead(&a);
        assert!((drum - SET).abs() <= 10.0, "tick {tick}: the drum {drum}");
        assert!(
            (top - condenser(&b).pressure_pa).abs() <= 100.0,
            "tick {tick}: the top {top}"
        );
        assert!(
            (o.drop_pa - DROP).abs() <= 0.005 * DROP,
            "tick {tick}: {}",
            o.drop_pa
        );
        assert!(
            (flow(&a, "charge_line") - flow(&b, "charge_line")).abs() < 0.01,
            "tick {tick}"
        );
    }
    let (u, v) = (output(&ours, CHARGE_LOOP), output(&theirs, CHARGE_LOOP));
    println!(
        "M90_2 rest: valve {u:.5} against {v:.5}, share {:.4}",
        output(&ours, PRESSURE_LOOP)
    );
    assert!((u - v).abs() < 1e-3, "{u} against {v}");
    let share = output(&ours, PRESSURE_LOOP);
    assert!((share - 1.0 / (1.0 + MARGIN)).abs() < 0.01, "{share}");
}

/// A water fault, applied by its command.
#[derive(Clone, Copy, Debug)]
enum Water {
    /// The inlet this many kelvin warmer than the plant's 35 °C.
    Warmer(f64),
}

fn water(engine: &mut Engine, fault: Water) {
    let node = column(engine);
    let Water::Warmer(k) = fault;
    engine
        .apply(Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(T_IN + k),
        })
        .unwrap();
}

/// One water fault from rest (100 ticks), five minutes under the loop:
/// (the drum's peak, the drum at five minutes [Pa], the loop's output there).
fn fault_run(solver: &str, fault: Water) -> (f64, f64, f64) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let mut closed = Closed::of(&engine);
    water(&mut engine, fault);
    let mut peak = SET;
    for _ in 1..=3000 {
        closed.tick(&mut engine);
        peak = peak.max(drum(&engine));
    }
    closed.check(&format!("{fault:?}"));
    let (top, d) = pressures(&engine);
    let u = output(&engine, PRESSURE_LOOP);
    println!(
        "M90_2 {solver} {fault:?}: drum peak {:.4} bar, 5 min drum {:.4} top {:.4} bar, output {u:.4}, law {:.3} Pa, books {:.2e} kg/s {:.2} W",
        peak / 1e5,
        d / 1e5,
        top / 1e5,
        closed.worst_law,
        closed.worst.0,
        closed.worst.1
    );
    (peak, d, u)
}

/// **Its spare holds water 10 K warmer and is beaten at 15 K** (the pressure
/// plant's ladder, §86.3, kept): 10 K, the loop frees tubes and brings the
/// drum back; 15 K, every tube free and the drum settled above its set.
fn warmer_water(solver: &str) {
    let (peak, d, u) = fault_run(solver, Water::Warmer(10.0));
    assert!(peak > SET + 100.0, "it moved: {peak}");
    assert!((d - SET).abs() < HELD_PA, "held: {d}");
    assert!(u < 1.0, "{u}");
    let (_, d, u) = fault_run(solver, Water::Warmer(15.0));
    assert_eq!(u, 1.0);
    assert!(d > SET + 2000.0 && d < RELIEF, "beaten: {d}");
}

#[test]
fn slow_its_spare_holds_warmer_water_newton() {
    warmer_water("newton");
}

#[test]
fn slow_its_spare_holds_warmer_water_simple() {
    warmer_water("simple");
}

/// The top's vapour [kg/s]: the top stage's moles a second at the molar mass
/// of the vapour the relief vents (the top's equilibrium vapour).
fn top_vapour_kg(s: &Snapshot) -> f64 {
    let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
    let op = node.column_operation.as_ref().unwrap();
    let w = vent(s).composition;
    let molar_mass = 1.0
        / w.fractions()
            .iter()
            .zip(MOLAR_MASS)
            .map(|(w, m)| w / m)
            .sum::<f64>();
    op.stage_vapour_mol_s[0] * molar_mass
}

/// **The water lost, then restored, the drop read through the lift**: its
/// cooling cut for two minutes (in one the top only reaches 3.51 bar), the
/// loop frees every tube and the top climbs
/// past the relief's set, the relief venting to the flare before the
/// condenser — so the line carries the top's vapour less the vent, and the
/// drop is that vapour's: at full lift the relief takes nearly all of it and
/// the drum stands at the top. Restored, the drum is back at its set within
/// ten minutes, the relief shut: slower than the pressure plant's five, as
/// the column refills the light ends it vented and its vapour, and the drop,
/// climb back with them.
fn water_lost(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let node = column(&engine);
    let mut closed = Closed::of(&engine);
    engine
        .apply(Command::SetCondenserCooling { node, on: false })
        .unwrap();
    let (mut vented, mut top_peak, mut worst_gap) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut at_peak = String::new();
    for tick in 1..=1200 {
        let s = closed.tick(&mut engine);
        let v = vent(&s).flow_kg_s;
        let o = overhead(&s);
        let top = condenser(&s).pressure_pa;
        let gap = (o.line_flow_kg_s + v - top_vapour_kg(&s)).abs();
        if v > vented {
            at_peak = format!(
                "tick {tick}: top {:.4} drum {:.4} bar, vent {v:.2} kg/s, line {:.2} kg/s, top vapour {:.2} kg/s, drop {:.4} bar",
                top / 1e5,
                o.drum_pressure_pa / 1e5,
                o.line_flow_kg_s,
                top_vapour_kg(&s),
                o.drop_pa / 1e5
            );
        }
        vented = vented.max(v);
        top_peak = top_peak.max(top);
        if v > 1.0 {
            worst_gap = worst_gap.max(gap / v);
        }
    }
    assert_eq!(output(&engine, PRESSURE_LOOP), 1.0);
    engine
        .apply(Command::SetCondenserCooling { node, on: true })
        .unwrap();
    let (mut lowest, mut five) = (f64::MAX, (0.0, 0.0));
    for tick in 1..=6000 {
        closed.tick(&mut engine);
        lowest = lowest.min(drum(&engine));
        if tick == 3000 {
            five = pressures(&engine);
        }
    }
    closed.check("water lost");
    let (top, d) = pressures(&engine);
    let shut = flow(&engine.snapshot(), "flare_header");
    println!(
        "M90_2 {solver} water lost 120 s: top peak {:.4} bar, vent at most {vented:.1} kg/s ({at_peak}), line + vent against the top's vapour within {:.3} of the vent; restored 5 min: drum {:.4} top {:.4} bar; 10 min: drum {:.4} (lowest {:.4}) top {:.4} bar, flare {shut:.2e} kg/s, law {:.3} Pa, books {:.2e} kg/s {:.2} W",
        top_peak / 1e5,
        worst_gap,
        five.1 / 1e5,
        five.0 / 1e5,
        d / 1e5,
        lowest / 1e5,
        top / 1e5,
        closed.worst_law,
        closed.worst.0,
        closed.worst.1
    );
    assert!(top_peak > RELIEF, "{top_peak}");
    assert!(vented > 1.0, "{vented}");
    // The vent comes off the line: what it carries and what the relief
    // takes are the top's vapour, within 1 % of the vent.
    assert!(worst_gap < 0.01, "{worst_gap}");
    assert!((d - SET).abs() < HELD_PA, "{d}");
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

/// **Winter water**: the inlet at 1 °C, the drum dips below its set and the
/// loop floods tubes to bring it back within five minutes.
fn winter(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let rest = output(&engine, PRESSURE_LOOP);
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
        lowest = lowest.min(drum(&engine));
    }
    closed.check("winter");
    let (top, d) = pressures(&engine);
    let u = output(&engine, PRESSURE_LOOP);
    println!(
        "M90_2 {solver} winter: drum lowest {:.4} bar, 5 min drum {:.4} top {:.4} bar, output {rest:.4} -> {u:.4}, law {:.3} Pa, books {:.2e} kg/s {:.2} W",
        lowest / 1e5,
        d / 1e5,
        top / 1e5,
        closed.worst_law,
        closed.worst.0,
        closed.worst.1
    );
    assert!(lowest < SET - 100.0, "{lowest}");
    assert!((d - SET).abs() < HELD_PA, "{d}");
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

/// **The feed halved, the gap closing**: the charge loop's setpoint to half,
/// the furnace loop following. Less vapour, so the drop falls as its square
/// (the line's law every tick) and the top falls toward the drum, which the
/// loop holds at its set by flooding tubes.
fn feed_halved(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let mut closed = Closed::of(&engine);
    engine
        .apply(Command::SetSetpoint {
            loop_id: CHARGE_LOOP,
            value: ControlledValue::Flow {
                kg_per_s: KgPerSec(CHARGE / 2.0),
            },
        })
        .unwrap();
    let mut lowest_drop = f64::MAX;
    for _ in 1..=12000 {
        let s = closed.tick(&mut engine);
        lowest_drop = lowest_drop.min(overhead(&s).drop_pa);
    }
    closed.check("feed halved");
    let (top, d) = pressures(&engine);
    let o = overhead(&engine.snapshot());
    println!(
        "M90_2 {solver} feed halved: drop lowest {:.4} bar, 20 min drop {:.4} bar (line {:.2} kg/s at {:.3} kg/m3), drum {:.4} top {:.4} bar, share {:.4}, law {:.3} Pa, books {:.2e} kg/s {:.2} W",
        lowest_drop / 1e5,
        o.drop_pa / 1e5,
        o.line_flow_kg_s,
        o.line_density_kg_m3,
        d / 1e5,
        top / 1e5,
        output(&engine, PRESSURE_LOOP),
        closed.worst_law,
        closed.worst.0,
        closed.worst.1
    );
    assert!((d - SET).abs() < HELD_PA, "{d}");
    assert!(o.drop_pa < 0.6 * DROP, "{}", o.drop_pa);
    assert!(top < TOP - 0.4 * DROP, "{top}");
}

#[test]
fn slow_the_feed_halved_the_gap_closing_newton() {
    feed_halved("newton");
}

#[test]
fn slow_the_feed_halved_the_gap_closing_simple() {
    feed_halved("simple");
}

fn set_mode(engine: &mut Engine, mode: ControlMode) {
    engine
        .apply(Command::SetControllerMode {
            loop_id: PRESSURE_LOOP,
            mode,
        })
        .unwrap();
}

/// **In manual the share stays where it was**: the loop put in MANUAL at
/// rest, water 10 K warmer takes the drum up and it stays up, the top above
/// it by the drop; back in AUTO, the loop takes over without a bump and
/// brings the drum back to its set.
fn manual(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let mut closed = Closed::of(&engine);
    set_mode(&mut engine, ControlMode::Manual);
    let held = output(&engine, PRESSURE_LOOP);
    water(&mut engine, Water::Warmer(10.0));
    for tick in 1..=3000 {
        closed.tick(&mut engine);
        assert_eq!(output(&engine, PRESSURE_LOOP), held, "tick {tick}");
    }
    let (off_top, off) = pressures(&engine);
    set_mode(&mut engine, ControlMode::Auto);
    closed.tick(&mut engine);
    let first = output(&engine, PRESSURE_LOOP);
    for _ in 1..=3000 {
        closed.tick(&mut engine);
    }
    closed.check("manual");
    let d = drum(&engine);
    println!(
        "M90_2 {solver} manual: held {held:.4}, 5 min drum {:.4} top {:.4} bar; AUTO first {first:.4}, 5 min drum {:.4} bar, law {:.3} Pa, books {:.2e} kg/s {:.2} W",
        off / 1e5,
        off_top / 1e5,
        d / 1e5,
        closed.worst_law,
        closed.worst.0,
        closed.worst.1
    );
    assert!(off > SET + 1000.0, "{off}");
    assert!(
        (first - held).abs() < 0.01,
        "a bump: {first} against {held}"
    );
    assert!((d - SET).abs() < HELD_PA, "{d}");
}

#[test]
fn slow_in_manual_the_share_stays_newton() {
    manual("newton");
}

#[test]
fn slow_in_manual_the_share_stays_simple() {
    manual("simple");
}

/// **In manual on cold water the drum falls toward a vacuum** (the floor the
/// drop raises, §87.1; DEFERRED C38): the loop in MANUAL at rest, the water
/// at 5 °C for twenty minutes. Nothing floods tubes, so the condenser takes
/// more than the column sends and the drum falls below one atmosphere (to
/// about 0.62 bar) while the top stays above it; the vapour thins, so the
/// drop grows past its rest (0.76 bar). The screen marks the drum's vacuum
/// untested, as the pressure plant's (C38).
fn cold_manual(solver: &str) {
    let mut engine = engine(solver);
    run(&mut engine, 100);
    let mut closed = Closed::of(&engine);
    set_mode(&mut engine, ControlMode::Manual);
    let node = column(&engine);
    engine
        .apply(Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(278.15),
        })
        .unwrap();
    let mut lowest = f64::MAX;
    for _ in 1..=12000 {
        closed.tick(&mut engine);
        lowest = lowest.min(drum(&engine));
    }
    closed.check("cold manual");
    let (top, d) = pressures(&engine);
    let o = overhead(&engine.snapshot());
    println!(
        "M90_2 {solver} cold manual: drum lowest {:.4} bar, 20 min drum {:.4} top {:.4} bar, drop {:.4} bar (line {:.2} kg/s at {:.3} kg/m3), law {:.3} Pa, books {:.2e} kg/s {:.2} W",
        lowest / 1e5,
        d / 1e5,
        top / 1e5,
        o.drop_pa / 1e5,
        o.line_flow_kg_s,
        o.line_density_kg_m3,
        closed.worst_law,
        closed.worst.0,
        closed.worst.1
    );
    // A vacuum at the drum, the top still above one atmosphere; the vapour
    // thinner, the drop past its rest.
    assert!(lowest < 101_325.0, "{lowest}");
    // The fall tracks a search a hundred times tighter (M90.3, §87.3): run
    // at 0.01 Pa the drum's lowest is 67 540 Pa, and the search on the
    // store alone, before the slope was carried, read 62 368.
    assert!((lowest - 67_540.0).abs() < 500.0, "{lowest}");
    assert!(top > 101_325.0, "{top}");
    assert!(o.drop_pa > DROP, "{}", o.drop_pa);
}

#[test]
fn slow_in_manual_on_cold_water_the_drum_falls_newton() {
    cold_manual("newton");
}

#[test]
fn slow_in_manual_on_cold_water_the_drum_falls_simple() {
    cold_manual("simple");
}

/// The overhead's store on this plant [W/Pa], about (M90.3, printed trial by
/// trial, docs/DESIGN.md §87.3): the balance's least slope.
const STORE: f64 = 9.5e3;

/// **The search carries its slope from tick to tick, only where the drop is
/// read** (M90.3, docs/DESIGN.md §87.3; DEFERRED C40): at rest and with the
/// cooling cut, the column keeps the slope its balance settled on, some
/// tens to hundreds of times the store's, which the next tick's search
/// sizes its first step on. The pressure plant keeps none, and neither
/// does this plant with its drop unread or its pressure at `"limit"`: they
/// run, to the bit, as they ran before the slope was carried.
#[test]
fn the_search_carries_its_slope_where_the_drop_is_read() {
    let mut engine = engine("newton");
    run(&mut engine, 20);
    let at_rest = state(&engine).pressure_slope.expect("at rest").value();
    let node = column(&engine);
    engine
        .apply(Command::SetCondenserCooling { node, on: false })
        .unwrap();
    run(&mut engine, 20);
    let cut = state(&engine).pressure_slope.expect("cooling cut").value();
    println!("M90_3 the slope carried: at rest {at_rest:.4e} W/Pa, the cooling cut 20 ticks {cut:.4e} W/Pa (the store about {STORE:.1e})");
    assert!(at_rest > 20.0 * STORE, "at rest: {at_rest}");
    assert!(cut > 20.0 * STORE, "the cooling cut: {cut}");

    let mut pressure_plant = engine_from(PRESSURE_PLANT, "newton");
    run(&mut pressure_plant, 20);
    assert_eq!(state(&pressure_plant).pressure_slope, None, "no drop");
    type Cap = fn(&mut refinery_scenarios::ScenarioFile);
    let caps: [(&str, Cap); 2] = [
        ("overhead_drop none", |f| {
            f.fidelity.overhead_drop_cap = Some("none".into())
        }),
        ("column_pressure limit", |f| {
            f.fidelity.column_pressure_cap = Some("limit".into())
        }),
    ];
    for (label, cap) in caps {
        let mut file = refinery_scenarios::load_str(PLANT).unwrap();
        cap(&mut file);
        let mut engine = refinery_scenarios::build_engine(&file).unwrap();
        run(&mut engine, 20);
        assert_eq!(state(&engine).pressure_slope, None, "{label}");
    }
}

/// **Every cap loads and runs** (the CLI's caps are never refused, §86.0):
/// the drop unread, the column's pressure at `"limit"` and `"held"`, the
/// condenser on its one-temperature rating; ten minutes each. Unread, this
/// plant is not the pressure plant: it is a column whose top runs at its
/// drum's 1.23 bar.
#[test]
fn slow_every_cap_loads_and_runs() {
    type Cap = fn(&mut refinery_scenarios::ScenarioFile);
    let caps: [(&str, Cap); 4] = [
        ("overhead_drop none", |f| {
            f.fidelity.overhead_drop_cap = Some("none".into())
        }),
        ("column_pressure limit", |f| {
            f.fidelity.column_pressure_cap = Some("limit".into())
        }),
        ("column_pressure held", |f| {
            f.fidelity.column_pressure_cap = Some("held".into())
        }),
        ("condenser_rating one_temperature", |f| {
            f.fidelity.condenser_rating_cap = Some("one_temperature".into())
        }),
    ];
    for (label, cap) in caps {
        let mut file = refinery_scenarios::load_str(&on_solver(PLANT, "newton")).unwrap();
        cap(&mut file);
        let mut engine = refinery_scenarios::build_engine(&file).unwrap();
        let s = run(&mut engine, 6000);
        let c = condenser(&s);
        println!(
            "M90_2 cap {label}: top {:.4} bar, drum {}, unread {}",
            c.pressure_pa / 1e5,
            c.overhead.map_or("-".to_string(), |o| format!(
                "{:.4}",
                o.drum_pressure_pa / 1e5
            )),
            c.overhead_unread
        );
        assert!(c.pressure_pa.is_finite(), "{label}");
    }
}
