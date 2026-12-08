//! M92.2a — a furnace on a line of gas and liquid (docs/DESIGN.md §89.2).
//!
//! Two inline plants on `line_flash = "equilibrium_with_gases"`:
//!
//! - **mix, then heat**: hydrogen and gas oil meet at a junction and a coil
//!   in six cells heats both, the oil evaporating into the hydrogen as it
//!   warms, through a valve to a destination;
//! - **heat, then mix**: the hydrogen heated alone in a lumped coil, meeting
//!   the oil after it.

use refinery_core::snapshot::{NodeSnapshot, Snapshot};
use refinery_core::Engine;

/// The slate both plants share: two cuts with Guo 2022's law, and hydrogen.
const SLATE: &str = r#"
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
"#;

/// Each member's heat capacity [J/(kg·K)], in the slate's order.
const CP: [f64; 3] = [2500.0, 2400.0, 14300.0];

/// The furnace both plants fire, `cells` its coil's cell keys ("" lumped).
fn furnace(name: &str, cells: &str, tube_failure_c: f64) -> String {
    format!(
        r#"
[nodes.{name}]
type = "furnace"
duty_mw = 6.0
coil_heat_capacity_mj_per_k = 10.0
coil_ua_kw_per_k = 300.0
coil_temperature_c = 400.0
flame_temperature_c = 1951.1
tube_failure_c = {tube_failure_c}
tube_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 42.8
{cells}
"#
    )
}

const CELLS: &str = "coil_cells = 6\ncoil_length_m = 400.0\ncoil_diameter_m = 0.15";

/// The supplies, the valve and the destination both plants share.
const ENDS: &str = r#"
[nodes.oil]
type = "source"
pressure_bar = 160.0
temperature_c = 340.0
composition = { diesel = 0.2, gas_oil = 0.8 }

[nodes.hydrogen]
type = "source"
pressure_bar = 160.0
temperature_c = 340.0
composition = { hydrogen = 1.0 }

[nodes.mix]
type = "junction"

[nodes.letdown]
type = "valve"
kv = 150.0
opening = 0.5

[nodes.product]
type = "sink"
pressure_bar = 120.0
temperature_c = 300.0
composition = { gas_oil = 1.0 }

[[pipes]]
name = "product_line"
from = "letdown"
to = "product"
length_m = 20.0
diameter_m = 0.15
"#;

fn header(name: &str, solver: &str) -> String {
    format!(
        r#"
[meta]
name = "{name}"
description = "Hydrogen and gas oil heated together in one furnace (M92.2a)."

[simulation]
dt = 0.5

[fidelity]
flow = "{solver}"
thermo = "trouton"
line_flash = "equilibrium_with_gases"
"#
    )
}

fn pipe(name: &str, from: &str, to: &str, diameter_m: f64) -> String {
    format!(
        "\n[[pipes]]\nname = \"{name}\"\nfrom = \"{from}\"\nto = \"{to}\"\nlength_m = 20.0\n\
         diameter_m = {diameter_m}\n"
    )
}

/// Mix, then heat: the junction, then the furnace (`cells` its coil).
fn mix_then_heat(solver: &str, cells: &str, tube_failure_c: f64) -> String {
    [
        header("mix_then_heat", solver),
        SLATE.into(),
        ENDS.into(),
        furnace("furnace", cells, tube_failure_c),
        pipe("oil_line", "oil", "mix", 0.10),
        pipe("hydrogen_line", "hydrogen", "mix", 0.08),
        pipe("to_furnace", "mix", "furnace", 0.15),
        pipe("furnace_out", "furnace", "letdown", 0.15),
    ]
    .concat()
}

/// Heat, then mix: the hydrogen through a lumped heater, then the junction.
fn heat_then_mix(solver: &str) -> String {
    [
        header("heat_then_mix", solver),
        SLATE.into(),
        ENDS.into(),
        furnace("gas_heater", "", 650.0).replace("duty_mw = 6.0", "duty_mw = 3.0"),
        pipe("oil_line", "oil", "mix", 0.10),
        pipe("hydrogen_line", "hydrogen", "gas_heater", 0.08),
        pipe("heated_hydrogen", "gas_heater", "mix", 0.08),
        pipe("mixed_line", "mix", "letdown", 0.15),
    ]
    .concat()
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

/// `ticks` ticks, every one converged; the snapshots of the last two.
fn run(src: &str, ticks: u64) -> (Snapshot, Snapshot) {
    let mut engine = build(src).unwrap();
    let mut before = None;
    for t in 1..=ticks {
        engine
            .tick()
            .unwrap_or_else(|e| panic!("the plant must run: tick {t}: {e}"));
        let s = engine.snapshot();
        assert!(s.solver.converged, "tick {t} did not converge");
        if t + 1 == ticks {
            before = Some(s);
        }
    }
    (before.unwrap(), engine.snapshot())
}

fn node<'a>(snapshot: &'a Snapshot, name: &str) -> &'a NodeSnapshot {
    snapshot.nodes.iter().find(|n| n.name == name).unwrap()
}

