//! M91.5: the first joined-up plant, `scenarios/crude_unit_hydrocracker.toml`
//! (docs/DESIGN.md §88.5): the drum plant's crude unit, its gas oil down a
//! draw line through a small furnace into a hydrocracker bed in its hydrogen
//! loop, the cracked oil to a tank.
//!
//! Each story pins what spreads and how far, one `#[test]` per solver:
//!
//! 1. the calm day: the plant loaded at rest, the bed cracking a fifth of the
//!    gas oil;
//! 2. the crude unit's furnace fired 20 K harder: the draw hotter and heavier,
//!    the bed warming and settling under its trip;
//! 3. the crude feed halved: the draw hotter, heavier and halved, the bed's
//!    residence time doubled, the bed warming but kept cooler than its oil by
//!    the unchanged hydrogen;
//! 4. the column's cooling water lost for two minutes: the column's relief
//!    lifts, the draw goes light, then hot and heavy while the column refills;
//!    the bed cools a few kelvin, then warms about 5 K and turns back;
//! 5. the bed's trip and depressuring: the gas heater pushed 30 K past its
//!    setpoint, the bed trips at 420 °C, the loop vents and the bed turns, its
//!    wall intact; the crude unit beside it runs as its calm twin does, within
//!    the flow solve's tolerance.
//!
//! Every tick of every story is booked as M91.3's tests book it: every line
//! pipe carries the column's draw to the bit (the holes shut), and nothing of
//! the hydrogen loop is on the crude unit's side.

use refinery_core::graph::{ControlledValue, LoopId, NodeKind, TripState, WallState};
use refinery_core::snapshot::{Command, EdgeSnapshot, NodeSnapshot, Snapshot};
use refinery_core::units::{Kelvin, KgPerSec};
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker.toml");

const KELVIN: f64 = 273.15;
/// The bed's loaded temperature [°C], the value measured settled.
const BED_AT_REST_C: f64 = 395.4;
/// The trip's limit [°C].
const TRIP_C: f64 = 420.0;
/// The charge loop's setpoint [kg/s] and the crude furnace's outlet
/// setpoint [°C], the drum plant's.
const CHARGE: f64 = 103.5692;
const FURNACE_SET_C: f64 = 355.0;
/// One minute of ticks (`dt = 0.1 s`).
const MINUTE: u32 = 600;

const GAS_OIL: usize = 4;
const RESIDUE: usize = 5;
const LIGHT_ENDS: usize = 6;
const HYDROGEN: usize = 7;
const WATER: usize = 8;

/// The line's pipes in order from the column, the furnace's and the bed's
/// dormant holes splitting their outlets.
const LINE: [&str; 6] = [
    "gas_oil_draw",
    "gas_oil_discharge",
    "gas_oil_heater_outlet",
    "gas_oil_heater_outlet__downstream",
    "gas_oil_rundown",
    "gas_oil_rundown__downstream",
];
const BED_HOLE: &str = "gas_oil_rundown__leak";
const OIL_IN: &str = "gas_oil_heater_outlet__downstream";
const OIL_OUT: &str = "gas_oil_rundown";
const GAS_IN: &str = "reactor_gas_line__downstream";
/// The hydrogen loop's and its cooling water's pipes, by name prefix.
const LOOP_PIPES: [&str; 12] = [
    "suction_line",
    "discharge_line",
    "heater_inlet",
    "reactor_gas_line",
    "reactor_gas_outlet",
    "separator_inlet",
    "cw_inlet",
    "cw_outlet",
    "makeup_line",
    "makeup_inlet",
    "vent_line",
    "flare_line",
];

fn build(solver: &str) -> Engine {
    let src = PLANT.replace("flow = \"newton\"", &format!("flow = \"{solver}\""));
    let file = refinery_scenarios::load_str(&src).unwrap_or_else(|e| panic!("loads: {e}"));
    refinery_scenarios::build_engine(&file).unwrap_or_else(|e| panic!("builds: {e}"))
}

fn tick(engine: &mut Engine) -> Snapshot {
    engine
        .tick()
        .unwrap_or_else(|e| panic!("the plant must run: {e}"));
    engine.snapshot()
}

