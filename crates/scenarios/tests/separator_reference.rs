//! M92.3a — a high-pressure separator (docs/DESIGN.md §89.5).
//!
//! An inline plant: gas oil and hydrogen from two supplies meet at a junction
//! at 65 °C, as after a hydrocracker's effluent cooler, and flow into a closed
//! drum at 120 bar. The gas leaves at the top through a valve, the liquid at
//! the bottom through a valve a level loop holds.

use refinery_core::energy::T_REF;
use refinery_core::graph::{ControlMode, NodeKind, SeparatorState};
use refinery_core::snapshot::{Command, EdgeSnapshot, NodeSnapshot, Snapshot};
use refinery_core::units::{SquareMeter, Watt, R_GAS};
use refinery_core::Engine;

/// The plant on a solver, the drum starting at `level` metres.
fn plant(solver: &str, level: f64) -> String {
    format!(
        r#"
[meta]
name = "separator"
description = "Cold oil and hydrogen parting in a high-pressure drum."

[simulation]
dt = 0.5

[fidelity]
flow = "{solver}"
thermo = "trouton"
line_flash = "equilibrium_with_gases"

[[components]]
name = "naphtha"
tb_c = 110.0
molar_mass_kg_per_mol = 0.105
density_kg_per_m3 = 740.0
cp_j_per_kg_k = 2200.0

[[components]]
name = "diesel"
tb_c = 300.0
molar_mass_kg_per_mol = 0.22
density_kg_per_m3 = 850.0
cp_j_per_kg_k = 2500.0
[[components.gas_solubility]]
gas = "hydrogen"
stand_in = "n-octadecane"
a_mpa = 97.851554892479598
b_mpa = 85.4328148338669
c_mpa_per_k = -0.31686060714807701
held_above_c = 150.05

[[components]]
name = "gas_oil"
tb_c = 380.0
molar_mass_kg_per_mol = 0.30
density_kg_per_m3 = 900.0
cp_j_per_kg_k = 2400.0
[[components.gas_solubility]]
gas = "hydrogen"
stand_in = "n-eicosane"
a_mpa = 117.55717829642199
b_mpa = 97.048355832363995
c_mpa_per_k = -0.37114383527897199
held_above_c = 150.05

[[components]]
name = "hydrogen"
phase = "gas"
tb_c = -252.87
molar_mass_kg_per_mol = 0.002016
cp_j_per_kg_k = 14300.0

[nodes.oil]
type = "source"
pressure_bar = 126.0
temperature_c = 65.0
composition = {{ naphtha = 0.1, diesel = 0.3, gas_oil = 0.6 }}

[nodes.hydrogen]
type = "source"
pressure_bar = 126.0
temperature_c = 65.0
composition = {{ hydrogen = 1.0 }}

[nodes.mix]
type = "junction"

[nodes.drum]
type = "separator"
area_m2 = 2.5
height_m = 6.0
initial_level_m = {level}
pressure_bar = 120.0
temperature_c = 65.0
composition = {{ naphtha = 0.1, diesel = 0.3, gas_oil = 0.6 }}
gas_outlet = "gas_line"
liquid_outlet = "liquid_line"

[nodes.gas_valve]
type = "valve"
kv = 100.0
opening = 0.5
x_t = 0.7

[nodes.liquid_valve]
type = "valve"
kv = 30.0
opening = 0.5

[nodes.recycle]
type = "sink"
pressure_bar = 110.0
temperature_c = 65.0
composition = {{ hydrogen = 1.0 }}

[nodes.product]
type = "sink"
pressure_bar = 10.0
temperature_c = 65.0
composition = {{ gas_oil = 1.0 }}

[[pipes]]
name = "oil_line"
from = "oil"
to = "mix"
length_m = 50.0
diameter_m = 0.10

[[pipes]]
name = "hydrogen_line"
from = "hydrogen"
to = "mix"
length_m = 50.0
diameter_m = 0.08

[[pipes]]
name = "feed_line"
from = "mix"
to = "drum"
length_m = 20.0
diameter_m = 0.15

[[pipes]]
name = "gas_line"
from = "drum"
to = "gas_valve"
length_m = 10.0
diameter_m = 0.10

[[pipes]]
name = "recycle_line"
from = "gas_valve"
to = "recycle"
length_m = 20.0
diameter_m = 0.10

[[pipes]]
name = "liquid_line"
from = "drum"
to = "liquid_valve"
length_m = 10.0
diameter_m = 0.10

[[pipes]]
name = "product_line"
from = "liquid_valve"
to = "product"
length_m = 20.0
diameter_m = 0.10

[[controls]]
name = "drum_level"
algorithm = "pi"
mode = "auto"
gain_per_m = 0.5
integral_time_s = 120.0
initial_output = 0.5
measurement = {{ node = "drum", variable = "level" }}
actuator = "liquid_valve"
setpoint_m = 2.0
"#
    )
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

fn node<'a>(snapshot: &'a Snapshot, name: &str) -> &'a NodeSnapshot {
    snapshot.nodes.iter().find(|n| n.name == name).unwrap()
}

