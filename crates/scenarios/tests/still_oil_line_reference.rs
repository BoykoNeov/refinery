//! M92.5a — `[fidelity] line_flash = "none_with_gases"` (docs/DESIGN.md
//! §89.14): gas and liquid in one stream where a gas joins the oil, and the
//! oil before that a liquid that never boils, so a crude unit written for
//! `"none"` can feed a reactor on mixed hydrogen in one plant.
//!
//! An inline plant: gas oil from a drum, lifted by a pump through a control
//! valve and a check valve, meets hydrogen at a junction and leaves through a
//! valve; the drum's level sets the oil's flow. And the shipped drum plant
//! (`crude_unit_overhead.toml`), carried by the new value as by `"none"`.

use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::Kelvin;
use refinery_core::Engine;

const CRUDE: &str = include_str!("../../../scenarios/crude_unit_overhead.toml");

const FEED: &str = r#"
[nodes.supply]
type = "source"
pressure_bar = 8.0
temperature_c = 375.0
composition = { diesel = 0.2, gas_oil = 0.8 }

[nodes.drum]
type = "tank"
area_m2 = 4.0
height_m = 6.0
initial_level_m = 3.0
temperature_c = 375.0
composition = { diesel = 0.2, gas_oil = 0.8 }

[nodes.pump]
type = "pump"
h0_m = 2200.0
a = 500000.0
on = true

[nodes.charge_valve]
type = "valve"
kv = 30.0
opening = 0.4

[nodes.oil_check]
type = "check_valve"
kv = 200.0
full_open_bar = 0.1

[[pipes]]
name = "supply_line"
from = "supply"
to = "drum"
length_m = 100.0
diameter_m = 0.08

[[pipes]]
name = "suction"
from = "drum"
to = "pump"
length_m = 10.0
diameter_m = 0.2

[[pipes]]
name = "discharge"
from = "pump"
to = "charge_valve"
length_m = 30.0
diameter_m = 0.15

[[pipes]]
name = "valve_line"
from = "charge_valve"
to = "oil_check"
length_m = 5.0
diameter_m = 0.15

[[pipes]]
name = "oil_line"
from = "oil_check"
to = "mix"
length_m = 5.0
diameter_m = 0.15

[[controls]]
name = "drum_level"
measurement = { node = "drum", variable = "level" }
actuator = { loop = "charge_flow" }
algorithm = "pi"
mode = "auto"
action = "direct"
setpoint_m = 2.5
gain_per_m = 0.3
integral_time_s = 600.0
initial_output = 0.5
range_min_kg_per_s = 0.05
range_max_kg_per_s = 30.0

[[controls]]
name = "charge_flow"
measurement = { pipe = "discharge", variable = "flow" }
actuator = "charge_valve"
algorithm = "pi"
mode = "auto"
action = "reverse"
setpoint_kg_per_s = 14.5
gain_per_kg_per_s = 0.005
integral_time_s = 5.0
initial_output = 0.4
"#;

/// The mixed line of `gas_liquid_line_reference`, its oil supply replaced by
/// the drum and its pump.
fn plant(solver: &str) -> String {
    let mixed = crate::gas_liquid_line_reference::plant(solver, 0.5)
        .replace("equilibrium_with_gases", "none_with_gases");
    let cut = |src: String, from: &str| {
        let start = src.find(from).unwrap();
        let end = src[start + 1..].find("\n[").unwrap() + start + 1;
        format!("{}{}", &src[..start], &src[end..])
    };
    let mixed = cut(mixed, "\n[nodes.oil]");
    let mixed = cut(mixed, "\n[[pipes]]\nname = \"oil_line\"");
    format!("{mixed}{FEED}")
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

fn run(engine: &mut Engine, ticks: u32) -> Snapshot {
    for t in 0..ticks {
        engine.tick().unwrap_or_else(|e| panic!("tick {t}: {e}"));
    }
    engine.snapshot()
}

fn stream<'a>(s: &'a Snapshot, pipe: &str) -> &'a refinery_core::stream::Stream {
    &s.edges.iter().find(|e| e.name == pipe).unwrap().stream
}

