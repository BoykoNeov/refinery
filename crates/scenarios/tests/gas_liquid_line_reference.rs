//! M92.1 — a gas and a liquid in one stream (docs/DESIGN.md §89.1).
//!
//! An inline plant: hot gas oil and hydrogen from two supplies at 152 bar
//! meet at a junction, flow through a pipe and a control valve, and leave to
//! a destination at 140 bar, with `[fidelity] line_flash =
//! "equilibrium_with_gases"`. The flash itself is held to a hand calculation
//! in `refinery_solvers::gas_line_flash`'s tests; these gates hold the PLANT.

use refinery_core::snapshot::{NodeSnapshot, Snapshot};
use refinery_core::Engine;

/// The plant on a solver, its valve at `opening`.
pub(crate) fn plant(solver: &str, opening: f64) -> String {
    format!(
        r#"
[meta]
name = "gas_liquid_line"
description = "Hydrogen meeting hot gas oil at a junction; the mixed stream let down through a valve."

[simulation]
dt = 0.5

[fidelity]
flow = "{solver}"
thermo = "trouton"
line_flash = "equilibrium_with_gases"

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
pressure_bar = 160.0
temperature_c = 375.0
composition = {{ diesel = 0.2, gas_oil = 0.8 }}

[nodes.hydrogen]
type = "source"
pressure_bar = 160.0
temperature_c = 375.0
composition = {{ hydrogen = 1.0 }}

[nodes.mix]
type = "junction"

[nodes.letdown]
type = "valve"
kv = 150.0
opening = {opening}

[nodes.product]
type = "sink"
pressure_bar = 120.0
temperature_c = 300.0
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
name = "mixed_line"
from = "mix"
to = "letdown"
length_m = 20.0
diameter_m = 0.15

[[pipes]]
name = "product_line"
from = "letdown"
to = "product"
length_m = 20.0
diameter_m = 0.15
"#
    )
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

/// Run `ticks`, returning the worst iteration count a tick took.
fn run(engine: &mut Engine, ticks: u64) -> u32 {
    let mut worst = 0;
    for t in 1..=ticks {
        engine
            .tick()
            .unwrap_or_else(|e| panic!("the plant must run: tick {t}: {e}"));
        let solver = &engine.snapshot().solver;
        assert!(solver.converged, "tick {t} did not converge");
        worst = worst.max(solver.iterations);
    }
    worst
}

fn node<'a>(snapshot: &'a Snapshot, name: &str) -> &'a NodeSnapshot {
    snapshot.nodes.iter().find(|n| n.name == name).unwrap()
}

fn edge<'a>(snapshot: &'a Snapshot, name: &str) -> &'a refinery_core::stream::Stream {
    &snapshot
        .edges
        .iter()
        .find(|e| e.name == name)
        .unwrap()
        .stream
}

/// The plant's junction, mixed hydrogen and oil: (solver) → the snapshot
/// after 40 ticks.
fn settled(solver: &str) -> Snapshot {
    let mut engine = build(&plant(solver, 0.5)).unwrap();
    let worst = run(&mut engine, 40);
    assert!(worst <= 15, "{solver}: {worst} iterations at worst");
    engine.snapshot()
}

/// **Both solvers carry the mixed line alike**, to their tolerance: the
/// hydrogen and the oil each flow, meet, and leave partly vapour.
#[test]
fn both_solvers_carry_the_mixed_line_alike() {
    let (newton, simple) = (settled("newton"), settled("simple"));
    for e in ["oil_line", "hydrogen_line", "mixed_line", "product_line"] {
        let (a, b) = (edge(&newton, e), edge(&simple, e));
        assert!(
            (a.mass_flow.value() - b.mass_flow.value()).abs() <= 1e-9 * a.mass_flow.value(),
            "{e}: {} against {} kg/s",
            a.mass_flow.value(),
            b.mass_flow.value()
        );
        assert!(a.mass_flow.value() > 1.0, "{e} flows");
    }
    for n in ["mix", "letdown"] {
        let (a, b) = (node(&newton, n), node(&simple, n));
        assert!((a.temperature_k - b.temperature_k).abs() < 1e-9 * a.temperature_k);
        let (qa, qb) = (a.vapour_fraction.unwrap(), b.vapour_fraction.unwrap());
        assert!((qa - qb).abs() < 1e-9 * qa, "{n}: {qa} against {qb}");
    }
    // The one-phase lines stay one phase: no vapour share on either feed.
    assert_eq!(edge(&newton, "oil_line").vapour_fraction, None);
    assert_eq!(edge(&newton, "hydrogen_line").vapour_fraction, None);
    assert_eq!(edge(&newton, "hydrogen_line").latent, None);
}