fn drum(s: &Snapshot) -> &SeparatorState {
    match &node(s, "drum").kind {
        NodeKind::Separator(d) => d,
        other => panic!("{other:?}"),
    }
}

fn edge<'a>(snapshot: &'a Snapshot, name: &str) -> &'a EdgeSnapshot {
    snapshot.edges.iter().find(|e| e.name == name).unwrap()
}

fn flow(snapshot: &Snapshot, name: &str) -> f64 {
    edge(snapshot, name).stream.mass_flow.value()
}

const HYDROGEN: usize = 3;
const MOLAR_MASS: [f64; 4] = [0.105, 0.22, 0.30, 0.002016];
const CP: [f64; 4] = [2200.0, 2500.0, 2400.0, 14300.0];
const DT: f64 = 0.5;

fn close(found: f64, expected: f64, relative: f64, what: &str) {
    assert!(
        (found - expected).abs() <= relative * expected.abs(),
        "{what}: {found}, expected {expected}"
    );
}

/// What the drum holds of each component [kg], from its two phases.
fn held(d: &SeparatorState) -> [f64; 4] {
    std::array::from_fn(|c| {
        [&d.contents.gas, &d.contents.liquid]
            .iter()
            .map(|phase| phase.mass.value() * phase.composition.fractions()[c])
            .sum()
    })
}

/// `cp·(T − T_REF)` of a mixture [J/kg]: the plant's constant heat capacities.
fn sensible(fractions: &[f64], temperature: f64) -> f64 {
    let cp: f64 = fractions.iter().zip(CP).map(|(w, cp)| w * cp).sum();
    cp * (temperature - T_REF.value())
}

/// Every state the drum shows, by hand: the two phases' volumes fill it; the
/// gas is ideal, `P = n·R·T/V_gas`; the liquid outlet carries the liquid and
/// the gas outlet the gas, evaporated oil included.
fn check_state(s: &Snapshot) {
    let d = drum(s);
    let gas = &d.contents.gas;
    let gas_volume = 15.0 - 2.5 * d.level().value();
    let moles: f64 = (0..4)
        .map(|c| gas.mass.value() * gas.composition.fractions()[c] / MOLAR_MASS[c])
        .sum();
    close(
        d.contents.pressure.value(),
        moles * R_GAS * d.temperature.value() / gas_volume,
        1e-9,
        "the drum's pressure, n·R·T/V_gas",
    );
    close(
        held(d).iter().sum(),
        d.mass.value(),
        1e-12,
        "the two phases' mass",
    );
    assert_eq!(
        node(s, "drum").separator_level_m,
        Some(d.level().value()),
        "the published level"
    );
    assert_eq!(node(s, "mix").separator_level_m, None);
}