/// **The oil is liquid until the hydrogen joins it, and boils into it from
/// there**: the drum's level above its setpoint asks for more than comes in,
/// through the pump between them.
fn oil_meets_hydrogen(solver: &str) {
    let mut engine = build(&plant(solver)).unwrap();
    let s = run(&mut engine, 60);
    for pipe in ["suction", "discharge", "valve_line", "oil_line"] {
        let oil = stream(&s, pipe);
        assert!(oil.mass_flow.value() > 1.0, "{pipe} flows");
        assert_eq!(oil.vapour_fraction, None, "{pipe} is all liquid");
    }
    let mixed = stream(&s, "mixed_line");
    let arriving =
        stream(&s, "oil_line").mass_flow.value() + stream(&s, "hydrogen_line").mass_flow.value();
    assert!((mixed.mass_flow.value() - arriving).abs() < 1e-5 * arriving);
    let vapour = mixed.vapour_fraction.expect("the mixed line boils");
    assert!(
        vapour > mixed.composition.fractions()[2],
        "{vapour}: oil in the vapour beside the hydrogen"
    );
    let level = s.controls.iter().find(|c| c.name == "drum_level").unwrap();
    assert!(level.output > 0.5, "a drum over its level is drained");
}

#[test]
fn oil_from_a_drum_meets_hydrogen_newton() {
    oil_meets_hydrogen("newton");
}

#[test]
fn oil_from_a_drum_meets_hydrogen_simple() {
    oil_meets_hydrogen("simple");
}

/// The crude unit on a solver and a line flash, `ticks` on.
fn crude(solver: &str, line_flash: &str, ticks: u32) -> Snapshot {
    let src = CRUDE
        .replace("flow = \"newton\"", &format!("flow = \"{solver}\""))
        .replace(
            "[fidelity]",
            &format!("[fidelity]\nline_flash = \"{line_flash}\""),
        );
    run(&mut build(&src).unwrap(), ticks)
}

/// **A crude unit is carried as `"none"` carries it**: every flow, temperature
/// and pressure of the drum plant within its solver's tolerance. Not to the bit:
/// a plant that carries vapour solves each tick again on that tick's states
/// (M55.0, §60.0), a plant on `"none"` on the last one's.
fn a_crude_unit_keeps_its_numbers(solver: &str, within: f64) {
    let (still, none) = (
        crude(solver, "none_with_gases", 300),
        crude(solver, "none", 300),
    );
    let mut worst = 0.0_f64;
    let mut check = |what: &str, a: f64, b: f64| {
        let gap = (a - b).abs() / b.abs().max(1.0);
        assert!(gap < within, "{what}: {a} against {b}");
        worst = worst.max(gap);
    };
    for (a, b) in still.edges.iter().zip(&none.edges) {
        assert_eq!(a.stream.vapour_fraction, None, "{}", a.name);
        let (a, name, b) = (&a.stream, &a.name, &b.stream);
        check(name, a.mass_flow.value(), b.mass_flow.value());
        check(name, a.temperature.value(), b.temperature.value());
    }
    for (a, b) in still.nodes.iter().zip(&none.nodes) {
        check(&a.name, a.pressure_pa, b.pressure_pa);
        check(&a.name, a.temperature_k, b.temperature_k);
    }
    println!("M92_5a {solver}: the crude unit within {worst:.1e}");
}

#[test]
fn a_crude_unit_keeps_its_numbers_newton() {
    a_crude_unit_keeps_its_numbers("newton", 1e-7);
}

#[test]
fn a_crude_unit_keeps_its_numbers_simple() {
    a_crude_unit_keeps_its_numbers("simple", 1e-7);
}

fn refused(src: &str, needle: &str) {
    let e = build(src)
        .err()
        .unwrap_or_else(|| panic!("must refuse: {needle}"));
    assert!(e.contains(needle), "{e}");
}