fn node<'a>(s: &'a Snapshot, name: &str) -> &'a NodeSnapshot {
    s.nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("a node named '{name}'"))
}

fn edge<'a>(s: &'a Snapshot, name: &str) -> &'a EdgeSnapshot {
    s.edges
        .iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("a pipe named '{name}'"))
}

fn flow(s: &Snapshot, pipe: &str) -> f64 {
    edge(s, pipe).stream.mass_flow.value()
}

/// A pipe's temperature [°C].
fn temp_c(s: &Snapshot, pipe: &str) -> f64 {
    edge(s, pipe).stream.temperature.value() - KELVIN
}

fn fraction(s: &Snapshot, pipe: &str, member: usize) -> f64 {
    edge(s, pipe).stream.composition.fractions()[member]
}

/// The bed's temperature [°C].
fn bed_c(s: &Snapshot) -> f64 {
    node(s, "gas_oil_bed").temperature_k - KELVIN
}

fn residence_s(s: &Snapshot) -> f64 {
    node(s, "gas_oil_bed")
        .residence_time_s
        .expect("a flowing bed")
}

fn separator_bar(s: &Snapshot) -> f64 {
    node(s, "separator").pressure_pa / 1e5
}

fn opening(s: &Snapshot, valve: &str) -> f64 {
    match &node(s, valve).kind {
        NodeKind::Valve { opening, .. } => *opening,
        other => panic!("{valve} is a valve, not {other:?}"),
    }
}

fn wall(s: &Snapshot) -> WallState {
    match &node(s, "gas_oil_bed").kind {
        NodeKind::BedReactor { wall, .. } => wall.state,
        other => panic!("the bed is a bed reactor, not {other:?}"),
    }
}

fn tripped(s: &Snapshot) -> Option<u64> {
    match s.trips.iter().find(|t| t.name == "bed_high")?.state {
        TripState::Tripped { at_tick, .. } => Some(at_tick),
        _ => None,
    }
}

fn loop_id(s: &Snapshot, name: &str) -> LoopId {
    s.controls
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("a loop named '{name}'"))
        .id
}

/// Every tick's books: every line pipe carries the column's draw to the bit
/// and the bed's hole nothing; nothing of the hydrogen loop is on the crude
/// unit's side (every pipe that is not the loop's carries exactly no hydrogen
/// and no water).
fn booked(s: &Snapshot) {
    let drawn = flow(s, LINE[0]);
    for pipe in LINE {
        assert_eq!(
            flow(s, pipe).to_bits(),
            drawn.to_bits(),
            "tick {}: {pipe} carries the draw",
            s.tick
        );
    }
    assert_eq!(flow(s, BED_HOLE), 0.0, "tick {}: the bed's hole", s.tick);
    for e in &s.edges {
        if LOOP_PIPES.iter().any(|p| e.name.starts_with(p)) {
            continue;
        }
        let x = e.stream.composition.fractions();
        assert_eq!(
            (x[HYDROGEN], x[WATER]),
            (0.0, 0.0),
            "tick {}: {} carries the loop's hydrogen or water",
            s.tick,
            e.name
        );
    }
}

/// The plant run `ticks` ticks, each booked and kept under its trip; the
/// last snapshot.
fn run_calm(engine: &mut Engine, ticks: u32) -> Snapshot {
    let mut s = engine.snapshot();
    for _ in 0..ticks {
        s = tick(engine);
        booked(&s);
        assert_eq!(tripped(&s), None, "tick {}: the bed's trip", s.tick);
    }
    s
}