/// One tick's books: each component, and the first law for a rigid drum,
/// `ΔH = Σ ṁ·h·dt + V̄_gas·ΔP`, `H` with the evaporated oil's latent heat, each
/// stream at the temperature it crosses the drum's wall with.
fn check_books(before: &Snapshot, after: &Snapshot, heat: f64) {
    let (d0, d1) = (drum(before), drum(after));
    let enthalpy = |d: &SeparatorState| {
        d.mass.value() * sensible(d.composition.fractions(), d.temperature.value())
            + d.contents.gas.mass.value() * d.contents.gas_latent.value()
    };
    let (mut brought, mut in_heat) = ([0.0; 4], heat * DT);
    for (name, sign) in [
        ("feed_line", 1.0),
        ("gas_line", -1.0),
        ("liquid_line", -1.0),
    ] {
        let stream = &edge(after, name).stream;
        let mass = sign * stream.mass_flow.value() * DT;
        let fractions = stream.composition.fractions();
        for c in 0..4 {
            brought[c] += mass * fractions[c];
        }
        // Leaving, a stream is still at the drum's own temperature.
        let temperature = if sign > 0.0 {
            stream.temperature
        } else {
            d0.temperature
        };
        in_heat += mass
            * (sensible(fractions, temperature.value()) + stream.latent.map_or(0.0, |l| l.value()));
    }
    let (h0, h1) = (held(d0), held(d1));
    for c in 0..4 {
        let error = h1[c] - h0[c] - brought[c];
        assert!(
            error.abs() < 1e-9 * d1.mass.value(),
            "component {c}'s books are {error} kg out"
        );
    }
    let mean_gas = 0.5 * (d0.contents.gas_volume().value() + d1.contents.gas_volume().value());
    let squeeze = mean_gas * (d1.contents.pressure.value() - d0.contents.pressure.value());
    let error = enthalpy(d1) - enthalpy(d0) - in_heat - squeeze;
    // 1 J/K of rounding on some 14 MJ/K.
    assert!(
        error.abs() < 1e-7 * enthalpy(d1).abs(),
        "the heat balance is {error} J out of {}",
        enthalpy(d1)
    );
}

/// At load the drum reads what the file declares, to the bit's neighbourhood,
/// with its hydrogen over an oil already holding its share.
#[test]
fn it_loads_at_its_declared_pressure_and_level() {
    let s = build(&plant("newton", 2.0)).unwrap().snapshot();
    let d = drum(&s);
    assert_eq!(d.contents.pressure.value(), 120.0e5);
    close(d.level().value(), 2.0, 1e-9, "the level");
    close(d.temperature.value(), 338.15, 1e-12, "the temperature");
    check_state(&s);
    // The declared oil: its cuts as the file has them, the evaporated part
    // (which the gas space holds) included.
    let h = held(d);
    let oil: f64 = h[..3].iter().sum();
    for (c, share) in [0.1, 0.3, 0.6].into_iter().enumerate() {
        close(h[c] / oil, share, 1e-12, "the oil's cut");
    }
    // Dissolved hydrogen, some 0.1–0.2 % of the oil by mass at 120 bar.
    let dissolved = d.contents.liquid.composition.fractions()[HYDROGEN];
    assert!((1e-3..2e-3).contains(&dissolved), "{dissolved}");
}

