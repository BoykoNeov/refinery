//! M94 — make-up gas on a column's overhead (docs/DESIGN.md §92): the drum
//! plant (`crude_unit_overhead.toml`, untouched) with a nitrogen supply through
//! a check valve and a vent to its flare, declared inline.
//!
//! 1. refusals, each by name;
//! 2. at rest both valves are shut, nothing is held and nothing is moved;
//! 3. in manual on cold water the supply keeps the drum out of the vacuum
//!    M90.2's story measured there, every flow and share by hand and the books
//!    closed; back in auto the vent lets the gas out;
//! 4. the supply's pressure lost, the vacuum is back; its other two properties
//!    are no command's to move; the flare's pressure reaches both its valves.

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlMode, LoopId, MakeUpGas, MakeUpGasState, NodeKind};
use refinery_core::snapshot::{Command, CondenserOperation, MakeUpGasOperation, Snapshot};
use refinery_core::units::{Kelvin, Pascal};

use crate::column_empty::{engine_of, holdup, reading, refused, run, state, Books};
use crate::product_pumps::on_solver;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_overhead.toml");
const SUPPLY: &str = "nitrogen_inlet";
const VENT: &str = "drum_vent_flare_line";
/// The supply's pressure, the drum's set, and the vent's set and band [Pa].
const MAIN: f64 = 1.15e5;
const SET: f64 = 1.23e5;
const VENT_SET: f64 = 1.25e5;
const BAND: f64 = 0.10e5;
const FULL_OPEN: f64 = 0.05e5;
const P_ATM: f64 = 101_325.0;
/// Nitrogen, as declared: its molar mass [kg/mol] and `cp` [J/(kg·K)], and the
/// main's temperature [K].
const MOLAR_MASS: f64 = 0.0280134;
const CP: f64 = 1040.0;
const T_MAIN: f64 = 298.15;
const R: f64 = 8.314462618;
const DT: f64 = 0.1;

const COMPONENT: &str = "[[components]]\nname = \"nitrogen\"\nphase = \"gas\"\ntb_c = -195.8\n\
     molar_mass_kg_per_mol = 0.0280134\ncp_j_per_kg_k = 1040.0\n\n[fidelity]";

pub(crate) const DEVICES: &str = r#"

[nodes.nitrogen_main]
type = "source"
pressure_bar = 1.15
temperature_c = 25.0
composition = { nitrogen = 1.0 }

[nodes.nitrogen_check]
type = "check_valve"
kv = 100.0
full_open_bar = 0.05
x_t = 0.7

[nodes.drum_vent]
type = "relief_valve"
kv = 100.0
set_pressure_bar = 1.25
accumulation_bar = 0.10
x_t = 0.7

[[pipes]]
name = "nitrogen_line"
from = "nitrogen_main"
to = "nitrogen_check"
length_m = 30.0
diameter_m = 0.08

[[pipes]]
name = "nitrogen_inlet"
from = "nitrogen_check"
to = "column"
length_m = 5.0
diameter_m = 0.08

[[pipes]]
name = "drum_vent_line"
from = "column"
to = "drum_vent"
length_m = 5.0
diameter_m = 0.08

[[pipes]]
name = "drum_vent_flare_line"
from = "drum_vent"
to = "flare"
length_m = 80.0
diameter_m = 0.1
"#;

pub(crate) fn with_gas() -> String {
    let relief = "relief = { valve = \"column_psv\" } }";
    assert_eq!(PLANT.matches(relief).count(), 1);
    PLANT.replace("[fidelity]", COMPONENT).replace(
        relief,
        "relief = { valve = \"column_psv\" }, \
         make_up_gas = { supply = \"nitrogen_check\", vent = \"drum_vent\" } }",
    ) + DEVICES
}

fn engine(src: &str, solver: &str) -> Engine {
    engine_of(&on_solver(src, solver)).unwrap()
}

pub(crate) fn condenser(s: &Snapshot) -> CondenserOperation {
    reading(s).condenser.unwrap()
}