/// 1. **The calm day**: the plant loaded at rest, the bed within 0.1 K of its
///    loaded 395.4 °C for ten minutes; the column draws its 14.5 kg/s of gas
///    oil, the loop passes its 2.06 kg/s of hydrogen at 150 bar, and the bed
///    cracks a fifth of the gas oil, into the gas cut too, the residue
///    through untouched.
fn calm_day(solver: &str) {
    let mut engine = build(solver);
    let mut s = engine.snapshot();
    for _ in 0..10 * MINUTE {
        s = tick(&mut engine);
        booked(&s);
        assert_eq!(tripped(&s), None);
        assert!(
            (bed_c(&s) - BED_AT_REST_C).abs() < 0.1,
            "tick {}: the bed at rest, {} °C",
            s.tick,
            bed_c(&s)
        );
    }
    let drawn = flow(&s, LINE[0]);
    let hydrogen = flow(&s, GAS_IN);
    let cracked = 1.0 - fraction(&s, OIL_OUT, GAS_OIL) / fraction(&s, OIL_IN, GAS_OIL);
    println!(
        "M91_5 {solver} calm 10 min: bed {:.3} °C, draw {drawn:.3} kg/s at {:.2} °C, oil in {:.2} °C, \
         H2 {hydrogen:.3} kg/s at {:.1} bar, {:.1} % of the gas oil cracked, light ends {:.4}",
        bed_c(&s),
        temp_c(&s, LINE[0]),
        temp_c(&s, OIL_IN),
        separator_bar(&s),
        100.0 * cracked,
        fraction(&s, OIL_OUT, LIGHT_ENDS),
    );
    assert!((drawn - 14.5).abs() < 0.01, "{drawn}");
    assert!((hydrogen - 2.06).abs() < 0.01, "{hydrogen}");
    assert!((separator_bar(&s) - 150.0).abs() < 0.1);
    assert!((0.18..0.21).contains(&cracked), "{cracked}");
    assert_eq!(fraction(&s, OIL_IN, LIGHT_ENDS), 0.0);
    assert!(fraction(&s, OIL_OUT, LIGHT_ENDS) > 0.0);
    let residue = |pipe| flow(&s, pipe) * fraction(&s, pipe, RESIDUE);
    assert!(
        (residue(OIL_OUT) - residue(OIL_IN)).abs() <= 1e-9 * residue(OIL_IN),
        "the residue passes uncracked"
    );
}

#[test]
fn slow_the_calm_day_newton() {
    calm_day("newton");
}

#[test]
fn slow_the_calm_day_simple() {
    calm_day("simple");
}

/// 2. **The crude unit's furnace fired 20 K harder** (its outlet setpoint
///    355 → 375 °C): the gas oil leaves the column about 5 K hotter, a little
///    heavier, and the line hands the bed hotter oil; the bed warms about
///    5 K in twenty minutes, slowing as it settles, under its trip; the
///    hydrogen loop does not notice.
fn furnace_fired_harder(solver: &str) {
    let mut engine = build(solver);
    let s0 = run_calm(&mut engine, MINUTE);
    engine
        .apply(Command::SetSetpoint {
            loop_id: loop_id(&s0, "outlet_temperature"),
            value: ControlledValue::Temperature {
                k: Kelvin(FURNACE_SET_C + 20.0 + KELVIN),
            },
        })
        .unwrap();
    let s9 = run_calm(&mut engine, 9 * MINUTE);
    let s13 = run_calm(&mut engine, 4 * MINUTE);
    let s16 = run_calm(&mut engine, 3 * MINUTE);
    let s20 = run_calm(&mut engine, 4 * MINUTE);
    let warmed = temp_c(&s20, LINE[0]) - temp_c(&s0, LINE[0]);
    let rise = bed_c(&s20) - bed_c(&s0);
    println!(
        "M91_5 {solver} furnace +20 K, 20 min: draw {:.2} → {:.2} °C (+{warmed:.2} K), residue {:.3} → {:.3}; \
         oil in {:.2} → {:.2} °C; bed {:.3} → {:.3} °C (+{rise:.2} K; +{:.2} K over minutes 9–13, +{:.2} over 16–20); \
         separator {:.2} bar",
        temp_c(&s0, LINE[0]),
        temp_c(&s20, LINE[0]),
        fraction(&s0, LINE[0], RESIDUE),
        fraction(&s20, LINE[0], RESIDUE),
        temp_c(&s0, OIL_IN),
        temp_c(&s20, OIL_IN),
        bed_c(&s0),
        bed_c(&s20),
        bed_c(&s13) - bed_c(&s9),
        bed_c(&s20) - bed_c(&s16),
        separator_bar(&s20),
    );
    assert!((4.0..6.0).contains(&warmed), "the draw warms: {warmed} K");
    assert!(fraction(&s20, LINE[0], RESIDUE) > fraction(&s0, LINE[0], RESIDUE));
    assert!((4.0..7.0).contains(&rise), "the bed warms: {rise} K");
    assert!(
        bed_c(&s20) - bed_c(&s16) < bed_c(&s13) - bed_c(&s9),
        "and slows as it settles"
    );
    assert!((separator_bar(&s20) - 150.0).abs() < 0.1);
}