/// **The junction is the hand calculation's.** At the state the engine
/// settles it in (pinned here), `tools/steptime/prototypes/m92_1/
/// hand_flash.py` — plain bisection and substitution, Guo 2022's law held
/// above 150.05 °C — gives the vapour's mass share 0.084 567 691 228 415.
#[test]
fn the_junction_is_the_hand_calculations() {
    let s = settled("newton");
    let mix = node(&s, "mix");
    assert!((mix.temperature_k - 645.683_632_605_379).abs() < 1e-6);
    assert!((mix.pressure_pa - 15_840_754.229_878_76).abs() < 1e-2);
    let composition = edge(&s, "mixed_line").composition.fractions().to_vec();
    for (found, expected) in composition.iter().zip([
        0.191_029_940_655_201_65,
        0.764_119_762_620_806_6,
        0.044_850_296_723_991_81,
    ]) {
        assert!(
            (found - expected).abs() < 1e-12,
            "{found} against {expected}"
        );
    }
    let q = mix.vapour_fraction.unwrap();
    assert!(
        (q - 0.084_567_691_228_415).abs() < 1e-9,
        "the hand calculation: {q}"
    );
    // It cooled as the oil evaporated into the hydrogen.
    assert!(mix.temperature_k < edge(&s, "oil_line").temperature.value() - 2.0);
}

/// **The junction closes its books**: each component's mass in equals out,
/// and the enthalpy in equals the enthalpy out, the vapour's latent heat
/// included (the condensing cuts' alone: hydrogen carries none).
#[test]
fn the_junction_closes_its_books() {
    use refinery_core::traits::EnthalpyModel;
    let s = settled("newton");
    // The plant's slate, as its file declares it.
    let member = |name: &str, tb_c: f64, molar_mass: f64, density: Option<f64>, cp: f64| {
        refinery_core::components::PseudoComponent {
            name: name.into(),
            tb: refinery_core::units::Kelvin(tb_c + 273.15),
            molar_mass: refinery_core::units::KgPerMol(molar_mass),
            density: density.map(refinery_core::units::KgPerM3),
            cp: refinery_core::units::JPerKgK(cp),
            cp_shape: None,
            phase: if density.is_some() {
                refinery_core::components::Phase::Liquid
            } else {
                refinery_core::components::Phase::Gas
            },
            dh_vap: None,
            cp_vapour: None,
            free_water: false,
        }
    };
    let slate = refinery_core::components::Slate::new(vec![
        member("diesel", 300.0, 0.22, Some(850.0), 2500.0),
        member("gas_oil", 380.0, 0.30, Some(900.0), 2400.0),
        member("hydrogen", -252.87, 0.002016, None, 14300.0),
    ])
    .unwrap();
    let (oil, hydrogen, out) = (
        edge(&s, "oil_line"),
        edge(&s, "hydrogen_line"),
        edge(&s, "mixed_line"),
    );
    for c in 0..3 {
        let inflow = oil.mass_flow.value() * oil.composition.fractions()[c]
            + hydrogen.mass_flow.value() * hydrogen.composition.fractions()[c];
        let outflow = out.mass_flow.value() * out.composition.fractions()[c];
        assert!(
            (inflow - outflow).abs() <= 1e-12 * out.mass_flow.value(),
            "component {c}: {inflow} in, {outflow} out"
        );
    }
    let h = |stream: &refinery_core::stream::Stream, kelvin: f64| {
        refinery_solvers::ConstantEnthalpy
            .specific_enthalpy(
                &slate,
                &stream.composition,
                refinery_core::units::Kelvin(kelvin),
            )
            .unwrap()
            .value()
            + stream.latent.map_or(0.0, |l| l.value())
    };
    let inflow = oil.mass_flow.value() * h(oil, oil.temperature.value())
        + hydrogen.mass_flow.value() * h(hydrogen, hydrogen.temperature.value());
    let outflow = out.mass_flow.value() * h(out, node(&s, "mix").temperature_k);
    assert!(
        (inflow - outflow).abs() <= 1e-9 * inflow.abs(),
        "{inflow} W in, {outflow} W out"
    );
}

/// A small boiling naphtha line, on `line_flash`.
fn naphtha_line(line_flash: &str) -> String {
    format!(
        r#"
[meta]
name = "naphtha_line"
description = "Hot naphtha boiling across a valve."
[simulation]
dt = 0.5
[fidelity]
flow = "newton"
thermo = "trouton"
line_flash = "{line_flash}"
[[components]]
name = "light_naphtha"
tb_c = 80.0
molar_mass_kg_per_mol = 0.100
density_kg_per_m3 = 680.0
cp_j_per_kg_k = 2200.0
[[components]]
name = "heavy_naphtha"
tb_c = 150.0
molar_mass_kg_per_mol = 0.130
density_kg_per_m3 = 750.0
cp_j_per_kg_k = 2100.0
[nodes.supply]
type = "source"
pressure_bar = 2.4
temperature_c = 122.0
composition = {{ light_naphtha = 0.7, heavy_naphtha = 0.3 }}
[nodes.letdown]
type = "valve"
kv = 40.0
opening = 0.5
[nodes.outlet]
type = "junction"
[nodes.product]
type = "sink"
pressure_bar = 1.2
temperature_c = 40.0
composition = {{ light_naphtha = 0.5, heavy_naphtha = 0.5 }}
[[pipes]]
name = "upstream"
from = "supply"
to = "letdown"
length_m = 30.0
diameter_m = 0.08
[[pipes]]
name = "spool"
from = "letdown"
to = "outlet"
length_m = 2.0
diameter_m = 0.08
[[pipes]]
name = "downstream"
from = "outlet"
to = "product"
length_m = 20.0
diameter_m = 0.10
"#
    )
}

