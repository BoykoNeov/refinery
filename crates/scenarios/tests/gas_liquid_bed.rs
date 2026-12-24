//! M92.2c — a catalyst bed on a line of gas and liquid (docs/DESIGN.md §89.4).
//!
//! Two inline plants on `line_flash = "equilibrium_with_gases"`, both with a
//! hydrocracker bed that reads the hydrogen in its own stream:
//!
//! - **mix, then heat**: hydrogen and vacuum gas oil meet at a junction, a
//!   coil in six cells heats both, and the bed cracks the oil;
//! - **heat, then mix**: the hydrogen heated alone in a lumped coil, meeting
//!   the oil after it, the mixed stream straight into the bed.

use refinery_core::snapshot::{EdgeSnapshot, NodeSnapshot, Snapshot};
use refinery_core::Engine;

/// The slate: the hydrocracker's four lumps, Guo 2022's law on the two
/// heavy ones (the M92.1 stand-ins), and hydrogen.
const SLATE: &str = r#"
[[components]]
name = "vgo"
tb_c = 450.0
molar_mass_kg_per_mol = 0.40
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
name = "distillate"
tb_c = 260.0
molar_mass_kg_per_mol = 0.20
density_kg_per_m3 = 830.0
cp_j_per_kg_k = 2500.0
[[components.gas_solubility]]
gas = "hydrogen"
stand_in = "n-octadecane"
a_mpa = 97.851554892479598
b_mpa = 85.4328148338669
c_mpa_per_k = -0.31686060714807701
held_above_c = 150.05

[[components]]
name = "naphtha"
tb_c = 120.0
molar_mass_kg_per_mol = 0.11
density_kg_per_m3 = 740.0
cp_j_per_kg_k = 2600.0

[[components]]
name = "gas"
tb_c = -10.0
molar_mass_kg_per_mol = 0.05
density_kg_per_m3 = 550.0
cp_j_per_kg_k = 2800.0

[[components]]
name = "hydrogen"
phase = "gas"
tb_c = -252.87
molar_mass_kg_per_mol = 0.002016
cp_j_per_kg_k = 14300.0
"#;

/// Each member's heat capacity [J/(kg·K)], in the slate's order.
const CP: [f64; 5] = [2400.0, 2500.0, 2600.0, 2800.0, 14300.0];
/// The hydrogen's slate index.
const H2: usize = 4;

/// The bed both plants run. Its hydrogen order and uptake figures are GAME
/// VALUES, a hydrogen pass's (§64.1, §64.11).
fn bed(uptake: &str) -> String {
    format!(
        r#"
[nodes.bed]
type = "bed_reactor"
bed_heat_capacity_mj_per_k = 30.0
catalyst_volume_m3 = 20.0
bed_temperature_c = 400.0
wall_failure_c = 550.0
wall_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 42.8
wall_fire_share = 0.1
hydrogen_order = 0.5
hydrogen_reference_bar = 100.0
{uptake}
"#
    )
}

const UPTAKE: &str =
    "hydrogen_uptake_kg_per_kg = { distillate = 0.020, naphtha = 0.035, gas = 0.070 }";

/// The supplies, the valve and the destination both plants share.
const ENDS: &str = r#"
[nodes.oil]
type = "source"
pressure_bar = 160.0
temperature_c = 380.0
composition = { vgo = 1.0 }

[nodes.hydrogen]
type = "source"
pressure_bar = 160.0
temperature_c = 380.0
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
composition = { vgo = 1.0 }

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
description = "Hydrogen and gas oil through one catalyst bed (M92.2c)."

[simulation]
dt = 0.5

[fidelity]
flow = "{solver}"
thermo = "trouton"
reactions = "hydrocracking"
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

const FURNACE: &str = r#"
[nodes.furnace]
type = "furnace"
duty_mw = 6.0
coil_heat_capacity_mj_per_k = 10.0
coil_ua_kw_per_k = 300.0
coil_temperature_c = 420.0
flame_temperature_c = 1951.1
tube_failure_c = 650.0
tube_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 42.8
coil_cells = 6
coil_length_m = 400.0
coil_diameter_m = 0.15
"#;