/// The books and the state, tick by tick, through a start, a level change by
/// hand, a depressuring and a fire on the drum.
fn the_books_close(solver: &str) {
    let mut engine = build(&plant(solver, 2.0)).unwrap();
    let at = |e: &Engine, name: &str| node(&e.snapshot(), name).id;
    let (gas_valve, drum_node) = (at(&engine, "gas_valve"), at(&engine, "drum"));
    let mut heat = 0.0;
    let mut pressures = Vec::new();
    for tick in 0..90 {
        if tick == 30 {
            engine
                .apply(Command::SetValveOpening {
                    node: gas_valve,
                    opening: 1.0,
                })
                .unwrap();
        }
        if tick == 60 {
            heat = 5.0e6;
            engine
                .apply(Command::SetHeatInput {
                    node: drum_node,
                    power: Watt(heat),
                })
                .unwrap();
        }
        let before = engine.snapshot();
        engine.tick().unwrap();
        let after = engine.snapshot();
        check_books(&before, &after, heat);
        check_state(&after);
        // The pressure the flows were solved at and the one the flash finds:
        // the solve holds the capacitance and the shares of the tick's start.
        let solved = node(&after, "drum").pressure_pa;
        let flashed = drum(&after).contents.pressure.value();
        assert!(
            (solved - flashed).abs() < 2e-3 * flashed,
            "tick {tick}: solved {solved} Pa, flashed {flashed} Pa"
        );
        pressures.push((flashed, drum(&after).clone()));
    }
    // The gas valve opened: the pressure falls, and hydrogen leaves the oil
    // with it (Henry's law: the dissolved share goes as the pressure).
    let (p29, d29) = &pressures[29];
    let (p59, d59) = &pressures[59];
    assert!(p59 < &(p29 - 1.0e5), "{p29} then {p59} Pa");
    let dissolved = |d: &SeparatorState| d.contents.liquid.composition.fractions()[HYDROGEN];
    close(
        dissolved(d59) / dissolved(d29),
        p59 / p29,
        0.01,
        "the dissolved hydrogen's fall",
    );
    // The fire: 5 MW on some 4 t of oil, against the same stretch without.
    assert!(pressures[89].1.temperature.value() > d59.temperature.value() + 0.1);
}

#[test]
fn the_books_close_newton() {
    the_books_close("newton");
}

#[test]
fn slow_the_books_close_simple() {
    the_books_close("simple");
}

/// The level loop brings the drum to its setpoint, and the oil that enters
/// leaves; the hydrogen's own path is the top's, less what dissolves.
fn the_level_is_held(solver: &str) -> [f64; 4] {
    let mut engine = build(&plant(solver, 1.5)).unwrap();
    for _ in 0..2400 {
        engine.tick().unwrap();
    }
    let s = engine.snapshot();
    let d = drum(&s);
    assert!(
        (d.level().value() - 2.0).abs() < 1e-3,
        "{}",
        d.level().value()
    );
    close(
        flow(&s, "gas_line") + flow(&s, "liquid_line"),
        flow(&s, "feed_line"),
        1e-4,
        "what leaves",
    );
    // The gas outlet is hydrogen but for the oil evaporated into it; the
    // liquid outlet oil but for the hydrogen dissolved in it.
    let hydrogen = |name: &str| edge(&s, name).stream.composition.fractions()[HYDROGEN];
    assert!(hydrogen("gas_line") > 0.97, "{}", hydrogen("gas_line"));
    assert!(
        hydrogen("liquid_line") < 2e-3,
        "{}",
        hydrogen("liquid_line")
    );
    [
        d.contents.pressure.value(),
        d.temperature.value(),
        flow(&s, "gas_line"),
        flow(&s, "liquid_line"),
    ]
}

/// The solvers agree at the settled state.
#[test]
fn slow_the_level_is_held_and_the_solvers_agree() {
    let newton = std::thread::spawn(|| the_level_is_held("newton"));
    let simple = the_level_is_held("simple");
    for (n, s) in newton.join().unwrap().into_iter().zip(simple) {
        close(n, s, 1e-6, "Newton against the game solver");
    }
}

/// The same plant twice, to the bit.
#[test]
fn it_is_deterministic() {
    let run = || {
        let mut engine = build(&plant("newton", 2.0)).unwrap();
        for _ in 0..40 {
            engine.tick().unwrap();
        }
        serde_json::to_string(&engine.snapshot()).unwrap()
    };
    assert_eq!(run(), run());
}

/// Runs `src` with the level loop in manual and its valve at `opening` until
/// it stops, and gives the message.
fn runs_until_it_stops(src: &str, opening: f64) -> String {
    let mut engine = build(src).unwrap();
    let s = engine.snapshot();
    engine
        .apply(Command::SetControllerMode {
            loop_id: s.controls[0].id,
            mode: ControlMode::Manual,
        })
        .unwrap();
    engine
        .apply(Command::SetValveOpening {
            node: node(&s, "liquid_valve").id,
            opening,
        })
        .unwrap();
    for _ in 0..200 {
        if let Err(e) = engine.tick() {
            return e.to_string();
        }
    }
    panic!("it never stopped");
}