fn edge<'a>(snapshot: &'a Snapshot, name: &str) -> &'a refinery_core::snapshot::EdgeSnapshot {
    snapshot.edges.iter().find(|e| e.name == name).unwrap()
}

/// A furnace snapshot's coil temperature [K].
fn coil(snapshot: &Snapshot, name: &str) -> f64 {
    match &node(snapshot, name).kind {
        refinery_core::graph::NodeKind::Furnace { coil, .. } => coil.temperature.value(),
        other => panic!("{name} is not a furnace: {other:?}"),
    }
}

/// The mixed stream's specific heat [J/(kg·K)] on a pipe.
fn cp(snapshot: &Snapshot, pipe: &str) -> f64 {
    edge(snapshot, pipe)
        .stream
        .composition
        .fractions()
        .iter()
        .zip(CP)
        .map(|(x, c)| x * c)
        .sum()
}

fn latent(snapshot: &Snapshot, pipe: &str) -> f64 {
    edge(snapshot, pipe)
        .stream
        .latent
        .map_or(0.0, |l| l.value())
}

/// **The coil closes its books, every tick**: what the fluid gained across
/// the coil, its sensible heat and the latent heat of the oil it evaporated,
/// is what the flame gave less the stack's loss and what the metal stored,
/// plus the friction heat of the pipes through it. And the oil evaporates
/// into the hydrogen as it warms, cell by cell, the metal above the fluid.
#[test]
fn the_mixed_coil_closes_its_books() {
    let (a, b) = run(&mix_then_heat("newton", CELLS, 650.0), 120);
    let dt = 0.5;
    let mass = edge(&b, "to_furnace").stream.mass_flow.value();
    assert!(mass > 30.0, "{mass} kg/s");
    for c in 0..3 {
        let into = edge(&b, "oil_line").stream.mass_flow.value()
            * edge(&b, "oil_line").stream.composition.fractions()[c]
            + edge(&b, "hydrogen_line").stream.mass_flow.value()
                * edge(&b, "hydrogen_line").stream.composition.fractions()[c];
        let out = edge(&b, "furnace_out").stream.mass_flow.value()
            * edge(&b, "furnace_out").stream.composition.fractions()[c];
        assert!(
            (into - out).abs() <= 1e-12 * mass,
            "member {c}: {into} in, {out} out"
        );
    }
    let cells: Vec<String> = (1..=5).map(|i| format!("furnace__coil_{i}")).collect();
    let friction: f64 = std::iter::once("to_furnace")
        .chain(cells.iter().map(String::as_str))
        .map(|p| edge(&b, p).dissipation_w)
        .sum();
    let stored = 10.0e6 * (coil(&b, "furnace") - coil(&a, "furnace")) / dt;
    let flue = node(&b, "furnace").flue_loss_w.unwrap();
    let given = 6.0e6 - flue - stored + friction;
    let rise = node(&b, "furnace").temperature_k - node(&b, "mix").temperature_k;
    let gained =
        mass * (cp(&b, "to_furnace") * rise + latent(&b, "furnace_out") - latent(&b, "to_furnace"));
    assert!(
        (gained - given).abs() <= 1e-11 * given,
        "the fluid gained {gained} W, the coil gave {given} W"
    );
    // The oil evaporates into the hydrogen as it warms, cell by cell.
    let mut shares = vec![node(&b, "mix").vapour_fraction.unwrap()];
    for i in 1..=5 {
        shares.push(
            node(&b, &format!("furnace__cell_{i}"))
                .vapour_fraction
                .unwrap(),
        );
    }
    shares.push(node(&b, "furnace").vapour_fraction.unwrap());
    assert!(shares.windows(2).all(|w| w[1] > w[0]), "{shares:?}");
    assert!(
        shares[0] > 0.05 && shares[6] > shares[0] + 0.02,
        "{shares:?}"
    );
    assert!(latent(&b, "furnace_out") > latent(&b, "to_furnace"));
    assert!(coil(&b, "furnace") > node(&b, "furnace").temperature_k);
}