const GAS_HEATER: &str = r#"
[nodes.gas_heater]
type = "furnace"
duty_mw = 3.0
coil_heat_capacity_mj_per_k = 10.0
coil_ua_kw_per_k = 300.0
coil_temperature_c = 420.0
flame_temperature_c = 1951.1
tube_failure_c = 650.0
tube_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 119.96
"#;

/// Mix, then heat: the junction, the furnace, the bed.
fn mix_then_heat(solver: &str, uptake: &str) -> String {
    [
        header("mix_then_heat_bed", solver),
        SLATE.into(),
        ENDS.into(),
        FURNACE.into(),
        bed(uptake),
        pipe("oil_line", "oil", "mix", 0.10),
        pipe("hydrogen_line", "hydrogen", "mix", 0.08),
        pipe("to_furnace", "mix", "furnace", 0.15),
        pipe("to_bed", "furnace", "bed", 0.15),
        pipe("bed_out", "bed", "letdown", 0.15),
    ]
    .concat()
}

/// Heat, then mix: the hydrogen through a lumped heater, the junction, the
/// bed.
fn heat_then_mix(solver: &str, uptake: &str) -> String {
    [
        header("heat_then_mix_bed", solver),
        SLATE.into(),
        ENDS.into(),
        GAS_HEATER.into(),
        bed(uptake),
        pipe("oil_line", "oil", "mix", 0.10),
        pipe("hydrogen_line", "hydrogen", "gas_heater", 0.08),
        pipe("heated_hydrogen", "gas_heater", "mix", 0.08),
        pipe("to_bed", "mix", "bed", 0.15),
        pipe("bed_out", "bed", "letdown", 0.15),
    ]
    .concat()
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

fn node<'a>(snapshot: &'a Snapshot, name: &str) -> &'a NodeSnapshot {
    snapshot.nodes.iter().find(|n| n.name == name).unwrap()
}

fn edge<'a>(snapshot: &'a Snapshot, name: &str) -> &'a EdgeSnapshot {
    snapshot.edges.iter().find(|e| e.name == name).unwrap()
}

/// A bed snapshot's bed temperature [K].
fn bed_temperature(snapshot: &Snapshot) -> f64 {
    match &node(snapshot, "bed").kind {
        refinery_core::graph::NodeKind::BedReactor { bed, .. } => bed.temperature.value(),
        other => panic!("bed is not a bed: {other:?}"),
    }
}

/// Straight in: the two supplies meet at 340 °C and go straight into a bed
/// of 5 m³ at 340 °C, which holds `capacity_mj_per_k` — small enough to
/// settle in a few hundred ticks, and cool enough not to run away.
fn straight(capacity_mj_per_k: f64) -> String {
    [
        header("straight_bed", "newton"),
        SLATE.into(),
        ENDS.replace("temperature_c = 380.0", "temperature_c = 340.0"),
        bed(UPTAKE)
            .replace(
                "bed_heat_capacity_mj_per_k = 30.0",
                &format!("bed_heat_capacity_mj_per_k = {capacity_mj_per_k}"),
            )
            .replace("catalyst_volume_m3 = 20.0", "catalyst_volume_m3 = 5.0")
            .replace("bed_temperature_c = 400.0", "bed_temperature_c = 340.0"),
        pipe("oil_line", "oil", "mix", 0.10),
        pipe("hydrogen_line", "hydrogen", "mix", 0.08),
        pipe("to_bed", "mix", "bed", 0.15),
        pipe("bed_out", "bed", "letdown", 0.15),
    ]
    .concat()
}

/// The stream's sensible enthalpy per kilogram on the engine's datum
/// [J/kg], `Σ w·cp·(T − 273.15)`.
fn sensible(fractions: &[f64], temperature: f64) -> f64 {
    fractions.iter().zip(CP).map(|(w, c)| w * c).sum::<f64>() * (temperature - 273.15)
}

