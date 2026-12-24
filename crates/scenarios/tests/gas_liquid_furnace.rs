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
pub(crate) const SLATE: &str = r#"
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

/// **A lumped coil where liquid reaches it is refused at load, by name.**
#[test]
fn a_lumped_coil_liquid_reaches_is_refused() {
    let e = build(&mix_then_heat("newton", "", 650.0)).err().unwrap();
    assert!(
        e.contains("furnace 'furnace' declaring no coil_cells"),
        "{e}"
    );
}

/// The hole on the coil's outlet: (the snapshot, its leak [kg/s]).
fn hole(s: &Snapshot) -> f64 {
    edge(s, "furnace_out__leak").stream.mass_flow.value()
}

/// **The tubes burst on the mixed line and it leaks** (M92.2b, docs/DESIGN.md
/// §89.3), on `solver`: fired at 15 MW the coil passes 402 °C, where its
/// tubes fail, and its hole opens on hydrogen and oil. Every tick converges;
/// once open, the hole leaks, the line after it carries the rest, each
/// member's mass closing at the hole's junction, and the leak burns in the
/// firebox at the furnace's declared heating value.
fn burst_leaks(solver: &str) -> Snapshot {
    let hot = mix_then_heat(solver, CELLS, 402.0).replace("duty_mw = 6.0", "duty_mw = 15.0");
    let mut engine = build(&hot).unwrap();
    let mut burst = None;
    for t in 1..=20 {
        engine
            .tick()
            .unwrap_or_else(|e| panic!("{solver}: tick {t}: {e}"));
        let s = engine.snapshot();
        assert!(s.solver.converged, "{solver}: tick {t} did not converge");
        let failed = match &node(&s, "furnace").kind {
            refinery_core::graph::NodeKind::Furnace { tubes, .. } => tubes.state.is_failed(),
            _ => unreachable!(),
        };
        if !failed {
            assert_eq!(
                hole(&s),
                0.0,
                "{solver}: tick {t}: a shut hole leaks nothing"
            );
            continue;
        }
        burst.get_or_insert(t);
        let leak = hole(&s);
        let into = edge(&s, "furnace_out").stream.mass_flow.value();
        assert!(
            leak > 0.5 && leak < into,
            "{solver}: tick {t}: {leak} of {into} kg/s"
        );
        let (up, down, out) = (
            edge(&s, "furnace_out"),
            edge(&s, "furnace_out__downstream"),
            edge(&s, "furnace_out__leak"),
        );
        for c in 0..3 {
            let arrive = up.stream.mass_flow.value() * up.stream.composition.fractions()[c];
            let leave = down.stream.mass_flow.value() * down.stream.composition.fractions()[c]
                + out.stream.mass_flow.value() * out.stream.composition.fractions()[c];
            // To the flow solve's own residual at a node with no volume
            // (found: 1e-14 on Newton, 1e-12 on the game solver).
            assert!(
                (arrive - leave).abs() <= 1e-9 * into,
                "{solver}: member {c}"
            );
        }
        let fire = node(&s, "furnace").tube_fire_w.unwrap();
        assert!(
            (fire - leak * 42.8e6).abs() <= 1e-9 * fire,
            "{fire} W from {leak} kg/s"
        );
    }
    assert!(
        burst.is_some_and(|t| t < 15),
        "{solver}: the tubes burst: {burst:?}"
    );
    engine.snapshot()
}

#[test]
fn the_tubes_burst_on_the_mixed_line_and_leak_newton() {
    burst_leaks("newton");
}

#[test]
fn the_tubes_burst_on_the_mixed_line_and_leak_simple() {
    burst_leaks("simple");
}

/// **The leak is the hand calculation's**, `tools/steptime/prototypes/m92_2/
/// hand_leak.py`: from the hole's junction as the snapshot leaves it (its
/// temperature, vapour share, latent heat, composition and pressure, pinned
/// below), an isenthalpic flash of the mixture at its pressure and at nine
/// tenths of it gives Leung's ω, and the choked jet through 1 cm² at
/// `C_d = 0.61` the leak. The snapshot pairs the junction's state with the
/// flow the NEXT solve gives it, which is what the hand calculation takes.
#[test]
fn the_mixed_leak_is_the_hand_calculations() {
    let s = burst_leaks("newton");
    let point = node(&s, "furnace_out__leak_point");
    let out = &edge(&s, "furnace_out__leak").stream;
    // The state the hand calculation starts from, as the engine leaves it
    // (to well inside its solve's tolerance).
    assert!((point.temperature_k - 699.010_050_572_649_7).abs() < 1e-6);
    assert!((point.pressure_pa - 14_848_186.933_301_445).abs() < 1e-2);
    assert!((out.latent.unwrap().value() - 20_599.877_313_464_88).abs() < 1e-4);
    for (found, pinned) in out.composition.fractions().iter().zip([
        0.190_789_104_776_395_24,
        0.763_156_419_105_581,
        0.046_054_476_118_023_82,
    ]) {
        assert!((found - pinned).abs() < 1e-12);
    }
    assert_eq!(node(&s, "burnout_atmosphere").pressure_pa, 101_325.0);
    // hand_leak.py on those: ω = 0.929 421, choked at 0.597 043 of the
    // upwind pressure, v₀ = 0.009 773 6 m³/kg; the leak 1.472 440 981 8 kg/s.
    let leak = hole(&s);
    assert!(
        (leak / 1.472_440_981_800_949_2 - 1.0).abs() < 1e-6,
        "the engine leaks {leak} kg/s"
    );
}

/// **A declared leak path on the mixed line** loads (refused until M92.2b)
/// and, punctured by the frontend's command, leaks the same jet: the
/// destination takes the rest, each member closing at the hole.
#[test]
fn a_punctured_mixed_line_leaks() {
    let src = mix_then_heat("newton", CELLS, 650.0).replace(
        "name = \"product_line\"",
        "name = \"product_line\"\nleak_to = \"outside\"",
    ) + "\n[nodes.outside]\ntype = \"atmosphere\"\n";
    let mut engine = build(&src).unwrap();
    for _ in 0..10 {
        engine.tick().unwrap();
    }
    assert_eq!(hole_of(&engine.snapshot()), 0.0);
    let id = edge(&engine.snapshot(), "product_line").id;
    engine
        .apply(refinery_core::snapshot::Command::PuncturePipe {
            edge: id,
            area: refinery_core::units::SquareMeter(1.0e-4),
        })
        .unwrap();
    for t in 1..=10 {
        engine.tick().unwrap_or_else(|e| panic!("tick {t}: {e}"));
        let s = engine.snapshot();
        assert!(s.solver.converged);
        let leak = hole_of(&s);
        assert!(leak > 0.1, "tick {t}: {leak} kg/s");
        let (up, down, out) = (
            edge(&s, "product_line"),
            edge(&s, "product_line__downstream"),
            edge(&s, "product_line__leak"),
        );
        for c in 0..3 {
            let arrive = up.stream.mass_flow.value() * up.stream.composition.fractions()[c];
            let leave = down.stream.mass_flow.value() * down.stream.composition.fractions()[c]
                + out.stream.mass_flow.value() * out.stream.composition.fractions()[c];
            assert!(
                // The solve's residual: 6e-11 the tick the hole opens.
                (arrive - leave).abs() <= 1e-9 * up.stream.mass_flow.value(),
                "member {c}"
            );
        }
    }
}

fn hole_of(s: &Snapshot) -> f64 {
    edge(s, "product_line__leak").stream.mass_flow.value()
}