#[test]
fn slow_the_crude_furnace_fired_harder_newton() {
    furnace_fired_harder("newton");
}

#[test]
fn slow_the_crude_furnace_fired_harder_simple() {
    furnace_fired_harder("simple");
}

/// 3. **The crude feed halved** (the charge loop's setpoint): the column
///    draws half the gas oil, much hotter and heavier (over 40 % residue in
///    twenty minutes, which the cracker does not touch); the bed holds it
///    twice as long and warms, but stays cooler than its oil: the hydrogen
///    keeps its flow while the oil halves, and carries more of the heat away.
fn feed_halved(solver: &str) {
    let mut engine = build(solver);
    let s0 = run_calm(&mut engine, MINUTE);
    engine
        .apply(Command::SetSetpoint {
            loop_id: loop_id(&s0, "charge_flow"),
            value: ControlledValue::Flow {
                kg_per_s: KgPerSec(CHARGE / 2.0),
            },
        })
        .unwrap();
    let s20 = run_calm(&mut engine, 20 * MINUTE);
    let drawn = flow(&s20, LINE[0]) / flow(&s0, LINE[0]);
    let held = residence_s(&s20) / residence_s(&s0);
    let warmed = temp_c(&s20, LINE[0]) - temp_c(&s0, LINE[0]);
    let rise = bed_c(&s20) - bed_c(&s0);
    let under_oil = temp_c(&s20, OIL_IN) - bed_c(&s20);
    let h2 = |s: &Snapshot| node(s, "gas_oil_bed").hydrogen_heat_w.unwrap();
    println!(
        "M91_5 {solver} feed halved, 20 min: draw ×{drawn:.3}, τ {:.0} → {:.0} s (×{held:.3}), draw {:.2} → {:.2} °C \
         (+{warmed:.2} K), residue {:.3} → {:.3}; bed {:.3} → {:.3} °C (+{rise:.2} K), {under_oil:.2} K under its oil; \
         hydrogen's heat {:.3} → {:.3} MW",
        residence_s(&s0),
        residence_s(&s20),
        temp_c(&s0, LINE[0]),
        temp_c(&s20, LINE[0]),
        fraction(&s0, LINE[0], RESIDUE),
        fraction(&s20, LINE[0], RESIDUE),
        bed_c(&s0),
        bed_c(&s20),
        h2(&s0) / 1e6,
        h2(&s20) / 1e6,
    );
    assert!((drawn - 0.5).abs() < 0.01, "the draw halves: ×{drawn}");
    assert!((1.95..2.2).contains(&held), "held twice as long: ×{held}");
    assert!(warmed > 30.0, "the draw much hotter: +{warmed} K");
    assert!(fraction(&s20, LINE[0], RESIDUE) > 0.4);
    assert!((10.0..20.0).contains(&rise), "the bed warms: +{rise} K");
    assert!(under_oil > 10.0, "cooler than its oil: {under_oil} K");
    assert!(h2(&s20) < 1.5 * h2(&s0), "the hydrogen carries more away");
}

#[test]
fn slow_the_crude_feed_halved_newton() {
    feed_halved("newton");
}

#[test]
fn slow_the_crude_feed_halved_simple() {
    feed_halved("simple");
}