/// The pipe the bed is fed by: after a furnace, the downstream half of the
/// furnace's outlet pipe, split at its dormant hole (§42).
fn inflow(s: &Snapshot) -> &EdgeSnapshot {
    s.edges
        .iter()
        .find(|e| e.name == "to_bed__downstream")
        .unwrap_or_else(|| edge(s, "to_bed"))
}

fn latent(e: &EdgeSnapshot) -> f64 {
    e.stream.latent.map_or(0.0, |l| l.value())
}

/// **The bed closes its books, every tick**, on `src`: the stream keeps its
/// mass, the hydrogen loses what the reaction consumed and the lumps gain
/// it; and what leaves — its sensible heat at the bed's settled outlet and
/// the latent heat of the oil its vapour holds — is what arrived, the
/// pipe's friction heat, the reaction's heat, less what the bed stored.
fn closes_its_books(src: &str) {
    let mut engine = build(src).unwrap();
    let mut before = None;
    for t in 1..=30 {
        engine.tick().unwrap_or_else(|e| panic!("tick {t}: {e}"));
        let s = engine.snapshot();
        assert!(s.solver.converged, "tick {t} did not converge");
        let (into, out, bed) = (inflow(&s), edge(&s, "bed_out"), node(&s, "bed"));
        let mass = into.stream.mass_flow.value();
        let consumed = bed.hydrogen_into_products_kg_s.unwrap();
        assert!(consumed > 0.1, "tick {t}: {consumed} kg/s");
        // To the flow solve's stop bar, 1e-8 of a node's own flow (Newton's
        // `tol_rel`): a solve that stops after one step from a warm start
        // leaves that much.
        assert!(
            (out.stream.mass_flow.value() - mass).abs() <= 1e-8 * mass,
            "tick {t}: {mass} in, {} out",
            out.stream.mass_flow.value()
        );
        let member = |e: &EdgeSnapshot, c: usize| {
            e.stream.mass_flow.value() * e.stream.composition.fractions()[c]
        };
        let hydrogen_lost = member(into, H2) - member(out, H2);
        assert!(
            (hydrogen_lost - consumed).abs() <= 2e-8 * mass,
            "tick {t}: the hydrogen lost {hydrogen_lost}, the reaction consumed {consumed}"
        );
        let lumps = |e: &EdgeSnapshot| (0..H2).map(|c| member(e, c)).sum::<f64>();
        assert!(
            (lumps(out) - lumps(into) - consumed).abs() <= 2e-8 * mass,
            "tick {t}: the lumps gained {}",
            lumps(out) - lumps(into)
        );
        if let Some(a) = before.replace(bed_temperature(&s)) {
            let stored = 30.0e6 * (bed_temperature(&s) - a) / 0.5;
            // The pipe's temperature is its OUTLET's, its friction heat in it
            // (`energy::edge_temperature_at`).
            let arrived = mass
                * (sensible(
                    into.stream.composition.fractions(),
                    into.stream.temperature.value(),
                ) + latent(into));
            let left = mass
                * (sensible(out.stream.composition.fractions(), bed.temperature_k) + latent(out));
            let released = bed.reaction_heat_w.unwrap();
            assert!(
                (arrived + released - stored - left).abs() <= 1e-9 * arrived.abs(),
                "tick {t}: {arrived} W arrived, {released} released, {stored} stored, \
                 {left} left"
            );
        }
    }
}

#[test]
fn the_mixed_bed_closes_its_books_mix_then_heat() {
    closes_its_books(&mix_then_heat("newton", UPTAKE));
}

#[test]
fn the_mixed_bed_closes_its_books_heat_then_mix() {
    closes_its_books(&heat_then_mix("newton", UPTAKE));
}