fn gas(s: &Snapshot) -> MakeUpGasOperation {
    condenser(s).make_up_gas.expect("the column declares it")
}

pub(crate) fn drum(s: &Snapshot) -> f64 {
    condenser(s).overhead.unwrap().drum_pressure_pa
}

pub(crate) fn pipe<'a>(s: &'a Snapshot, name: &str) -> &'a refinery_core::stream::Stream {
    &s.edges.iter().find(|e| e.name == name).unwrap().stream
}

fn declared(engine: &Engine) -> MakeUpGas {
    holdup(engine).condenser.unwrap().make_up_gas.unwrap()
}

fn held(engine: &Engine) -> MakeUpGasState {
    state(engine).make_up_gas.unwrap()
}

/// The pressure loop's mode and the cooling water's inlet [°C].
pub(crate) fn operate(engine: &mut Engine, mode: ControlMode, water_c: f64) {
    let node = engine.graph.find_node("column").unwrap();
    engine
        .apply(Command::SetControllerMode {
            loop_id: LoopId(0),
            mode,
        })
        .unwrap();
    engine
        .apply(Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(water_c + 273.15),
        })
        .unwrap();
}

/// **Refused where it is no make-up gas**, each by name.
#[test]
fn make_up_gas_is_refused_where_it_is_none() {
    let src = with_gas() + "\n[nodes.outside]\ntype = \"atmosphere\"\n";
    let says = |from: &str, to: &str, words: &[&str]| {
        assert!(src.contains(from), "{from}");
        let e = refused(&src.replace(from, to));
        for word in words.iter().chain(&["§92"]) {
            assert!(e.contains(word), "{word}: {e}");
        }
    };
    let named = "supply = \"nitrogen_check\"";
    says(
        named,
        "supply = \"nowhere\"",
        &["supply = 'nowhere'", "no node"],
    );
    says(named, "supply = \"drum_vent\"", &["not a `check_valve`"]);
    says(
        "vent = \"drum_vent\"",
        "vent = \"nowhere\"",
        &["vent = 'nowhere'", "no node"],
    );
    says(
        "vent = \"drum_vent\"",
        "vent = \"nitrogen_check\"",
        &["not a `relief_valve`"],
    );
    says(
        "vent = \"drum_vent\"",
        "vent = \"column_psv\"",
        &["the column's relief valve already"],
    );
    let check = "full_open_bar = 0.05\nx_t = 0.7";
    says(check, "full_open_bar = 0.05", &["no x_t"]);
    says(check, "full_open_bar = 0.05\nx_t = 1.5", &["x_t = 1.5"]);
    let vent = "accumulation_bar = 0.10\nx_t = 0.7";
    says(vent, "accumulation_bar = 0.10", &["no x_t"]);
    says(
        vent,
        &format!("{vent}\nblowdown_bar = 0.05"),
        &["blowdown_bar"],
    );
    // The supply: below the drum's own pressure, one pure gas, off a source.
    says(
        "pressure_bar = 1.15",
        "pressure_bar = 1.23",
        &["it would flow at rest"],
    );
    says(
        "composition = { nitrogen = 1.0 }",
        "composition = { light_naphtha = 1.0 }",
        &["not one pure gas"],
    );
    says(
        "from = \"nitrogen_main\"\nto = \"nitrogen_check\"",
        "from = \"nitrogen_check\"\nto = \"nitrogen_main\"",
        &["one pipe into it, declared from a `source`"],
    );
    says(
        "from = \"nitrogen_check\"\nto = \"column\"",
        "from = \"nitrogen_check\"\nto = \"flare\"",
        &["declared to the column"],
    );
    // The vent: above the drum's own pressure, and its flare below it.
    let set = "set_pressure_bar = 1.25";
    says(
        set,
        "set_pressure_bar = 1.23",
        &["is not above the 1.23000 bar"],
    );
    says(
        set,
        "set_pressure_bar = 3.60",
        &["within its design pressure"],
    );
    says(
        "to = \"drum_vent\"\nlength_m = 5.0",
        "to = \"drum_vent\"\nlength_m = 5.0\nleak_to = \"outside\"",
        &["nothing between"],
    );
    says(
        "from = \"drum_vent\"\nto = \"flare\"",
        "from = \"drum_vent\"\nto = \"residue_tank\"",
        &["a flare is a `sink`"],
    );
}