/// At either end the drum halts the run by name: what it then does is M92.3b.
#[test]
fn it_halts_by_name_full_and_dry() {
    for solver in ["newton", "simple"] {
        let full = runs_until_it_stops(&plant(solver, 5.6), 0.0);
        assert!(
            full.contains("separator 'drum' is full") && full.contains("gas_line"),
            "{full}"
        );
        // Little liquid and little oil coming: the bottom outruns it.
        let starved = plant(solver, 0.05).replace(
            "from = \"oil\"\nto = \"mix\"\nlength_m = 50.0\ndiameter_m = 0.10",
            "from = \"oil\"\nto = \"mix\"\nlength_m = 50.0\ndiameter_m = 0.03",
        );
        let dry = runs_until_it_stops(&starved, 1.0);
        assert!(
            dry.contains("separator 'drum' has run out of liquid") && dry.contains("liquid_line"),
            "{dry}"
        );
    }
}

/// A hole in either outlet loses that outlet's phase: the pipe is split at the
/// hole, and its half at the drum is still the outlet.
#[test]
fn a_hole_in_an_outlet_loses_its_phase() {
    for (pipe, hydrogen) in [("gas_line", true), ("liquid_line", false)] {
        let src = plant("newton", 2.0)
            .replace(
                &format!("name = \"{pipe}\"\n"),
                &format!("name = \"{pipe}\"\nleak_to = \"outside\"\n"),
            )
            .replace(
                "[nodes.mix]",
                "[nodes.outside]\ntype = \"atmosphere\"\n\n[nodes.mix]",
            );
        let mut engine = build(&src).unwrap();
        engine.tick().unwrap();
        let id = edge(&engine.snapshot(), pipe).id;
        engine
            .apply(Command::PuncturePipe {
                edge: id,
                area: SquareMeter(1.0e-4),
            })
            .unwrap();
        for _ in 0..5 {
            let before = engine.snapshot();
            engine.tick().unwrap();
            check_books(&before, &engine.snapshot(), 0.0);
        }
        let s = engine.snapshot();
        assert!(edge(&s, pipe).leak_mass_flow > 0.1, "{pipe}");
        let leak = &edge(&s, &format!("{pipe}__leak")).stream.composition;
        assert_eq!(leak.fractions()[HYDROGEN] > 0.9, hydrogen, "{pipe}");
    }
}

/// A trip may watch the drum's level.
#[test]
fn a_trip_watches_the_level() {
    let src = plant("newton", 2.0)
        + r#"
[[trips]]
name = "drum_high"
measurement = { node = "drum", variable = "level" }
direction = "high"
limit_m = 2.02
actions = [{ valve = "gas_valve", position = 0.0 }]
"#;
    let mut engine = build(&src).unwrap();
    for _ in 0..12 {
        engine.tick().unwrap();
    }
    assert!(flow(&engine.snapshot(), "gas_line").abs() < 1e-6);
    let beyond = build(&src.replace("limit_m = 2.02", "limit_m = 5.9"))
        .err()
        .unwrap();
    assert!(beyond.contains("5.69"), "{beyond}");
}