/// **Both solvers heat the mixed stream alike**, to the game solver's
/// tolerance (its stop bar is looser than Newton's: §88.1's twin bounds).
#[test]
fn both_solvers_heat_the_mixed_stream_alike() {
    let (_, newton) = run(&mix_then_heat("newton", CELLS, 650.0), 60);
    let (_, simple) = run(&mix_then_heat("simple", CELLS, 650.0), 60);
    for e in ["oil_line", "hydrogen_line", "furnace_out"] {
        let (x, y) = (
            edge(&newton, e).stream.mass_flow.value(),
            edge(&simple, e).stream.mass_flow.value(),
        );
        assert!((x - y).abs() <= 1e-5 * x, "{e}: {x} against {y} kg/s");
    }
    for n in ["mix", "furnace__cell_3", "furnace"] {
        let (x, y) = (node(&newton, n), node(&simple, n));
        assert!(
            (x.temperature_k - y.temperature_k).abs() <= 1e-6 * x.temperature_k,
            "{n}: {} against {} K",
            x.temperature_k,
            y.temperature_k
        );
        let (qx, qy) = (x.vapour_fraction.unwrap(), y.vapour_fraction.unwrap());
        assert!((qx - qy).abs() <= 1e-5 * qx, "{n}: {qx} against {qy}");
    }
}

/// **Heat, then mix**: a lumped coil heats the hydrogen alone (nothing in it
/// changes phase), and the hot gas meets the oil after it. The heater's
/// outlet carries no vapour share (a gas is not a boiling liquid), the
/// junction does, and the junction's books close.
#[test]
fn a_lumped_gas_heater_heats_the_hydrogen_before_it_meets_the_oil() {
    let (_, s) = run(&heat_then_mix("newton"), 60);
    let heated = node(&s, "gas_heater");
    assert!(heated.temperature_k > node(&s, "hydrogen").temperature_k + 20.0);
    assert_eq!(edge(&s, "heated_hydrogen").stream.vapour_fraction, None);
    assert_eq!(edge(&s, "heated_hydrogen").stream.latent, None);
    assert!(node(&s, "mix").vapour_fraction.unwrap() > 0.05);
    // The junction: sensible heat in on both lines, out with the latent heat.
    // The heater's outlet pipe is split at its dormant hole (§42): the
    // hydrogen arrives on its downstream half, at that half's outlet.
    let (oil, gas) = (
        edge(&s, "oil_line"),
        edge(&s, "heated_hydrogen__downstream"),
    );
    let into = oil.stream.mass_flow.value() * cp(&s, "oil_line") * oil.stream.temperature.value()
        + gas.stream.mass_flow.value() * CP[2] * gas.stream.temperature.value();
    let mass = edge(&s, "mixed_line").stream.mass_flow.value();
    let t_mix = node(&s, "mix").temperature_k;
    let out = mass * (cp(&s, "mixed_line") * t_mix + latent(&s, "mixed_line"));
    assert!(
        (into - out).abs() <= 1e-11 * out,
        "{into} W in, {out} W out"
    );
}

/// **What M92.2a does not carry is refused by name**: a lumped coil where
/// liquid reaches it, at load; a hole opening on the mixed line (the tubes
/// bursting), when it opens.
#[test]
fn a_lumped_mixed_coil_and_an_open_mixed_hole_are_refused() {
    let e = build(&mix_then_heat("newton", "", 650.0)).err().unwrap();
    assert!(
        e.contains("furnace 'furnace' declaring no coil_cells"),
        "{e}"
    );
    // Fired at 15 MW the coil passes 402 °C, where the tubes fail: the hole
    // opens.
    let hot = mix_then_heat("newton", CELLS, 402.0).replace("duty_mw = 6.0", "duty_mw = 15.0");
    let mut engine = build(&hot).unwrap();
    let mut halted = None;
    for _ in 0..400 {
        if let Err(e) = engine.tick() {
            halted = Some(e.to_string());
            break;
        }
    }
    let e = halted.expect("the burst must halt the plant");
    assert!(e.contains("open on a stream of gas and liquid"), "{e}");
}