/// **The bed's tick against an independent hand calculation**
/// (`tools/steptime/prototypes/m92_2/hand_bed.py`): the feed flashed at the
/// bed's temperature and pressure, the liquid's residence time, the factor at
/// the hydrogen's partial pressure, the network solved by Parlett's
/// recurrence, the hydrogen consumed into the products, the heat of reaction
/// anchored at the calibration's 390 °C (M92.2d), the exact step and
/// the isenthalpic settle — tick 11 of the mix-then-heat plant, the inputs
/// pinned so a change upstream of the bed shows here first (M92.4d's density
/// table moved the flow 3e-12 of itself; the script was run again on it).
#[test]
fn the_bed_tick_matches_the_hand_calculation() {
    let mut engine = build(&mix_then_heat("newton", UPTAKE)).unwrap();
    for _ in 0..10 {
        engine.tick().unwrap();
    }
    let a = engine.snapshot();
    engine.tick().unwrap();
    let b = engine.snapshot();
    let (into, out, bed) = (inflow(&b), edge(&b, "bed_out"), node(&b, "bed"));
    // The inputs the hand script was given.
    let close = |x: f64, y: f64, rel: f64, what: &str| {
        assert!((x - y).abs() <= rel * y.abs(), "{what}: {x} against {y}");
    };
    close(bed_temperature(&a), 673.9398723008118, 1e-13, "start");
    close(
        into.stream.mass_flow.value(),
        37.6624730217301,
        1e-12,
        "mass",
    );
    close(
        into.stream.composition.fractions()[H2],
        0.04443700035479815,
        1e-12,
        "hydrogen",
    );
    close(
        into.stream.temperature.value(),
        690.631972230399,
        1e-13,
        "inlet",
    );
    close(latent(into), 4659.955570658669, 1e-10, "inlet latent");
    close(bed.pressure_pa, 14765827.433863476, 1e-12, "pressure");
    // What the hand script gives.
    close(
        bed.hydrogen_partial_pressure_pa.unwrap(),
        14727681.016057495,
        1e-12,
        "partial pressure",
    );
    close(
        bed.hydrogen_factor.unwrap(),
        1.2135765742654023,
        1e-12,
        "factor",
    );
    close(bed.residence_time_s.unwrap(), 512.0999339304254, 1e-12, "τ");
    close(bed.reaction_heat_w.unwrap(), 3503226.51815704, 1e-10, "Q");
    close(
        bed.hydrogen_into_products_kg_s.unwrap(),
        0.2745953873169361,
        1e-10,
        "consumed",
    );
    assert!(
        (bed_temperature(&b) - 674.0189957904789).abs() <= 1e-9,
        "end"
    );
    assert!(
        (bed.temperature_k - 673.9765651903945).abs() <= 1e-8,
        "outlet"
    );
    assert!(
        (bed.vapour_fraction.unwrap() - 0.1749011372195485).abs() <= 1e-10,
        "vapour share"
    );
    close(latent(out), 39099.97646108642, 1e-9, "outlet latent");
    let hand = [
        0.6755849260147379,
        0.1978961052979454,
        0.07708446116705672,
        0.012288461935173916,
        0.03714604558508606,
    ];
    for (c, (x, y)) in out
        .stream
        .composition
        .fractions()
        .iter()
        .zip(hand)
        .enumerate()
    {
        assert!((x - y).abs() <= 1e-10, "member {c}: {x} against {y}");
    }
}

/// **At steady state the bed's settled outlet is the bed's temperature**:
/// the latent heat its outflow carries at the bed's temperature is the one
/// the settle finds, at one pressure. A bed of 0.3 MJ/K settles in a few
/// hundred ticks.
#[test]
fn slow_at_steady_state_the_outlet_is_the_bed_temperature() {
    let mut engine = build(&straight(0.3)).unwrap();
    let mut last = 0.0;
    for t in 1..=400 {
        engine.tick().unwrap_or_else(|e| panic!("tick {t}: {e}"));
        last = bed_temperature(&engine.snapshot());
    }
    engine.tick().unwrap();
    let s = engine.snapshot();
    let bed = bed_temperature(&s);
    assert!((bed - last).abs() <= 1e-9, "still moving: {last} → {bed}");
    let outlet = node(&s, "bed").temperature_k;
    assert!(
        (outlet - bed).abs() <= 1e-9,
        "outlet {outlet} K, bed {bed} K"
    );
    // Some of the oil is vapour, so the latent heat is in the balance.
    assert!(node(&s, "bed").vapour_fraction.unwrap() > 0.01);
    assert!(latent(edge(&s, "bed_out")) > 1000.0);
}

