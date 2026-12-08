//! M91.2: a draw line through a furnace and a catalyst bed, and the holes on
//! it (docs/DESIGN.md §88.2).
//!
//! The plant: the crude unit with its gas oil drawn down a line — a pump, a
//! small furnace warming it, a catalyst bed, its tank 40 m up (out of the
//! column's own reach with the pump stopped) — so the bed's
//! feed is the column's draw, prescribed. Every furnace and bed carries a
//! dormant hole on its outlet pipe (§42, §63.1): shut, the line carries the
//! draw on every pipe to the bit; open, the hole leaks at the pressure the
//! line stands at there, and the pipes after it carry the rest — nothing, if
//! the hole would take more than arrives. Each story runs on both solvers.

use refinery_core::graph::{EdgeId, LeakRole, NodeKind};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::SquareMeter;
use refinery_core::Engine;

const CRUDE_UNIT: &str = include_str!("../../../scenarios/crude_unit.toml");

/// The line's pipes in order from the column, each a declared pipe or one
/// half of one split at its hole.
const LINE: [&str; 6] = [
    "gas_oil_draw",
    "gas_oil_discharge",
    "gas_oil_heater_outlet",
    "gas_oil_heater_outlet__downstream",
    "gas_oil_rundown",
    "gas_oil_rundown__downstream",
];
const HEATER_HOLE: &str = "gas_oil_heater_outlet__leak";
const BED_HOLE: &str = "gas_oil_rundown__leak";
const BED_VOLUME_M3: f64 = 5.0;

/// The crude unit with its gas oil line through a pump, a furnace and a bed,
/// on `solver`, the bed's wall failing at `wall_c` [°C].
fn plant(solver: &str, wall_c: f64) -> String {
    plant_with_bed(solver, wall_c, 10.0)
}