/// 4. **The column's cooling water lost for two minutes**, then restored: the
///    column's pressure climbs past its relief's set and the relief vents to
///    the flare; the gas oil draw goes light and cool while the water is off
///    (the bed cools a few kelvin), then hot and heavy while the column
///    refills, and the bed warms about 5 K over its rest some ten minutes
///    after the water is back, then turns back down, far under its trip.
fn water_lost(solver: &str) {
    let mut engine = build(solver);
    run_calm(&mut engine, MINUTE);
    let column = engine.graph.find_node("column").unwrap();
    engine
        .apply(Command::SetCondenserCooling {
            node: column,
            on: false,
        })
        .unwrap();
    let (mut top, mut vented, mut lightest) = (0.0_f64, 0.0_f64, 1.0_f64);
    let (mut coolest, mut hottest, mut hottest_at) = (f64::MAX, f64::MIN, 0);
    let mut hottest_draw = f64::MIN;
    let mut watch = |s: &Snapshot| {
        top = top.max(node(s, "column").pressure_pa / 1e5);
        vented = vented.max(flow(s, "flare_header"));
        lightest = lightest.min(fraction(s, LINE[0], GAS_OIL));
        hottest_draw = hottest_draw.max(temp_c(s, LINE[0]));
        coolest = coolest.min(bed_c(s));
        if bed_c(s) > hottest {
            (hottest, hottest_at) = (bed_c(s), s.tick);
        }
    };
    for _ in 0..2 * MINUTE {
        let s = run_calm(&mut engine, 1);
        watch(&s);
    }
    engine
        .apply(Command::SetCondenserCooling {
            node: column,
            on: true,
        })
        .unwrap();
    let mut s = engine.snapshot();
    for _ in 0..15 * MINUTE {
        s = run_calm(&mut engine, 1);
        watch(&s);
    }
    println!(
        "M91_5 {solver} water lost 2 min, then 15 min: column top at most {top:.3} bar, relief at most {vented:.1} kg/s; \
         the draw's gas oil down to {lightest:.3}, the draw at most {hottest_draw:.2} °C; bed between {coolest:.2} and \
         {hottest:.2} °C ({:.1} min after the water came back), at the end {:.2} °C; column {:.3} bar",
        (hottest_at - 3 * u64::from(MINUTE)) as f64 / 600.0,
        bed_c(&s),
        node(&s, "column").pressure_pa / 1e5,
    );
    assert!(vented > 1.0, "the relief lifts: {vented} kg/s");
    assert!(lightest < 0.7, "the draw goes light: {lightest}");
    assert!(
        (2.0..6.0).contains(&(BED_AT_REST_C - coolest)),
        "the bed cools: {coolest} °C"
    );
    assert!(
        (3.0..7.0).contains(&(hottest - BED_AT_REST_C)),
        "then warms: {hottest} °C"
    );
    assert!(
        hottest_at > 8 * u64::from(MINUTE) && hottest - bed_c(&s) > 0.2,
        "late, and turns back: {hottest} °C at tick {hottest_at}, {} at the end",
        bed_c(&s)
    );
}

#[test]
fn slow_the_cooling_water_lost_newton() {
    water_lost("newton");
}

#[test]
fn slow_the_cooling_water_lost_simple() {
    water_lost("simple");
}

/// The crude unit's numbers, for comparing two runs: every pipe that is not
/// the line's or the loop's, its flow [kg/s] and temperature [K]; the
/// column's pressure [Pa].
fn crude_side(s: &Snapshot) -> Vec<(String, f64)> {
    let mut out = vec![("column pressure".to_string(), node(s, "column").pressure_pa)];
    for e in &s.edges {
        if LOOP_PIPES.iter().any(|p| e.name.starts_with(p))
            || LINE.iter().any(|p| e.name.starts_with(p))
            || e.name.starts_with("gas_oil_rundown")
        {
            continue;
        }
        out.push((format!("{} flow", e.name), e.stream.mass_flow.value()));
        out.push((
            format!("{} temperature", e.name),
            e.stream.temperature.value(),
        ));
    }
    out
}