/// **Both solvers run the bed alike**, to the game solver's tolerance.
fn bed_on(solver: &str) -> Snapshot {
    let mut engine = build(&mix_then_heat(solver, UPTAKE)).unwrap();
    for t in 1..=30 {
        engine
            .tick()
            .unwrap_or_else(|e| panic!("{solver}: tick {t}: {e}"));
        assert!(engine.snapshot().solver.converged, "{solver}: tick {t}");
    }
    engine.snapshot()
}

#[test]
fn both_solvers_run_the_mixed_bed_alike() {
    let (newton, simple) = (bed_on("newton"), bed_on("simple"));
    for (x, y, what) in [
        (bed_temperature(&newton), bed_temperature(&simple), "bed"),
        (
            node(&newton, "bed").temperature_k,
            node(&simple, "bed").temperature_k,
            "outlet",
        ),
    ] {
        assert!((x - y).abs() <= 1e-6 * x, "{what}: {x} against {y} K");
    }
    let (x, y) = (
        node(&newton, "bed").hydrogen_into_products_kg_s.unwrap(),
        node(&simple, "bed").hydrogen_into_products_kg_s.unwrap(),
    );
    assert!((x - y).abs() <= 1e-5 * x, "consumed: {x} against {y}");
    let (x, y) = (
        edge(&newton, "bed_out").stream.mass_flow.value(),
        edge(&simple, "bed_out").stream.mass_flow.value(),
    );
    assert!((x - y).abs() <= 1e-5 * x, "flow: {x} against {y}");
}

/// **No uptake table: the bed cracks and consumes nothing**, the hydrogen
/// passing through it whole.
#[test]
fn a_bed_without_uptake_consumes_nothing() {
    let mut engine = build(&mix_then_heat("newton", "")).unwrap();
    for _ in 0..5 {
        engine.tick().unwrap();
    }
    let s = engine.snapshot();
    assert_eq!(node(&s, "bed").hydrogen_into_products_kg_s, Some(0.0));
    assert!(node(&s, "bed").reaction_heat_w.unwrap() > 1e6);
    let member =
        |e: &EdgeSnapshot| e.stream.mass_flow.value() * e.stream.composition.fractions()[H2];
    let (into, out) = (member(edge(&s, "to_bed")), member(edge(&s, "bed_out")));
    assert!((into - out).abs() <= 1e-12 * into, "{into} in, {out} out");
}

/// **A bed whose stream brings too little hydrogen cracks as far as it lasts**
/// (M92.4e, docs/DESIGN.md §89.12): the hydrogen's pipe narrowed, the books
/// still closing, and hardly a trace of hydrogen left.
#[test]
fn a_starved_bed_cracks_until_its_hydrogen_is_gone() {
    let src = mix_then_heat("newton", UPTAKE).replace(
        &pipe("hydrogen_line", "hydrogen", "mix", 0.08),
        &pipe("hydrogen_line", "hydrogen", "mix", 0.02),
    );
    closes_its_books(&src);
    let mut engine = build(&src).unwrap();
    for _ in 0..5 {
        engine.tick().unwrap();
    }
    let s = engine.snapshot();
    let arriving =
        inflow(&s).stream.mass_flow.value() * inflow(&s).stream.composition.fractions()[H2];
    let consumed = node(&s, "bed").hydrogen_into_products_kg_s.unwrap();
    let left = 1.0 - consumed / arriving;
    println!("{arriving} kg/s arriving, {left:e} of it left");
    assert!(
        (1e-10..=3e-9).contains(&left),
        "{left} of the hydrogen left"
    );
    assert!(node(&s, "bed").reaction_heat_w.unwrap() > 0.0);
}