/// **At rest it is not there**: both valves shut, nothing held, and the plant
/// the one without it, to the network's rounding (four more nodes move its cold
/// start, as a relief's two did, §80.6). Its idle lines stand full of nitrogen.
#[test]
fn at_rest_nothing_flows_and_nothing_moves() {
    let mut with = engine(&with_gas(), "newton");
    let mut without = engine(PLANT, "newton");
    for _ in 0..100 {
        run(&mut with, 1);
        assert_eq!(held(&with), MakeUpGasState::EMPTY);
    }
    let (a, b) = (with.snapshot(), run(&mut without, 100));
    assert_eq!(gas(&a).covered_share, 0.0);
    assert!(condenser(&b).make_up_gas.is_none());
    for e in &b.edges {
        let (x, y) = (
            e.stream.mass_flow.value(),
            pipe(&a, &e.name).mass_flow.value(),
        );
        assert!((x - y).abs() < 1e-6 * x.abs() + 1e-9, "{}: {x} {y}", e.name);
    }
    assert!(
        (drum(&a) - drum(&b)).abs() < 0.2,
        "{} {}",
        drum(&a),
        drum(&b)
    );
    for name in ["nitrogen_line", SUPPLY, "drum_vent_line", VENT] {
        let stream = pipe(&a, name);
        assert_eq!(stream.mass_flow.value(), 0.0, "{name}");
    }
    let node = |name: &str| a.nodes.iter().find(|n| n.name == name).unwrap();
    assert!((node("nitrogen_check").pressure_pa - MAIN).abs() < 1e-6);
    assert!((node("drum_vent").pressure_pa - drum(&a)).abs() < 1.0);
    assert!(node("nitrogen_check").cavitation.is_none());
    assert!(node("drum_vent").cavitation.is_none());
}

/// A gas valve by hand [kg/s] (ISA-75.01, IEC 60534-2-1): `Kv` in m³/h of water
/// at 1 bar, nitrogen ideal at `p1` [Pa] and the main's temperature.
fn valve(kv: f64, opening: f64, p1: f64, p2: f64) -> f64 {
    let gamma = CP / (CP - R / MOLAR_MASS);
    let choke = gamma / 1.4 * 0.7;
    let x = ((p1 - p2) / p1).clamp(0.0, choke);
    let y = 1.0 - x / (3.0 * choke);
    let rho = p1 * MOLAR_MASS / (R * T_MAIN);
    // Q = Kv·Y·√(ΔP/SG) m³/h, ΔP in bar.
    let q = kv * opening * y * (x * p1 / 1e5 / (rho / 998.0)).sqrt() / 3600.0;
    rho * q
}

/// What the overhead stores [W/Pa]: `V·λ/(R·T·dt)`, about 9.5e3 on this plant
/// (M90.3, `column_overhead_plant.rs`).
const STORE: f64 = 9.5e3;