/// A small hydrogen line through a gas valve, on `line_flash`.
fn hydrogen_line(line_flash: &str) -> String {
    format!(
        r#"
[meta]
name = "hydrogen_line"
description = "Hydrogen let down through a gas valve."
[simulation]
dt = 0.5
[fidelity]
flow = "newton"
thermo = "trouton"
line_flash = "{line_flash}"
[[components]]
name = "gas_oil"
tb_c = 380.0
molar_mass_kg_per_mol = 0.30
density_kg_per_m3 = 900.0
cp_j_per_kg_k = 2400.0
[[components]]
name = "hydrogen"
phase = "gas"
tb_c = -252.87
molar_mass_kg_per_mol = 0.002016
cp_j_per_kg_k = 14300.0
[nodes.supply]
type = "source"
pressure_bar = 150.0
temperature_c = 66.0
composition = {{ hydrogen = 1.0 }}
[nodes.letdown]
type = "valve"
kv = 5.0
opening = 0.5
x_t = 0.7
[nodes.product]
type = "sink"
pressure_bar = 140.0
temperature_c = 40.0
composition = {{ hydrogen = 1.0 }}
[[pipes]]
name = "upstream"
from = "supply"
to = "letdown"
length_m = 30.0
diameter_m = 0.05
[[pipes]]
name = "downstream"
from = "letdown"
to = "product"
length_m = 20.0
diameter_m = 0.05
"#
    )
}

/// Every node and edge of `ticks` snapshots, as JSON.
fn wire(src: &str, ticks: u64) -> Vec<String> {
    let mut engine = build(src).unwrap();
    (0..ticks)
        .map(|_| {
            engine.tick().unwrap();
            let s = engine.snapshot();
            format!(
                "{}{}",
                serde_json::to_string(&s.nodes).unwrap(),
                serde_json::to_string(&s.edges).unwrap()
            )
        })
        .collect()
}

/// **A plant naming the new model and carrying no gas in its liquid is the
/// older model's, bit for bit**: a boiling naphtha line is `"equilibrium"`'s,
/// a hydrogen line `"none"`'s (the gas it was declared).
#[test]
fn a_one_phase_plant_is_the_older_models_bit_for_bit() {
    assert_eq!(
        wire(&naphtha_line("equilibrium_with_gases"), 30),
        wire(&naphtha_line("equilibrium"), 30)
    );
    assert_eq!(
        wire(&hydrogen_line("equilibrium_with_gases"), 30),
        wire(&hydrogen_line("none"), 30)
    );
}

/// **What M92.1 does not carry is refused at load, by name**: a supply of
/// gas and liquid, any unit but a supply, a destination, a junction, a
/// control valve, (since M92.2) a furnace, (since M92.2b, a hole now
/// leaking) the atmosphere, (since M92.2c) a catalyst bed, (since M92.3a) a
/// separator and (since M93) a relief valve; free water,
/// another thermo model; and a law
/// on a plant that would not read it, or naming no gas.
#[test]
fn what_the_mixed_line_does_not_carry_is_refused() {
    let base = plant("newton", 0.5);
    let refused = |src: String, needle: &str| {
        let e = build(&src)
            .err()
            .unwrap_or_else(|| panic!("must refuse: {needle}"));
        assert!(e.contains(needle), "{e}");
    };
    refused(
        base.replace(
            "composition = { hydrogen = 1.0 }",
            "composition = { hydrogen = 0.5, gas_oil = 0.5 }",
        ),
        "mixes phases",
    );
    refused(
        base.replace(
            "[nodes.mix]\ntype = \"junction\"",
            "[nodes.mix]\ntype = \"tank\"\narea_m2 = 1.0\nheight_m = 5.0\ninitial_level_m = 2.0\ntemperature_c = 375.0\ncomposition = { gas_oil = 1.0 }",
        ),
        "supplies, destinations, the atmosphere, junctions, control valves, check valves, relief valves, compressors, furnaces, coolers, catalyst beds and separators so far",
    );
    refused(
        base.replace("thermo = \"trouton\"", "thermo = \"constant\""),
        "thermo = \"constant\"",
    );
    refused(
        base.replace(
            "line_flash = \"equilibrium_with_gases\"",
            "line_flash = \"equilibrium\"",
        ),
        "gas_solubility",
    );
    refused(
        base.replacen("gas = \"hydrogen\"", "gas = \"gas_oil\"", 1),
        "is not a gas component",
    );
}