/// **A bed fed gas alone heats or cools by it, and nothing reacts** (M92.4e,
/// docs/DESIGN.md §89.12): hydrogen at 300 °C with a trace of gas oil, all of it
/// vapour, through a bed at 340 °C, whose end is the exact step of `C·dT/dt = ṁ·cp·(T_in − T)`.
#[test]
fn a_bed_fed_gas_alone_only_exchanges_heat() {
    let src = straight(3.0)
        .replace(
            &pipe("oil_line", "oil", "mix", 0.10),
            &pipe("oil_line", "oil", "mix", 0.008),
        )
        .replace("temperature_c = 340.0", "temperature_c = 300.0")
        .replace("bed_temperature_c = 300.0", "bed_temperature_c = 340.0");
    let mut engine = build(&src).unwrap();
    let mut start = 340.0 + 273.15;
    for tick in 0..20 {
        engine.tick().unwrap();
        let s = engine.snapshot();
        let (into, bed) = (inflow(&s), node(&s, "bed"));
        assert_eq!(bed.reaction_heat_w, Some(0.0));
        assert_eq!(bed.hydrogen_into_products_kg_s, Some(0.0));
        assert_eq!(bed.residence_time_s, Some(0.0));
        let cp = sensible(into.stream.composition.fractions(), 1.0 + 273.15);
        let x = into.stream.mass_flow.value() * cp * 0.5 / 3.0e6;
        let arrives = into.stream.temperature.value();
        let end = arrives + (start - arrives) * (-x).exp();
        let got = bed_temperature(&s);
        assert!(
            (got - end).abs() < 1e-8,
            "tick {tick}: {got} K, {end} by hand"
        );
        start = got;
    }
    assert!(
        start < 340.0 + 273.15 - 1.0,
        "the gas cools the bed: {start} K"
    );
}

/// `src` with methane in its hydrogen (M92.4e, docs/DESIGN.md §89.11), listed
/// before it in the slate, dissolving by its own law (`tools/steptime/
/// prototypes/m92_4/methane_fit.py`), the bed naming its hydrogen.
fn with_methane(src: &str) -> String {
    let mixed = src
        .replace(
            "[[components]]\nname = \"hydrogen\"",
            "[[components]]\nname = \"methane\"\nphase = \"gas\"\ntb_c = -161.5\n\
             molar_mass_kg_per_mol = 0.016043\ncp_j_per_kg_k = 2230.0\n\n\
             [[components]]\nname = \"hydrogen\"",
        )
        .replace(
            "[[components]]\nname = \"distillate\"",
            "[[components.gas_solubility]]\ngas = \"methane\"\nstand_in = \"n-eicosane\"\n\
             a_mpa = 15.293633\nb_mpa = 27.585361\nc_mpa_per_k = 0.04179294\n\
             held_above_c = 150.05\n\n[[components]]\nname = \"distillate\"",
        )
        .replace("{ hydrogen = 1.0 }", "{ hydrogen = 0.7, methane = 0.3 }")
        .replace(
            "hydrogen_order",
            "hydrogen_gas = \"hydrogen\"\nhydrogen_order",
        );
    assert_eq!(mixed.matches("methane").count(), 3);
    mixed
}

/// **Methane in the hydrogen only thins it** (M92.4e): the bed reads the gas
/// it names, at that gas's own partial pressure; the reaction takes hydrogen
/// alone, and every gram of methane that enters leaves.
#[test]
fn methane_in_the_hydrogen_passes_through_the_bed() {
    let run = |src: &str| {
        let mut engine = build(src).unwrap();
        for _ in 0..20 {
            engine.tick().unwrap();
        }
        engine.snapshot()
    };
    let pure = run(&mix_then_heat("newton", UPTAKE));
    let mixed = run(&with_methane(&mix_then_heat("newton", UPTAKE)));
    let game = run(&with_methane(&mix_then_heat("simple", UPTAKE)));
    const METHANE: usize = 4;
    const HYDROGEN: usize = 5;
    let member = |name: &str, c: usize| {
        let e = edge(&mixed, name);
        e.stream.mass_flow.value() * e.stream.composition.fractions()[c]
    };
    let whole = edge(&mixed, "bed_out").stream.mass_flow.value();
    let (into, out) = (member("to_bed", METHANE), member("bed_out", METHANE));
    assert!(
        into > 0.1 && (into - out).abs() < 1e-7 * whole,
        "{into}, {out}"
    );
    let consumed = node(&mixed, "bed").hydrogen_into_products_kg_s.unwrap();
    let lost = member("to_bed", HYDROGEN) - member("bed_out", HYDROGEN);
    assert!(consumed > 0.01 && (consumed - lost).abs() < 1e-7 * whole);
    // Three tenths by mass is 5 % of the gas by moles: the hydrogen's pressure
    // falls by about that, less what the oil takes of the methane.
    let partial = |s: &Snapshot| {
        let bed = node(s, "bed");
        bed.hydrogen_partial_pressure_pa.unwrap() / bed.pressure_pa
    };
    let thinned = partial(&mixed) / partial(&pure);
    assert!((0.92..0.97).contains(&thinned), "{thinned}");
    let apart = partial(&game) / partial(&mixed) - 1.0;
    assert!(apart.abs() < 1e-6, "the solvers {apart} apart");
}