/// `plant`, its bed's heat capacity `bed_mj_per_k` [MJ/K].
fn plant_with_bed(solver: &str, wall_c: f64, bed_mj_per_k: f64) -> String {
    let mut src = CRUDE_UNIT.replace("flow = \"newton\"", &format!("flow = \"{solver}\""));
    let before = src.clone();
    src = src
        .replace(
            "{ outlet = \"gas_oil_tank\",",
            "{ outlet = \"gas_oil_pump\",",
        )
        .replace(
            "name = \"gas_oil_draw\"\nfrom = \"column\"\nto = \"gas_oil_tank\"\nlength_m = 20.0\ndiameter_m = 0.15",
            "name = \"gas_oil_draw\"\nfrom = \"column\"\nto = \"gas_oil_pump\"\nlength_m = 20.0\n\
             diameter_m = 0.20\nelevation_change_m = -15.0",
        );
    assert_ne!(src, before);
    assert!(
        src.contains("to = \"gas_oil_pump\""),
        "the draw pipe was rewired"
    );
    src.push_str(&format!(
        r#"
[nodes.gas_oil_pump]
type = "pump"
h0_m = 60.0
a = 2000.0
on = true

[nodes.gas_oil_heater]
type = "furnace"
duty_mw = 0.3
coil_heat_capacity_mj_per_k = 2.0
coil_ua_kw_per_k = 100.0
coil_temperature_c = 365.0
flame_temperature_c = 1951.1
tube_failure_c = 550.0
tube_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 42.686

[nodes.gas_oil_bed]
type = "bed_reactor"
bed_heat_capacity_mj_per_k = {bed_mj_per_k}
catalyst_volume_m3 = {BED_VOLUME_M3}
bed_temperature_c = 360.0
wall_failure_c = {wall_c}
wall_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 42.8
wall_fire_share = 0.1

[[pipes]]
name = "gas_oil_discharge"
from = "gas_oil_pump"
to = "gas_oil_heater"
length_m = 30.0
diameter_m = 0.15

[[pipes]]
name = "gas_oil_heater_outlet"
from = "gas_oil_heater"
to = "gas_oil_bed"
length_m = 10.0
diameter_m = 0.15

[[pipes]]
name = "gas_oil_rundown"
from = "gas_oil_bed"
to = "gas_oil_tank"
length_m = 100.0
diameter_m = 0.15
elevation_change_m = 40.0
"#
    ));
    src
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

fn run(engine: &mut Engine, ticks: u32) {
    for t in 1..=ticks {
        engine
            .tick()
            .unwrap_or_else(|e| panic!("the plant must run: tick {t}: {e}"));
    }
}

fn pressure(s: &Snapshot, node: &str) -> f64 {
    s.nodes
        .iter()
        .find(|n| n.name == node)
        .unwrap_or_else(|| panic!("a node named '{node}'"))
        .pressure_pa
}

fn flow(s: &Snapshot, pipe: &str) -> f64 {
    s.edges
        .iter()
        .find(|e| e.name == pipe)
        .unwrap_or_else(|| panic!("a pipe named '{pipe}'"))
        .stream
        .mass_flow
        .value()
}

fn tank_mass(s: &Snapshot) -> f64 {
    s.tanks
        .iter()
        .find(|(n, _)| n == "gas_oil_tank")
        .map(|(_, t)| t.mass.value())
        .expect("the gas oil tank")
}

/// One tick, its books checked: the tank gains what its last pipe carried
/// over the tick, every line pipe and hole carries a flow of at least zero,
/// and the holes take no more than the column draws. Returns the snapshot.
fn booked_tick(engine: &mut Engine) -> Snapshot {
    let before = tank_mass(&engine.snapshot());
    engine
        .tick()
        .unwrap_or_else(|e| panic!("the plant must run: {e}"));
    let s = engine.snapshot();
    let dt = 0.1;
    let gained = tank_mass(&s) - before;
    let arrived = flow(&s, "gas_oil_rundown__downstream") * dt;
    assert!(
        (gained - arrived).abs() <= 1e-9 * tank_mass(&s),
        "tick {}: the tank gained {gained} kg, its pipe carried {arrived} kg",
        s.tick
    );
    for pipe in LINE.iter().chain(&[HEATER_HOLE, BED_HOLE]) {
        assert!(
            flow(&s, pipe) >= 0.0,
            "tick {}: {pipe} runs backwards",
            s.tick
        );
    }
    let drawn = flow(&s, LINE[0]);
    assert!(
        flow(&s, HEATER_HOLE) + flow(&s, BED_HOLE) <= drawn,
        "tick {}: the holes take more than the column draws",
        s.tick
    );
    s
}

fn edge_id(engine: &Engine, name: &str) -> EdgeId {
    engine
        .graph
        .edge_ids()
        .find(|e| engine.graph.pipe(*e).name == name)
        .unwrap_or_else(|| panic!("an edge named '{name}'"))
}

fn puncture(engine: &mut Engine, pipe: &str, area_cm2: f64) {
    let edge = edge_id(engine, pipe);
    engine
        .apply(Command::PuncturePipe {
            edge,
            area: SquareMeter(area_cm2 * 1e-4),
        })
        .unwrap_or_else(|e| panic!("the puncture must be accepted: {e}"));
}

/// Shut holes: every pipe of the line carries the column's draw to the bit,
/// each hole exactly nothing, and the bed's residence time is its catalyst's
/// volume of the draw.
fn dormant_holes_carry_the_draw(solver: &str) {
    let mut engine = build(&plant(solver, 550.0)).unwrap();
    run(&mut engine, 60);
    let s = engine.snapshot();
    let drawn = flow(&s, LINE[0]);
    assert!(drawn > 5.0, "the column draws its gas oil: {drawn} kg/s");
    for pipe in LINE {
        assert_eq!(flow(&s, pipe).to_bits(), drawn.to_bits(), "{pipe}");
    }
    assert_eq!(flow(&s, HEATER_HOLE), 0.0);
    assert_eq!(flow(&s, BED_HOLE), 0.0);
    let bed = s.nodes.iter().find(|n| n.name == "gas_oil_bed").unwrap();
    let tau = bed
        .residence_time_s
        .expect("a bed publishes its residence time");
    let density = tau * drawn / BED_VOLUME_M3;
    assert!(
        (850.0..=980.0).contains(&density),
        "τ = {tau} s is the catalyst's volume of the draw: {density} kg/m³"
    );
    let temperature = |pipe: &str| {
        s.edges
            .iter()
            .find(|e| e.name == pipe)
            .unwrap()
            .stream
            .temperature
            .value()
    };
    assert!(
        temperature("gas_oil_heater_outlet") > temperature("gas_oil_discharge"),
        "the line's furnace warms the draw"
    );
}

#[test]
fn dormant_holes_carry_the_draw_newton() {
    dormant_holes_carry_the_draw("newton");
}

#[test]
fn dormant_holes_carry_the_draw_simple() {
    dormant_holes_carry_the_draw("simple");
}

/// An open hole on the bed's outlet: it leaks, the tank takes the rest, and
/// the column's draw is the two together.
fn a_hole_leaks_and_the_tank_takes_the_rest(solver: &str) {
    let mut engine = build(&plant(solver, 550.0)).unwrap();
    run(&mut engine, 40);
    puncture(&mut engine, "gas_oil_rundown", 1.0);
    for _ in 0..20 {
        booked_tick(&mut engine);
    }
    let s = engine.snapshot();
    let (drawn, leak, rest) = (
        flow(&s, LINE[0]),
        flow(&s, BED_HOLE),
        flow(&s, "gas_oil_rundown__downstream"),
    );
    assert!(
        leak > 0.1 && leak < drawn,
        "a 1 cm² hole leaks part: {leak} of {drawn} kg/s"
    );
    assert_eq!(rest, drawn - leak, "the tank takes the rest");
    for pipe in &LINE[..5] {
        assert_eq!(flow(&s, pipe), drawn, "{pipe}: the draw, up to the hole");
    }
    assert_eq!(flow(&s, HEATER_HOLE), 0.0, "the heater's hole is shut");
    let at_hole = s
        .edges
        .iter()
        .find(|e| e.name == "gas_oil_rundown")
        .unwrap()
        .leak_mass_flow;
    assert_eq!(at_hole, leak, "the snapshot's leak is the hole's flow");
}

/// The line is marched past a hole at what is left: on the heater's outlet,
/// the half-pipe from the hole to the bed loses friction as the square of
/// its flow (a level pipe, its density barely moved).
fn the_march_carries_what_the_hole_leaves(solver: &str) {
    let mut engine = build(&plant(solver, 550.0)).unwrap();
    run(&mut engine, 40);
    let drop = |s: &Snapshot| {
        pressure(s, "gas_oil_heater_outlet__leak_point") - pressure(s, "gas_oil_bed")
    };
    let s = engine.snapshot();
    let (before, drawn_before) = (drop(&s), flow(&s, LINE[0]));
    puncture(&mut engine, "gas_oil_heater_outlet", 1.0);
    run(&mut engine, 20);
    let s = engine.snapshot();
    let rest = flow(&s, "gas_oil_heater_outlet__downstream");
    assert!(
        rest < 0.95 * drawn_before,
        "the hole leaks: {rest} of {drawn_before}"
    );
    let expected = before * (rest / drawn_before).powi(2);
    assert!(
        (drop(&s) - expected).abs() <= 0.01 * expected,
        "the friction past the hole is at what it leaves: {} Pa, {expected} Pa at {rest} kg/s",
        drop(&s)
    );
}

#[test]
fn the_march_carries_what_the_hole_leaves_newton() {
    the_march_carries_what_the_hole_leaves("newton");
}

#[test]
fn the_march_carries_what_the_hole_leaves_simple() {
    the_march_carries_what_the_hole_leaves("simple");
}

#[test]
fn a_hole_leaks_and_the_tank_takes_the_rest_newton() {
    a_hole_leaks_and_the_tank_takes_the_rest("newton");
}

#[test]
fn a_hole_leaks_and_the_tank_takes_the_rest_simple() {
    a_hole_leaks_and_the_tank_takes_the_rest("simple");
}

/// A hole bigger than the flow takes it all: the tank gets nothing, the hole
/// exactly the draw, and the line still runs (the line's valve shut).
fn a_hole_bigger_than_the_flow_takes_it_all(solver: &str) {
    let mut engine = build(&plant(solver, 550.0)).unwrap();
    run(&mut engine, 40);
    puncture(&mut engine, "gas_oil_heater_outlet", 400.0);
    for _ in 0..20 {
        booked_tick(&mut engine);
    }
    let s = engine.snapshot();
    let drawn = flow(&s, LINE[0]);
    assert!(drawn > 5.0, "{drawn}");
    assert_eq!(
        flow(&s, HEATER_HOLE),
        drawn,
        "the hole takes the whole draw"
    );
    let reported = s
        .edges
        .iter()
        .find(|e| e.name == "gas_oil_heater_outlet")
        .unwrap()
        .leak_mass_flow;
    assert_eq!(reported, drawn, "the snapshot's leak is the whole draw");
    for pipe in &LINE[3..] {
        assert_eq!(flow(&s, pipe), 0.0, "{pipe} runs dry");
    }
    assert_eq!(flow(&s, BED_HOLE), 0.0);
    // Its junction stands where the hole passes exactly the draw: a 400 cm²
    // hole passes 15 kg/s of oil on a few hundred pascals, far below the
    // line's pressure there.
    let at_hole = pressure(&s, "gas_oil_heater_outlet__leak_point");
    assert!(
        at_hole > 101_325.0 && at_hole < 101_325.0 + 2_000.0,
        "pinned where the hole passes the draw: {at_hole} Pa"
    );
}

/// The draw moving under a hole that takes it all: a heavier crude moves
/// the feed and the draw (a point of light naphtha moved to residue), and for the tick the draw rises the hole's leak
/// (solved at last tick's pin) is short of it — the pipes after the hole
/// carry the difference to the tank, the books closing every tick — then
/// the pin catches up and they run dry again, to rounding.
fn a_moving_draw_under_a_hole_that_takes_it_all(solver: &str) {
    let mut engine = build(&plant(solver, 550.0)).unwrap();
    run(&mut engine, 40);
    puncture(&mut engine, "gas_oil_heater_outlet", 400.0);
    run(&mut engine, 20);
    let before = flow(&engine.snapshot(), LINE[0]);
    let source = engine.graph.find_node("crude_source").unwrap();
    let heavier =
        refinery_core::components::Composition::from_weights(&[0.07, 0.14, 0.16, 0.20, 0.14, 0.29])
            .unwrap();
    engine
        .apply(Command::SetSourceComposition {
            node: source,
            composition: heavier,
        })
        .unwrap();
    let mut worst_rest: f64 = 0.0;
    for _ in 0..60 {
        let s = booked_tick(&mut engine);
        worst_rest = worst_rest.max(flow(&s, "gas_oil_heater_outlet__downstream"));
    }
    let s = engine.snapshot();
    let drawn = flow(&s, LINE[0]);
    assert!(
        (drawn - before).abs() > 1e-3 * before,
        "the draw moved: {before} → {drawn} kg/s"
    );
    let rest = flow(&s, "gas_oil_heater_outlet__downstream");
    // The draw rose (0.19 % here), so for a while the hole's leak, solved at
    // the pin, fell short of it and the rest reached the tank (0.018 kg/s).
    assert!(
        drawn > before && worst_rest > 0.0,
        "the rest reached the tank: {worst_rest}"
    );
    assert!(
        rest <= 1e-12 * drawn,
        "dry again once the pin catches up: {rest} kg/s (at worst {worst_rest})"
    );
}

#[test]
fn a_moving_draw_under_a_hole_that_takes_it_all_newton() {
    a_moving_draw_under_a_hole_that_takes_it_all("newton");
}

#[test]
fn a_moving_draw_under_a_hole_that_takes_it_all_simple() {
    a_moving_draw_under_a_hole_that_takes_it_all("simple");
}

#[test]
fn a_hole_bigger_than_the_flow_takes_it_all_newton() {
    a_hole_bigger_than_the_flow_takes_it_all("newton");
}

#[test]
fn a_hole_bigger_than_the_flow_takes_it_all_simple() {
    a_hole_bigger_than_the_flow_takes_it_all("simple");
}

/// The bed's wall fails on the line: its hole opens, leaks part of the draw,
/// and the leak's fire heats the bed.
fn a_line_bed_wall_fails_and_burns(solver: &str) {
    // A light bed loaded at 360 °C warms toward its warmed feed in seconds,
    // past a wall that fails at 361 °C.
    let mut engine = build(&plant_with_bed(solver, 361.0, 0.1)).unwrap();
    run(&mut engine, 200);
    let s = engine.snapshot();
    let NodeKind::BedReactor { wall, .. } = &engine
        .graph
        .node(engine.graph.find_node("gas_oil_bed").unwrap())
        .kind
    else {
        panic!("a bed");
    };
    assert!(wall.state.is_failed(), "the wall failed");
    let hole = wall.hole.expect("the bed's hole");
    assert!(
        matches!(engine.graph.pipe(hole).leak, LeakRole::Orifice { area } if area.value() > 0.0)
    );
    let (drawn, leak) = (flow(&s, LINE[0]), flow(&s, BED_HOLE));
    assert!(leak > 0.0 && leak <= drawn, "{leak} of {drawn}");
    let bed = s.nodes.iter().find(|n| n.name == "gas_oil_bed").unwrap();
    let fire = bed.wall_fire_w.expect("a bed publishes its wall fire");
    assert!(
        (fire - 42.8e6 * leak).abs() <= 1e-9 * fire,
        "the leak burns: {fire} W for {leak} kg/s"
    );
}

#[test]
fn a_line_bed_wall_fails_and_burns_newton() {
    a_line_bed_wall_fails_and_burns("newton");
}

#[test]
fn a_line_bed_wall_fails_and_burns_simple() {
    a_line_bed_wall_fails_and_burns("simple");
}

/// The line's pump stopped with a hole open: the line cannot reach its tank,
/// 40 m up, so the column runs its draw at what the line delivers — what the
/// hole takes — and its residue draw below carries the rest (§84.2's short
/// line, unchanged). The tank gets nothing, to the rounding of the one-tick
/// lag between the pin and the draw.
fn a_stopped_pump_with_a_hole_open_delivers_the_leak(solver: &str) {
    let mut engine = build(&plant(solver, 550.0)).unwrap();
    run(&mut engine, 40);
    puncture(&mut engine, "gas_oil_rundown", 1.0);
    run(&mut engine, 5);
    let (before, residue_before) = {
        let s = engine.snapshot();
        (flow(&s, LINE[0]), flow(&s, "residue_draw"))
    };
    let pump = engine.graph.find_node("gas_oil_pump").unwrap();
    engine
        .apply(Command::SetPumpOn {
            node: pump,
            on: false,
        })
        .unwrap();
    run(&mut engine, 20);
    let s = engine.snapshot();
    let (drawn, leak, rest) = (
        flow(&s, LINE[0]),
        flow(&s, BED_HOLE),
        flow(&s, "gas_oil_rundown__downstream"),
    );
    assert!(
        drawn > 0.1 && drawn < 0.2 * before,
        "cut to the hole's: {drawn} of {before}"
    );
    assert!(
        (leak - drawn).abs() <= 1e-12 * drawn,
        "the hole takes it: {leak} of {drawn}"
    );
    assert!(rest.abs() <= 1e-12 * drawn, "the tank gets nothing: {rest}");
    assert!(
        flow(&s, "residue_draw") > residue_before + 0.5 * (before - drawn),
        "the residue draw carries the rest"
    );
}

#[test]
fn a_stopped_pump_with_a_hole_open_delivers_the_leak_newton() {
    a_stopped_pump_with_a_hole_open_delivers_the_leak("newton");
}

#[test]
fn a_stopped_pump_with_a_hole_open_delivers_the_leak_simple() {
    a_stopped_pump_with_a_hole_open_delivers_the_leak("simple");
}

#[test]
fn a_celled_furnace_on_a_line_is_refused() {
    let src = plant("newton", 550.0).replace(
        "fluid_heating_value_mj_per_kg = 42.686\n\n[nodes.gas_oil_bed]",
        "fluid_heating_value_mj_per_kg = 42.686\ncoil_cells = 2\ncoil_length_m = 20.0\n\
         coil_diameter_m = 0.15\n\n[nodes.gas_oil_bed]",
    );
    assert!(src.contains("coil_cells = 2"));
    let e = build(&src).err().expect("refused");
    assert!(
        e.contains("gas_oil_heater") && e.contains("coil cells"),
        "{e}"
    );
}