/// What the loader refuses, each by name.
#[test]
fn the_loader_refuses() {
    let good = plant("newton", 2.0);
    let cases: &[(&str, &str, &str)] = &[
        ("gas_outlet = \"gas_line\"", "gas_outlet = \"feed_line\"", "each must be a pipe declared from it"),
        ("gas_outlet = \"gas_line\"", "gas_outlet = \"nowhere\"", "each must be a pipe declared from it"),
        ("gas_outlet = \"gas_line\"", "gas_outlet = \"liquid_line\"", "both its gas and its liquid outlet"),
        ("initial_level_m = 2", "initial_level_m = 5.8", "outside (0, 5.69"),
        ("initial_level_m = 2", "initial_level_m = 0.0", "outside (0, 5.69"),
        ("area_m2 = 2.5", "area_m2 = 0.0", "area_m2 = 0"),
        ("setpoint_m = 2.0", "setpoint_m = 5.8", "5.69"),
        (
            "composition = { naphtha = 0.1, diesel = 0.3, gas_oil = 0.6 }\ngas_outlet",
            "composition = { gas_oil = 0.9, hydrogen = 0.1 }\ngas_outlet",
            "declares a gas in `composition`",
        ),
        (
            "gas_outlet = \"gas_line\"",
            "gas_composition = { gas_oil = 1.0 }\ngas_outlet = \"gas_line\"",
            "declares a liquid cut in `gas_composition`",
        ),
        (
            "[[controls]]",
            "[[pipes]]\nname = \"third\"\nfrom = \"drum\"\nto = \"product\"\nlength_m = 5.0\ndiameter_m = 0.05\n\n[[controls]]",
            "a third pipe leaving it, 'third'",
        ),
        (
            "from = \"mix\"\nto = \"drum\"",
            "from = \"mix\"\nto = \"product\"",
            "no pipe feeding it",
        ),
    ];
    for (from, to, expected) in cases {
        assert_eq!(good.matches(from).count(), 1, "{from}");
        let error = build(&good.replace(from, to)).err().unwrap_or_default();
        assert!(error.contains(expected), "{to}: {error}");
    }
}

/// Starts with the two supplies' pressures mismatched, each of which stopped
/// before M92.3a's solver work: oil (bar), hydrogen (bar), tick (s), level (m).
/// Oil and hydrogen meeting ahead of a drum that gives way feed back on their
/// own split, and the re-solves are relaxed (docs/DESIGN.md §89.5).
const MISMATCHED: [(&str, &str, &str, f64); 6] = [
    ("122.0", "126.0", "0.5", 2.0),
    ("122.0", "150.0", "0.1", 0.3),
    ("122.0", "150.0", "0.1", 5.0),
    ("126.0", "121.0", "0.5", 5.0),
    ("126.0", "150.0", "0.1", 5.0),
    ("150.0", "126.0", "2.0", 2.0),
];

/// The two solvers' drums after 20 ticks from each mismatched start.
#[test]
fn slow_it_starts_from_mismatched_supplies() {
    let supply = |src: &str, name: &str, bar: &str| {
        let at = |bar: &str| format!("[nodes.{name}]\ntype = \"source\"\npressure_bar = {bar}");
        assert_eq!(src.matches(&at("126.0")).count(), 1);
        src.replace(&at("126.0"), &at(bar))
    };
    let ends = |solver: &str| -> Vec<[f64; 4]> {
        MISMATCHED
            .iter()
            .map(|(oil, hydrogen, dt, level)| {
                let src = plant(solver, *level).replace("dt = 0.5", &format!("dt = {dt}"));
                let src = supply(&supply(&src, "oil", oil), "hydrogen", hydrogen);
                let mut engine = build(&src).unwrap();
                for tick in 0..20 {
                    engine.tick().unwrap_or_else(|e| {
                        panic!(
                            "{solver}, {oil}/{hydrogen} bar, {dt} s, {level} m, tick {tick}: {e}"
                        )
                    });
                }
                let s = engine.snapshot();
                check_state(&s);
                let d = drum(&s);
                [
                    d.contents.pressure.value(),
                    d.temperature.value(),
                    d.mass.value(),
                    flow(&s, "feed_line"),
                ]
            })
            .collect()
    };
    let (newton, simple) = std::thread::scope(|scope| {
        let newton = scope.spawn(|| ends("newton"));
        (ends("simple"), newton.join().unwrap())
    });
    for (case, (n, s)) in MISMATCHED.iter().zip(newton.iter().zip(&simple)) {
        for (n, s) in n.iter().zip(s) {
            close(
                *n,
                *s,
                1e-5,
                &format!("{case:?}, Newton against the game solver"),
            );
        }
    }
}