pub(crate) fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// **The supply holds the drum out of a vacuum, and the vent lets the gas out
/// again.** M90.2's cold story (its loop in manual at rest, 5 °C water, where
/// the drum went to 0.675 bar): the drum stops a tenth of a bar below the
/// main. Every tick: what is held is what came in less what went out, off the
/// pipes; each flow the valve's law by hand on the drum the last tick left; the
/// oil's books closed. Back in auto on 35 °C water the pressure rises past the
/// vent's set and the vent opens; what gas is left at its set stays, covering
/// more tubes than the condenser has to spare, so the drum stands a little over
/// its own (cleared by the operator in `crude_unit_hydrocracker_nitrogen.rs`).
fn cold_manual(solver: &str) {
    let mut engine = engine(&with_gas(), solver);
    run(&mut engine, 20);
    let books = Books::of(&engine);
    operate(&mut engine, ControlMode::Manual, 5.0);
    let (mut lowest, mut highest) = (f64::MAX, 0.0_f64);
    let (mut worst_mass, mut worst_heat, mut worst_flow) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut uncondensed = 0.0_f64;
    let first = drum(&engine.snapshot());
    let mut cooled = first;
    let (mut most, mut vented, mut covered) = (0.0_f64, 0.0_f64, 0.0_f64);
    const COLD: u32 = 6000;
    const BACK: u32 = 6000;
    for tick in 0..COLD + BACK {
        if tick == COLD {
            operate(&mut engine, ControlMode::Auto, 35.0);
        }
        let before = state(&engine);
        let was = drum(&engine.snapshot());
        let s = run(&mut engine, 1);
        let (mass, heat) = books.close(&engine, &before);
        worst_mass = worst_mass.max(mass.abs());
        worst_heat = worst_heat.max(heat.abs());

        let (into, out) = (pipe(&s, SUPPLY), pipe(&s, VENT));
        let (into_kg_s, out_kg_s) = (into.mass_flow.value(), out.mass_flow.value());
        let g = gas(&s);
        assert_eq!((g.supply_kg_s, g.vent_kg_s), (into_kg_s, out_kg_s));
        assert_eq!(pipe(&s, "nitrogen_line").mass_flow.value(), into_kg_s);
        assert_eq!(pipe(&s, "drum_vent_line").mass_flow.value(), out_kg_s);
        let held_before = before.make_up_gas.unwrap().held.value();
        assert!((g.held_kg - held_before - (into_kg_s - out_kg_s) * DT).abs() < 1e-12);
        for (stream, flow) in [(into, into_kg_s), (out, out_kg_s)] {
            if flow > 0.0 {
                let share = stream.composition.fractions().last().unwrap();
                assert!((share - 1.0).abs() < 1e-12, "{share}");
                assert!((stream.temperature.value() - T_MAIN).abs() < 1e-9);
            }
        }
        if tick > 0 {
            let supply = valve(100.0, smooth((MAIN - was) / FULL_OPEN), MAIN, was);
            let vent =
                valve(100.0, smooth((was - VENT_SET) / BAND), was, P_ATM).min(held_before / DT);
            worst_flow = worst_flow
                .max((into_kg_s - supply).abs())
                .max((out_kg_s - vent).abs());
        }
        most = most.max(g.held_kg);
        covered = covered.max(g.covered_share);
        if tick < COLD {
            lowest = lowest.min(drum(&s));
            cooled = drum(&s);
            let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
            let duty = node.column_duty.unwrap().condenser_w;
            uncondensed += (duty - condenser(&s).capacity_w) / STORE;
            assert_eq!(out_kg_s, 0.0, "the vent shut in the cold");
        } else {
            highest = highest.max(drum(&s));
            vented += out_kg_s * DT;
        }
    }
    let s = engine.snapshot();
    println!(
        "M94 {solver}: drum lowest {lowest:.0} Pa, back at most {highest:.0}, at the end {:.0}; \
         gas at most {most:.3} kg over {covered:.3} of the tubes, {vented:.3} kg vented, {:.3} \
         left; books {worst_mass:.1e} kg/s {worst_heat:.1} W; flows by hand to {worst_flow:.1e}",
        drum(&s),
        gas(&s).held_kg
    );
    assert!(lowest > 1.05e5 && lowest < 1.09e5, "{lowest}");
    assert!((highest - VENT_SET).abs() < BAND, "{highest}");
    assert!(vented > 0.1, "{vented}");
    assert!((drum(&s) - SET).abs() < 0.03e5, "{}", drum(&s));
    assert!(
        worst_mass < 1e-8 && worst_heat < 20.0,
        "{worst_mass} {worst_heat}"
    );
    assert!(worst_flow < 1e-6, "{worst_flow}");

    // The cold's fall by hand (ideal gas): the vapour left uncondensed over what
    // the overhead stores a pascal, and the room the gas itself takes up.
    let volume = holdup(&engine).condenser.unwrap().overhead_volume.value();
    let room = most / MOLAR_MASS * R * T_MAIN / volume;
    println!(
        "M94 {solver}: the drum fell {:.0} Pa: vapour {uncondensed:.0}, gas {room:.0}",
        first - cooled
    );
    assert!(room > 2500.0, "{room}");
    assert!((cooled - first - uncondensed - room).abs() < 0.05 * room);

    // The tubes covered, by hand: the gas's volume over the condenser's shell
    // (4.61 litres a square metre of UA/850, §80.3) and the drum's own room.
    let st = state(&engine);
    let shell = st.condenser_ua.unwrap().value() / 850.0 * 4.61e-3;
    let g = gas(&s);
    let volume = g.held_kg / MOLAR_MASS * R * T_MAIN / drum(&s);
    let room = volume / g.covered_share - shell;
    let full = holdup(&engine).drum_volume.value();
    let liquid = full - room;
    let density = st.drum_liquid.value() / liquid;
    println!("shell {shell:.2} m³, drum {full} m³, its liquid {density:.0} kg/m³");
    assert!((560.0..700.0).contains(&density), "{density}");
}