/// **What reads a liquid alone stands only where no gas arrives**, and the
/// rules of a plant whose lines carry vapour hold.
#[test]
fn what_the_still_oil_does_not_carry_is_refused() {
    let base = plant("newton");
    // A tank past the junction.
    refused(
        &base.replace(
            "[nodes.product]\ntype = \"sink\"\npressure_bar = 120.0\n",
            "[nodes.product]\ntype = \"tank\"\narea_m2 = 4.0\nheight_m = 6.0\ninitial_level_m = 1.0\n",
        ),
        "'product' where gas reaches it",
    );
    // Its oil never boils in the lines, so its pump may have a suction curve
    // (M98.2, docs/DESIGN.md §98): refused before.
    build(&base.replace("h0_m = 2200.0", "h0_m = 2200.0\nnpsh_required_m = 3.0"))
        .expect("a suction curve where the oil is still");
    refused(
        &base.replace("h0_m = 2200.0", "h0_m = 2200.0\ngas_fill_time_s = 3.0"),
        "gas_fill_time_s",
    );
    // Two pumps joined by one pipe.
    refused(
        &base
            .replace("to = \"pump\"", "to = \"booster\"")
            .replace(
                "[nodes.oil_check]",
                "[nodes.booster]\ntype = \"pump\"\nh0_m = 20.0\na = 1000.0\non = true\n\n\
                 [nodes.oil_check]",
            )
            .replace(
                "[[controls]]\nname = \"drum_level\"",
                "[[pipes]]\nname = \"between\"\nfrom = \"booster\"\nto = \"pump\"\n\
                 length_m = 5.0\ndiameter_m = 0.2\n\n[[controls]]\nname = \"drum_level\"",
            ),
        "'between' joining two pumps",
    );
    // A separator's oil carries its gas dissolved: no tank for it.
    let reactor =
        crate::hydrocracker_mixed_plant::PLANT.replace("equilibrium_with_gases", "none_with_gases");
    build(&reactor).expect("the mixed hydrocracker loads on it too");
    refused(
        &reactor.replace(
            "[nodes.product]\ntype = \"sink\"\npressure_bar = 10.0\n",
            "[nodes.product]\ntype = \"tank\"\narea_m2 = 4.0\nheight_m = 6.0\ninitial_level_m = 1.0\n",
        ),
        "'product' where gas reaches it",
    );
    // The oil a gas reaches still boils: its furnace needs cells.
    let furnace = "[nodes.mix]\ntype = \"furnace\"\nduty_mw = 1.0\n\
                   coil_heat_capacity_mj_per_k = 2.0\ncoil_ua_kw_per_k = 100.0\n\
                   coil_temperature_c = 380.0\nflame_temperature_c = 1951.1\n\
                   tube_failure_c = 650.0\ntube_rupture_area_cm2 = 1.0\n\
                   fluid_heating_value_mj_per_kg = 42.8";
    let heated = |place: &str| {
        let furnace = furnace.replace("nodes.mix", "nodes.heater");
        format!(
            "{}\n{furnace}\n",
            base.replace(
                &format!("to = \"{place}\""),
                &format!(
                    "to = \"heater\"\nlength_m = 5.0\ndiameter_m = 0.15\n\n[[pipes]]\n\
                     name = \"heated\"\nfrom = \"heater\"\nto = \"{place}\""
                ),
            )
        )
    };
    refused(&heated("letdown"), "declaring no coil_cells");
    build(&heated("oil_check")).expect("an oil-only coil may be lumped");
}

/// **An oil that never boils on the line may not be fed boiling** (M52, §57):
/// refused at load and by the supply's command, as on `"none"`.
#[test]
fn a_boiling_supply_is_refused() {
    let base = plant("newton");
    refused(
        &base.replace("pressure_bar = 8.0", "pressure_bar = 0.5"),
        "is boiling",
    );
    let mut engine = build(&base).unwrap();
    let supply = engine.graph.find_node("supply").unwrap();
    let refusal = engine
        .apply(Command::SetSourceTemperature {
            node: supply,
            temperature: Kelvin(560.0 + 273.15),
        })
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("would be boiling"), "{refusal}");
}