/// **The wall fails on the mixed line and its hole leaks** (M58's wall,
/// M92.2b's jet): loaded 0.3 K under its limit, the bed's reaction heats it
/// past it within a few ticks, the hole on its outlet opens on hydrogen and
/// oil, each member's mass closes at the hole, and the leak burns at the
/// declared heating value.
#[test]
fn the_wall_fails_on_the_mixed_line_and_leaks() {
    let src =
        mix_then_heat("newton", UPTAKE).replace("wall_failure_c = 550.0", "wall_failure_c = 400.3");
    let mut engine = build(&src).unwrap();
    let mut failed_at = None;
    for t in 1..=15 {
        engine.tick().unwrap_or_else(|e| panic!("tick {t}: {e}"));
        let s = engine.snapshot();
        assert!(s.solver.converged, "tick {t}");
        let failed = match &node(&s, "bed").kind {
            refinery_core::graph::NodeKind::BedReactor { wall, .. } => wall.state.is_failed(),
            _ => unreachable!(),
        };
        let leak = edge(&s, "bed_out__leak").stream.mass_flow.value();
        if !failed {
            assert_eq!(leak, 0.0, "tick {t}: a shut hole leaks nothing");
            continue;
        }
        failed_at.get_or_insert(t);
        let into = edge(&s, "bed_out").stream.mass_flow.value();
        assert!(leak > 0.5 && leak < into, "tick {t}: {leak} of {into} kg/s");
        let (up, down, hole) = (
            edge(&s, "bed_out"),
            edge(&s, "bed_out__downstream"),
            edge(&s, "bed_out__leak"),
        );
        for c in 0..CP.len() {
            let arrive = up.stream.mass_flow.value() * up.stream.composition.fractions()[c];
            let leave = down.stream.mass_flow.value() * down.stream.composition.fractions()[c]
                + hole.stream.mass_flow.value() * hole.stream.composition.fractions()[c];
            assert!(
                (arrive - leave).abs() <= 1e-9 * into,
                "tick {t}: member {c}"
            );
        }
        let fire = node(&s, "bed").wall_fire_w.unwrap();
        assert!(
            (fire - leak * 42.8e6).abs() <= 1e-9 * fire,
            "{fire} W from {leak} kg/s"
        );
    }
    assert!(failed_at.is_some_and(|t| t < 10), "{failed_at:?}");
}

/// The hydrocracker slate with its "gas" lump declared a GAS and no
/// hydrogen: the bed would read the lump the network forms as its hydrogen.
const GAS_LUMP_SLATE: &str = r#"
[[components]]
name = "vgo"
tb_c = 450.0
molar_mass_kg_per_mol = 0.40
density_kg_per_m3 = 900.0
cp_j_per_kg_k = 2400.0
[[components.gas_solubility]]
gas = "gas"
stand_in = "n-eicosane"
a_mpa = 117.55717829642199
b_mpa = 97.048355832363995
c_mpa_per_k = -0.37114383527897199
held_above_c = 150.05

[[components]]
name = "distillate"
tb_c = 260.0
molar_mass_kg_per_mol = 0.20
density_kg_per_m3 = 830.0
cp_j_per_kg_k = 2500.0

