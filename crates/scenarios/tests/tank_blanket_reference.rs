//! M98.2 (docs/DESIGN.md §98): a tank under a gas blanket.
//!
//! 1. its outlet stands at the blanket plus its liquid, and what a line passes
//!    follows by hand;
//! 2. the command moves the blanket, down to the atmosphere and no lower, and an
//!    open tank still takes no pressure;
//! 3. its liquid boils against the blanket, not the air;
//! 4. a blanket below the atmosphere is refused at load, and an open tank
//!    publishes no blanket.

use refinery_core::graph::{NodeId, NodeKind};
use refinery_core::snapshot::Command;
use refinery_core::units::Pascal;
use refinery_core::Engine;

const G: f64 = 9.806_65;
const RHO: f64 = 998.2;

/// 100 m² of water 3 m deep, 25 m of line and a sink at 1.5 bar.
fn line(solver: &str, blanket: &str) -> String {
    format!(
        r#"
[meta]
name = "blanket"

[simulation]
dt = 0.1

[fidelity]
flow = "{solver}"
thermo = "constant"
reactions = "none"

[nodes.drum]
type = "tank"
area_m2 = 100.0
{blanket}height_m = 6.0
initial_level_m = 3.0
temperature_c = 20.0

[nodes.out]
type = "sink"
pressure_bar = 1.5
temperature_c = 20.0

[[pipes]]
name = "line"
from = "drum"
to = "out"
length_m = 25.0
diameter_m = 0.1
friction_factor = 0.02
"#
    )
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

fn drum(engine: &Engine) -> NodeId {
    engine.graph.find_node("drum").unwrap()
}

fn read(engine: &Engine) -> (f64, f64) {
    let s = engine.snapshot();
    let node = s.nodes.iter().find(|n| n.name == "drum").unwrap();
    let edge = s.edges.iter().find(|e| e.name == "line").unwrap();
    (node.pressure_pa, edge.stream.mass_flow.value())
}

fn set(engine: &mut Engine, pa: f64) -> Result<(), String> {
    let node = drum(engine);
    engine
        .apply(Command::SetReservoirPressure {
            node,
            pressure: Pascal(pa),
        })
        .map_err(|e| e.to_string())
}

/// Darcy–Weisbach by hand: `ΔP = f·(L/D)·ρv²/2`.
fn by_hand(surface: f64) -> (f64, f64) {
    let bottom = surface + RHO * G * 3.0;
    let area = std::f64::consts::PI * 0.01 / 4.0;
    let speed = (2.0 * (bottom - 1.5e5) / (RHO * 0.02 * 250.0)).sqrt();
    (bottom, RHO * area * speed)
}

fn a_blanket_pushes(solver: &str) {
    let mut engine = build(&line(solver, "blanket_bar = 3.0\n")).unwrap();
    for (surface, moved) in [(3.0e5, false), (4.0e5, true), (2.0e5, true)] {
        if moved {
            set(&mut engine, surface).unwrap();
        }
        engine.tick().unwrap();
        let (p, flow) = read(&engine);
        let (bottom, hand) = by_hand(surface);
        // The level falls a hair over the three ticks.
        assert!((p - bottom).abs() < 20.0, "{solver} {p} {bottom}");
        assert!((flow / hand - 1.0).abs() < 1e-3, "{solver} {flow} {hand}");
    }
}

#[test]
fn a_blanket_pushes_what_the_hand_calculation_says_newton() {
    a_blanket_pushes("newton");
}

#[test]
fn a_blanket_pushes_what_the_hand_calculation_says_simple() {
    a_blanket_pushes("simple");
}

#[test]
fn the_blanket_moves_by_command_and_not_below_the_atmosphere() {
    let mut engine = build(&line("newton", "blanket_bar = 3.0\n")).unwrap();
    set(&mut engine, 101_325.0).expect("the blanket lost");
    for bad in [101_324.0, 0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(set(&mut engine, bad).is_err(), "{bad}");
    }
    let NodeKind::Tank(tank) = &engine.graph.node(drum(&engine)).kind else {
        panic!("a tank")
    };
    assert_eq!(
        tank.blanket,
        Some(Pascal(101_325.0)),
        "refusals move nothing"
    );

    let mut open = build(&line("newton", "")).unwrap();
    let why = set(&mut open, 3.0e5).unwrap_err();
    assert!(why.contains("open to the air"), "{why}");
}

#[test]
fn a_blanket_below_the_atmosphere_is_refused_at_load() {
    for bad in ["1.0", "0.0", "-3.0", "nan", "inf"] {
        let why = build(&line("newton", &format!("blanket_bar = {bad}\n")))
            .err()
            .unwrap_or_else(|| panic!("{bad} loads"));
        assert!(why.contains("blanket_bar") && why.contains("drum"), "{why}");
    }
    build(&line("newton", "blanket_bar = 1.01325\n")).expect("the atmosphere's own");
}

/// A tank without the key is as it was, on the wire too.
#[test]
fn an_open_tank_publishes_no_blanket() {
    let kind = |src: &str| {
        let engine = build(src).unwrap();
        let s = engine.snapshot();
        let node = s.nodes.iter().find(|n| n.name == "drum").unwrap();
        serde_json::to_string(&node.kind).unwrap()
    };
    assert!(!kind(&line("newton", "")).contains("blanket"));
    assert!(kind(&line("newton", "blanket_bar = 3.0\n")).contains("\"blanket\":300000.0"));
}

/// **The contents boil against the blanket.** The recovery drum of
/// `crude_column_boiloff.toml` loses vapour in the open; the same tanks under
/// 10 bar lose none, and lose it again once the blanket is gone.
#[test]
fn a_blanket_stops_the_boiling() {
    let plant = include_str!("../../../scenarios/crude_column_boiloff.toml");
    let closed = plant.replace("type = \"tank\"\n", "type = \"tank\"\nblanket_bar = 10.0\n");
    let vented = |engine: &Engine| -> f64 {
        let s = engine.snapshot();
        s.edges
            .iter()
            .filter(|e| e.name.ends_with("__boiloff_vent"))
            .map(|e| e.stream.mass_flow.value())
            .sum()
    };
    let run = |engine: &mut Engine| {
        let mut most = 0.0_f64;
        for _ in 0..3000 {
            engine.tick().unwrap();
            most = most.max(vented(engine));
        }
        most
    };
    let open = run(&mut build(plant).unwrap());
    assert!(open > 0.0, "premise: it boils in the open");
    let mut engine = build(&closed).unwrap();
    assert_eq!(run(&mut engine), 0.0);
    let tanks: Vec<NodeId> = engine
        .graph
        .node_ids()
        .filter(|&id| matches!(engine.graph.node(id).kind, NodeKind::Tank(_)))
        .collect();
    for node in tanks {
        let pressure = Pascal(101_325.0);
        engine
            .apply(Command::SetReservoirPressure { node, pressure })
            .unwrap();
    }
    assert!(run(&mut engine) > 0.0, "and again without it");
}