/// 5. **The bed's trip and depressuring**: the gas heater pushed 30 K past
///    its setpoint (an operator's slip on the hydrogen side) runs the bed
///    away; at 420 °C the trip opens the depressuring valve and shuts the
///    makeup; the loop vents, the reaction starves, and the bed turns under
///    450 °C, its wall intact, the oil still flowing down its line. Beside
///    it, the crude unit runs as its calm twin does: nothing the bed does
///    reaches back into the column. Not to the bit: the flow solve takes the
///    loop and the crude unit at once, so the loop's moves shift where the
///    solve stops, within its tolerance (Newton's 1e-8 of each node's flow,
///    the game solver's sweep 1e-6 of the plant's throughput). Measured, each
///    number against `max(|x|, 1)`: 5.8e-11 on Newton, 6.6e-7 on the game
///    solver (Windows); CI's Linux run moved Newton's column pressure 2.9e-9
///    at tick 7 107, past the first bound of 1e-9 (every run since M91.5).
///    Bounded at 1e-7 and 1e-5, each ten times its solver's own tolerance, as
///    where a solve stops can move between machines. A real spread
///    back is far larger: stopping the line's pump moves the draw 3.6 K, 5e-3.
fn bed_trip(solver: &str) {
    let within = if solver == "simple" { 1e-5 } else { 1e-7 };
    let mut calm = build(solver);
    let mut hot = build(solver);
    let s = tick(&mut hot);
    tick(&mut calm);
    hot.apply(Command::SetSetpoint {
        loop_id: loop_id(&s, "gas_heater_outlet"),
        value: ControlledValue::Temperature {
            k: Kelvin(375.0 + 30.0 + KELVIN),
        },
    })
    .unwrap();
    let (mut trip_tick, mut peak, mut worst) = (None, f64::MIN, 0.0_f64);
    let mut s = hot.snapshot();
    for _ in 0..30 * MINUTE {
        let before = bed_c(&s);
        s = tick(&mut hot);
        let twin = tick(&mut calm);
        booked(&s);
        for ((name, a), (_, b)) in crude_side(&twin).iter().zip(crude_side(&s)) {
            let gap = (a - b).abs() / a.abs().max(1.0);
            assert!(
                gap < within,
                "tick {}: {name} {b} against the calm twin's {a}",
                s.tick
            );
            worst = worst.max(gap);
        }
        assert_eq!(wall(&s), WallState::Intact, "tick {}", s.tick);
        peak = peak.max(bed_c(&s));
        match (trip_tick, tripped(&s)) {
            (None, Some(at)) => {
                assert!(
                    before < TRIP_C && bed_c(&s) >= TRIP_C,
                    "tick {}: fired on crossing {TRIP_C} °C: {before} → {}",
                    s.tick,
                    bed_c(&s)
                );
                assert_eq!(opening(&s, "vent_valve"), 1.0);
                assert_eq!(opening(&s, "makeup_valve"), 0.0);
                trip_tick = Some(at);
            }
            (None, None) => assert!(bed_c(&s) < TRIP_C),
            (Some(_), _) => {}
        }
    }
    let at = trip_tick.expect("the bed trips");
    println!(
        "M91_5 {solver} bed trip: fired at tick {at} ({:.1} min after the push); the bed's peak {peak:.2} °C, \
         at 30 min {:.2} °C; separator {:.1} bar; the draw {:.3} kg/s; the crude side against its calm twin within \
         {worst:.1e}",
        (at - 1) as f64 / 600.0,
        bed_c(&s),
        separator_bar(&s),
        flow(&s, LINE[0]),
    );
    assert!(peak < 450.0, "the bed turns under 450 °C: {peak}");
    assert!(peak - bed_c(&s) > 3.0, "and is falling: {}", bed_c(&s));
    assert!(
        separator_bar(&s) < 30.0,
        "the loop vented: {}",
        separator_bar(&s)
    );
    assert!(flow(&s, LINE[0]) > 14.0, "the oil still flows");
}

#[test]
fn slow_the_bed_trip_and_depressuring_newton() {
    bed_trip("newton");
}

#[test]
fn slow_the_bed_trip_and_depressuring_simple() {
    bed_trip("simple");
}