[[components]]
name = "naphtha"
tb_c = 120.0
molar_mass_kg_per_mol = 0.11
density_kg_per_m3 = 740.0
cp_j_per_kg_k = 2600.0

[[components]]
name = "gas"
phase = "gas"
tb_c = -10.0
molar_mass_kg_per_mol = 0.05
cp_j_per_kg_k = 2800.0
"#;

/// **What a mixed bed may not be is refused at load, by name.**
#[test]
fn what_a_mixed_bed_may_not_be_is_refused() {
    let base = mix_then_heat("newton", UPTAKE);
    let refused = |src: String, needle: &str| {
        let e = build(&src)
            .err()
            .unwrap_or_else(|| panic!("must refuse: {needle}"));
        assert!(e.contains(needle), "{needle}: {e}");
    };
    // No hydrogen kinetics on a mixed line: it would crack at full rate with
    // no hydrogen there.
    refused(
        base.replace("hydrogen_order = 0.5\nhydrogen_reference_bar = 100.0\n", "")
            .replace(UPTAKE, ""),
        "declaring no hydrogen_order",
    );
    // Its keys on a plant of oil alone — the shipped M57 bed — where a bed's
    // hydrogen is a pass; and an uptake table without the kinetics.
    let oil_alone = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scenarios/hydrocracker_bed.toml"
    ))
    .unwrap();
    assert!(build(&oil_alone).is_ok());
    let bed_keys = |keys: &str| {
        oil_alone.replace(
            "type = \"bed_reactor\"",
            &format!("type = \"bed_reactor\"\n{keys}"),
        )
    };
    refused(
        bed_keys("hydrogen_order = 0.5\nhydrogen_reference_bar = 100.0"),
        "declares hydrogen_order with line_flash = \"none\"",
    );
    refused(
        bed_keys("hydrogen_uptake_kg_per_kg = { distillate = 0.02 }"),
        "declares hydrogen_uptake_kg_per_kg without",
    );
    // One number without the other.
    refused(
        base.replace("hydrogen_reference_bar = 100.0\n", ""),
        "without the other",
    );
    refused(
        base.replace("hydrogen_order = 0.5", "hydrogen_order = 0.0"),
        "hydrogen_order = 0",
    );
    // Two gases: which is the hydrogen? Named, it must be a gas of the slate;
    // and a bed that reads no hydrogen names none.
    let two_gases = with_methane(&base).replace("hydrogen_gas = \"hydrogen\"\n", "");
    refused(two_gases, "declares no hydrogen_gas on a slate of 2 gas");
    for not_a_gas in ["vgo", "helium"] {
        let named = format!("hydrogen_gas = \"{not_a_gas}\"\nhydrogen_order");
        refused(
            base.replace("hydrogen_order", &named),
            "is not a gas component of the slate",
        );
    }
    refused(
        bed_keys("hydrogen_gas = \"hydrogen\""),
        "names hydrogen_gas = \"hydrogen\" without",
    );
    // Uptake on the hydrogen itself, and figures that fall along a path.
    refused(
        base.replace("gas = 0.070 }", "gas = 0.070, hydrogen = 0.1 }"),
        "bed reactor 'bed' declares hydrogen uptake for 'hydrogen', which is a gas",
    );
    refused(
        base.replace("naphtha = 0.035", "naphtha = 0.010"),
        "bed reactor 'bed' declares 0.01 kg of hydrogen per kg of 'naphtha'",
    );
    // A network that forms the gas the bed reads as its hydrogen.
    refused(
        base.replace(SLATE, GAS_LUMP_SLATE)
            .replace("{ hydrogen = 1.0 }", "{ gas = 1.0 }")
            .replace(UPTAKE, ""),
        "converts it along a path",
    );
    // A hydrogen pass beside a mixed bed: its hydrogen is in its stream.
    refused(
        format!(
            "{base}\n[nodes.pass]\ntype = \"bed_hydrogen\"\nbed = \"bed\"\nhydrogen_order = 0.5\n\
             hydrogen_reference_bar = 100.0\n"
        ),
        "furnaces, coolers, catalyst beds and separators so far",
    );
}