#[test]
fn slow_the_supply_holds_the_drum_out_of_a_vacuum_newton() {
    cold_manual("newton");
}

#[test]
fn slow_the_supply_holds_the_drum_out_of_a_vacuum_simple() {
    cold_manual("simple");
}

/// **The main lost, the vacuum is back**: its pressure is the operator's to
/// move, and no gas comes from a main below the drum. Its temperature and its
/// gas are not, the overhead holding one gas at one temperature.
#[test]
fn slow_the_main_lost_the_vacuum_is_back() {
    let mut engine = engine(&with_gas(), "newton");
    run(&mut engine, 20);
    let node = engine.graph.find_node("nitrogen_main").unwrap();
    engine
        .apply(Command::SetReservoirPressure {
            node,
            pressure: Pascal(0.5e5),
        })
        .unwrap();
    assert_eq!(declared(&engine).supply_pressure.value(), 0.5e5);
    let refused = engine
        .apply(Command::SetSourceTemperature {
            node,
            temperature: Kelvin(400.0),
        })
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("its temperature cannot be moved"),
        "{refused}"
    );
    let NodeKind::Source { composition, .. } = engine.graph.node(node).kind.clone() else {
        panic!("a source")
    };
    let refused = engine
        .apply(Command::SetSourceComposition { node, composition })
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("its composition cannot be moved"),
        "{refused}"
    );
    operate(&mut engine, ControlMode::Manual, 5.0);
    let s = run(&mut engine, 4000);
    println!("M94 the main lost: drum {:.0} Pa", drum(&s));
    assert_eq!(gas(&s).held_kg, 0.0);
    assert!(drum(&s) < 0.80e5, "{}", drum(&s));
}

/// **The flare's pressure reaches the column's own copies** of it, its relief's
/// and its vent's: before M94 moving it moved the relief's vent not at all.
#[test]
fn the_flares_pressure_reaches_both_valves() {
    let mut engine = engine(&with_gas(), "newton");
    let node = engine.graph.find_node("flare").unwrap();
    engine
        .apply(Command::SetReservoirPressure {
            node,
            pressure: Pascal(1.3e5),
        })
        .unwrap();
    let condenser = holdup(&engine).condenser.unwrap();
    assert_eq!(condenser.relief.unwrap().flare_pressure.value(), 1.3e5);
    let gas = condenser.make_up_gas.unwrap();
    assert_eq!(gas.flare_pressure.value(), 1.3e5);
    assert!((gas.supply_pressure.value() - MAIN).abs() < 1e-6);
}
