//! M92.3a — a high-pressure separator (docs/DESIGN.md §89.5).
//!
//! An inline plant: gas oil and hydrogen from two supplies meet at a junction
//! at 65 °C, as after a hydrocracker's effluent cooler, and flow into a closed
//! drum at 120 bar. The gas leaves at the top through a valve, the liquid at
//! the bottom through a valve a level loop holds.

use refinery_core::energy::T_REF;
use refinery_core::graph::{ControlMode, NodeKind, SeparatorState};
use refinery_core::snapshot::{Command, EdgeSnapshot, NodeSnapshot, Snapshot};
use refinery_core::units::{Pascal, SquareMeter, Watt, R_GAS};
use refinery_core::Engine;

/// The plant on a solver, the drum starting at `level` metres.
pub(crate) fn plant(solver: &str, level: f64) -> String {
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
    // Each nozzle's stream (M92.3b, §89.6): the two phases as they stand, by
    // its gas's share of the mass, evaporated oil's latent heat with the gas.
    let liquid = &d.contents.liquid;
    for nozzle in [&d.gas_nozzle, &d.liquid_nozzle] {
        let x = nozzle.gas_share;
        for (c, w) in nozzle.composition.fractions().iter().enumerate() {
            let by_hand =
                x * gas.composition.fractions()[c] + (1.0 - x) * liquid.composition.fractions()[c];
            assert!((w - by_hand).abs() < 1e-12, "{w}, by hand {by_hand}");
        }
        close(
            1.0 / nozzle.density.value(),
            x / gas.density.value() + (1.0 - x) / liquid.density.value(),
            1e-12,
            "a nozzle's volume",
        );
        let latent = nozzle.vapour.map_or(0.0, |v| v.latent.value());
        assert!(
            (latent - x * d.contents.gas_latent.value()).abs() < 1e-6,
            "{latent} J/kg"
        );
        let equivalent = nozzle.vapour.map_or(d.temperature, |v| v.liquid_equivalent);
        let w = nozzle.composition.fractions();
        close(
            sensible(w, equivalent.value()),
            sensible(w, d.temperature.value()) + latent,
            1e-9,
            "a nozzle's enthalpy",
        );
    }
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
        let temperature = if mass > 0.0 {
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

/// The plant with the level loop in manual and its valve at `opening`.
fn by_hand(src: &str, opening: f64) -> Engine {
    let mut engine = build(src).unwrap();
    set_mode(&mut engine, ControlMode::Manual);
    open_liquid_valve(&mut engine, opening);
    engine
}

fn set_mode(engine: &mut Engine, mode: ControlMode) {
    let loop_id = engine.snapshot().controls[0].id;
    engine
        .apply(Command::SetControllerMode { loop_id, mode })
        .unwrap();
}

fn open_liquid_valve(engine: &mut Engine, opening: f64) {
    let node = node(&engine.snapshot(), "liquid_valve").id;
    engine
        .apply(Command::SetValveOpening { node, opening })
        .unwrap();
}

/// One tick, its books and its state checked.
fn checked_tick(engine: &mut Engine) -> Snapshot {
    let before = engine.snapshot();
    engine.tick().unwrap();
    let after = engine.snapshot();
    check_books(&before, &after, 0.0);
    check_state(&after);
    after
}

/// `src` with `name`'s line `diameter` metres across.
fn line_across(src: &str, name: &str, length: &str, from: &str, to: f64) -> String {
    let at =
        |d: &str| format!("from = \"{name}\"\nto = \"mix\"\nlength_m = {length}\ndiameter_m = {d}");
    assert_eq!(src.matches(&at(from)).count(), 1);
    src.replace(&at(from), &at(&to.to_string()))
}

/// Little oil coming.
fn starved(level: f64, diameter: f64) -> impl Fn(&str) -> String {
    move |solver| line_across(&plant(solver, level), "oil", "50.0", "0.10", diameter)
}

/// The share of a nozzle's volume that is the phase it stands in, by hand: the
/// phase's volume `left` of the `band` that covers the nozzle runs down as
/// `band·dh/dV = −h` while `through` m³ leave.
fn covered(left: f64, band: f64, through: f64) -> f64 {
    left * (1.0 - (-through / band).exp()) / through
}

/// The bottom shut (M92.3b, docs/DESIGN.md §89.6): the drum fills past its top
/// nozzle and carries over, until all that comes in leaves there; the bottom
/// opened again, the loop brings the level back and the top clears.
fn it_carries_over(solver: &str) -> [f64; 4] {
    let mut engine = by_hand(&plant(solver, 5.6), 0.0);
    assert_eq!(drum(&engine.snapshot()).gas_nozzle.gas_share, 1.0);
    let mut s = engine.snapshot();
    for _ in 0..300 {
        s = checked_tick(&mut engine);
    }
    let d = drum(&s);
    // Settled between the nozzle and the brim: what comes in goes over the top.
    assert!((5.7..6.0).contains(&d.level().value()), "{:?}", d.level());
    let (feed, over) = (&edge(&s, "feed_line").stream, &edge(&s, "gas_line").stream);
    close(
        over.mass_flow.value(),
        feed.mass_flow.value(),
        3e-4,
        "the carry-over",
    );
    for (o, f) in over
        .composition
        .fractions()
        .iter()
        .zip(feed.composition.fractions())
    {
        // The oil it started with is still washing out: ten minutes' worth.
        assert!((o - f).abs() < 2e-3, "{o} of it, {f} of the feed");
    }
    // The level by hand: the gas left covers the nozzle by the gas's share of
    // the volume drawn.
    let (gas, liquid) = (&d.contents.gas, &d.contents.liquid);
    let gas_mass = d.gas_nozzle.gas_share;
    let volume = gas_mass / gas.density.value() + (1.0 - gas_mass) / liquid.density.value();
    let through = over.mass_flow.value() * DT * volume;
    close(
        gas_mass / gas.density.value() / volume,
        covered(d.contents.gas_volume().value(), 0.05 * 15.0, through),
        1e-5,
        "the gas's share of the volume",
    );
    let settled = [
        d.contents.pressure.value(),
        d.level().value(),
        over.mass_flow.value(),
        gas_mass,
    ];

    open_liquid_valve(&mut engine, 1.0);
    set_mode(&mut engine, ControlMode::Auto);
    for _ in 0..300 {
        s = checked_tick(&mut engine);
    }
    let d = drum(&s);
    assert!(d.level().value() < 5.6, "{:?}", d.level());
    assert_eq!(d.gas_nozzle.gas_share, 1.0);
    settled
}

/// The bottom wide open on little oil: the drum runs down past its bottom
/// nozzle and gas blows through, until the oil that comes in leaves as it
/// comes; the bottom shut, the level comes back and covers it.
fn it_blows_through(solver: &str) -> [f64; 4] {
    let mut engine = by_hand(&starved(0.5, 0.05)(solver), 1.0);
    assert_eq!(drum(&engine.snapshot()).liquid_nozzle.vapour, None);
    let mut s = engine.snapshot();
    let mut covered_to = f64::INFINITY;
    for _ in 0..400 {
        let before = drum(&s).clone();
        s = checked_tick(&mut engine);
        if before.liquid_nozzle.gas_share == 0.0 {
            covered_to = covered_to.min(before.level().value());
        }
    }
    // Liquid alone while the nozzle is covered, to 0.05 × 6 m but for the
    // tick's own fall.
    assert!((0.3..0.36).contains(&covered_to), "{covered_to}");
    let d = drum(&s);
    assert!(d.level().value() < 0.3, "{:?}", d.level());
    let blown = d.liquid_nozzle.gas_share;
    assert!((0.05..0.9).contains(&blown), "{blown}");
    // The product line carries the gas on, beside what flashes out of the oil.
    let product = &edge(&s, "product_line").stream;
    assert!(product.composition.fractions()[HYDROGEN] > 0.9 * blown);
    let settled = [
        d.contents.pressure.value(),
        d.level().value(),
        flow(&s, "liquid_line"),
        blown,
    ];

    open_liquid_valve(&mut engine, 0.0);
    for _ in 0..400 {
        s = checked_tick(&mut engine);
    }
    let d = drum(&s);
    assert!(d.level().value() > 0.3, "{:?}", d.level());
    assert_eq!(d.liquid_nozzle.vapour, None);
    settled
}

/// The solvers agree on both stories.
#[test]
fn slow_it_carries_over_and_blows_through() {
    std::thread::scope(|scope| {
        for story in [it_carries_over, it_blows_through] {
            let newton = scope.spawn(move || story("newton"));
            let simple = scope.spawn(move || story("simple"));
            for (n, s) in newton
                .join()
                .unwrap()
                .into_iter()
                .zip(simple.join().unwrap())
            {
                close(n, s, 1e-5, "Newton against the game solver");
            }
        }
    });
}

/// No oil coming, the bottom open: the drum empties and goes on as a drum of
/// gas, the bottom valve passing gas.
fn it_runs_empty(solver: &str) {
    let mut engine = by_hand(&starved(0.05, 0.001)(solver), 1.0);
    let mut s = engine.snapshot();
    for _ in 0..80 {
        s = checked_tick(&mut engine);
    }
    let d = drum(&s);
    assert!(d.level().value() < 1e-6, "{:?}", d.level());
    assert!(d.liquid_nozzle.gas_share > 0.999);
    assert!(flow(&s, "liquid_line") > 1.0);
}

#[test]
fn it_runs_empty_newton() {
    it_runs_empty("newton");
}

#[test]
fn slow_it_runs_empty_simple() {
    it_runs_empty("simple");
}

/// A bottom valve many times too large, on a long tick: the first solve draws
/// more than the drum holds, and the nozzle is read again on what it drew. And
/// a drum drawn below its recycle line's pressure, which then feeds it: the
/// hydrogen that turns round is weighed as hydrogen, not as the oily gas the
/// line last carried (47.8 t/m³, where Newton stopped).
fn it_empties_at_once(solver: &str) {
    for (dt, ticks, level) in [("2.0", 20, 1.0), ("0.1", 30, 0.05)] {
        let src = starved(level, 0.03)(solver)
            .replace("kv = 30.0", "kv = 200.0")
            .replace("dt = 0.5", &format!("dt = {dt}"));
        let mut engine = by_hand(&src, 1.0);
        for tick in 0..ticks {
            let before = drum(&engine.snapshot()).contents.liquid.mass.value();
            engine
                .tick()
                .unwrap_or_else(|e| panic!("{solver}, {dt} s, tick {tick}: {e}"));
            let s = engine.snapshot();
            check_state(&s);
            let out = &edge(&s, "liquid_line").stream;
            let gas = out.latent.map_or(0.0, |_| {
                // What left is a mix of the two phases: its hydrogen, but for
                // the dissolved trace, is the gas's.
                out.composition.fractions()[HYDROGEN]
            });
            let drawn = out.mass_flow.value() * dt.parse::<f64>().unwrap() * (1.0 - gas - 0.03);
            assert!(
                drawn <= before * 1.001,
                "tick {tick}: {drawn} of {before} kg"
            );
        }
        assert!(flow(&engine.snapshot(), "gas_line") < 0.0);
    }
}

#[test]
fn slow_it_empties_at_once_newton() {
    it_empties_at_once("newton");
}

#[test]
fn slow_it_empties_at_once_simple() {
    it_empties_at_once("simple");
}

/// An overfilled drum whose supplies fall away sends its mix back through the
/// valve on its feed, by the liquid law at the mixture's density, `Q = Kv·√(ΔP/
/// SG)` (B63), not by the gas's.
#[test]
fn a_full_drum_runs_back_through_its_feed_valve() {
    let src = plant("newton", 5.69)
        .replace(
            "from = \"mix\"\nto = \"drum\"",
            "from = \"feed_valve\"\nto = \"drum\"",
        )
        .replace(
            "[[pipes]]\nname = \"feed_line\"",
            "[[pipes]]\nname = \"inlet_line\"\nfrom = \"mix\"\nto = \"feed_valve\"\nlength_m = 2.0\n\
             diameter_m = 0.3\n\n[[pipes]]\nname = \"feed_line\"",
        )
        .replace(
            "[nodes.mix]",
            "[nodes.feed_valve]\ntype = \"valve\"\nkv = 30.0\nopening = 1.0\nx_t = 0.7\n\n[nodes.mix]",
        );
    let mut engine = by_hand(&src, 0.0);
    while drum(&engine.snapshot()).gas_nozzle.gas_share > 0.5 {
        checked_tick(&mut engine);
        assert!(engine.snapshot().tick < 400);
    }
    let s = engine.snapshot();
    for name in ["oil", "hydrogen"] {
        engine
            .apply(Command::SetReservoirPressure {
                node: node(&s, name).id,
                pressure: Pascal(70.0e5),
            })
            .unwrap();
    }
    let density = drum(&s).gas_nozzle.density.value();
    let s = checked_tick(&mut engine);
    let dp = node(&s, "drum").pressure_pa - node(&s, "mix").pressure_pa;
    assert!(dp > 20.0e5, "{dp}");
    let by_hand = 30.0 / 3600.0 * (dp / 1e5 / (density / 1000.0)).sqrt() * density;
    close(-flow(&s, "feed_line"), by_hand, 0.05, "the flow back");
}

/// No hydrogen coming and the bottom shut: the oil takes the gas over it into
/// solution, and a drum of liquid alone is refused by name.
#[test]
fn slow_a_drum_with_no_gas_left_is_refused_by_name() {
    for solver in ["newton", "simple"] {
        let src = line_across(&plant(solver, 5.6), "hydrogen", "50.0", "0.08", 0.001);
        let mut engine = by_hand(&src, 0.0);
        let stopped = (0..200).find_map(|_| engine.tick().err()).unwrap();
        assert!(
            stopped
                .to_string()
                .contains("separator 'drum' has filled with liquid"),
            "{stopped}"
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

/// The plant with a check valve (Kv 100, full lift at 0.1 bar) between the
/// hydrogen supply and the junction, 2 m of pipe after it.
fn with_hydrogen_check_valve(src: &str) -> String {
    let (line, feed, mix) = (
        "from = \"hydrogen\"\nto = \"mix\"",
        "[[pipes]]\nname = \"feed_line\"",
        "[nodes.mix]",
    );
    for once in [line, feed, mix] {
        assert_eq!(src.matches(once).count(), 1, "{once}");
    }
    src.replace(line, "from = \"hydrogen\"\nto = \"disc\"")
        .replace(
            feed,
            &format!(
                "[[pipes]]\nname = \"disc_line\"\nfrom = \"disc\"\nto = \"mix\"\n\
                 length_m = 2.0\ndiameter_m = 0.08\n\n{feed}"
            ),
        )
        .replace(
            mix,
            &format!(
                "[nodes.disc]\ntype = \"check_valve\"\nkv = 100.0\nfull_open_bar = 0.1\n\
                 x_t = 0.7\n\n{mix}"
            ),
        )
}

/// The two supplies' pressures [bar] set in the file.
fn supplied(src: &str, oil: &str, hydrogen: &str) -> String {
    let mut out = src.to_string();
    for (name, bar) in [("oil", oil), ("hydrogen", hydrogen)] {
        let at = |bar: &str| format!("[nodes.{name}]\ntype = \"source\"\npressure_bar = {bar}");
        assert_eq!(out.matches(&at("126.0")).count(), 1);
        out = out.replace(&at("126.0"), &at(bar));
    }
    out
}

/// What a check valve and its outlet pipe pass [kg/s] at a forward drive [Pa],
/// by hand: the smoothstep opening, the valve's `ΔP = (Q/Kv·x)²·SG` and the
/// pipe's Darcy–Weisbach friction (f = 0.02) in series, at one density. `gas`:
/// the valve's inlet pressure [Pa] and choking ratio `F_k·x_T`. SG is against
/// the engine's reference water, 998 kg/m³.
fn through_the_disc(
    drive: f64,
    density: f64,
    gas: Option<(f64, f64)>,
    kv: f64,
    length: f64,
    diameter: f64,
) -> f64 {
    let t = (drive / 0.1e5).clamp(0.0, 1.0);
    let opening = t * t * (3.0 - 2.0 * t);
    let valve = 1.0e5 * density / 998.0 * (3600.0 / (kv * opening)).powi(2);
    let area = std::f64::consts::FRAC_PI_4 * diameter * diameter;
    let pipe = 0.02 * length / diameter * density / 2.0 / (area * area);
    // In gas service the valve's flow is `Y` of that, `Y = 1 − x/(3·F_k·x_T)`
    // with `x` its own drop over its inlet's pressure (IEC 60534-2-1).
    let share = drive * valve / (valve + pipe);
    let y = 1.0 - gas.map_or(0.0, |(inlet, x_choke)| share / inlet / (3.0 * x_choke));
    density * (drive / (valve / (y * y) + pipe)).sqrt()
}

/// A check valve on the hydrogen's line of an overfilled drum (M92.4a, docs/
/// DESIGN.md §89.7): the hydrogen supply below the pressure the drum climbs to,
/// where without the disc oil runs back into it and the tick does not settle
/// (DEFERRED B75). Oil (bar), hydrogen (bar), tick (s), level (m), the bottom
/// valve shut or not, ticks.
type Overfed = (&'static str, &'static str, &'static str, f64, bool, u32);

/// Runs one, its books and its state checked every tick; the least and the most
/// hydrogen it took [kg/s], and the drum's last pressure [Pa] and level [m].
fn overfed(solver: &str, (oil, hydrogen, dt, level, shut, ticks): Overfed) -> [f64; 4] {
    let src = supplied(
        &with_hydrogen_check_valve(&plant(solver, level)),
        oil,
        hydrogen,
    );
    let src = src.replace("dt = 0.5", &format!("dt = {dt}"));
    let mut engine = if shut {
        by_hand(&src, 0.0)
    } else {
        build(&src).unwrap()
    };
    let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
    for tick in 0..ticks {
        engine
            .tick()
            .unwrap_or_else(|e| panic!("{solver}, {oil}/{hydrogen} bar, {dt} s, tick {tick}: {e}"));
        let s = engine.snapshot();
        check_state(&s);
        let through = flow(&s, "disc_line");
        close(
            flow(&s, "hydrogen_line") + 1.0,
            through + 1.0,
            1e-6,
            "the hydrogen into the disc and out of it",
        );
        // By hand, wherever the disc is well off its seat (nearer, the solvers'
        // 1 Pa smoothing of a drop shows): ideal hydrogen at the disc's own
        // pressure and temperature.
        let (disc, mix) = (node(&s, "disc").pressure_pa, node(&s, "mix").pressure_pa);
        if disc - mix > 2.0e3 {
            let density = disc * MOLAR_MASS[HYDROGEN] / (R_GAS * node(&s, "disc").temperature_k);
            let gamma = CP[HYDROGEN] / (CP[HYDROGEN] - R_GAS / MOLAR_MASS[HYDROGEN]);
            let x_choke = gamma / 1.4 * 0.7;
            close(
                through,
                through_the_disc(disc - mix, density, Some((disc, x_choke)), 100.0, 2.0, 0.08),
                3e-4,
                &format!("the hydrogen through the disc at {} Pa", disc - mix),
            );
        }
        least = least.min(through);
        most = most.max(through);
    }
    let s = engine.snapshot();
    let d = drum(&s);
    [least, most, d.contents.pressure.value(), d.level().value()]
}

/// Held shut from the start by oil at 150 bar, opening as the junction falls;
/// a drum filling past its top; a full one on a long tick.
const OVERFED: [Overfed; 4] = [
    ("150.0", "121.0", "0.1", 2.0, true, 40),
    ("126.0", "121.0", "0.5", 5.6, true, 60),
    ("150.0", "121.0", "0.5", 5.6, false, 40),
    ("126.0", "121.0", "2.0", 5.6, false, 10),
];

#[test]
fn slow_a_check_valve_keeps_the_oil_out_of_the_hydrogen() {
    let ends: Vec<[f64; 4]> = OVERFED
        .iter()
        .map(|case| overfed("newton", *case))
        .collect();
    for (case, [least, most, ..]) in OVERFED.iter().zip(&ends) {
        assert!(*least > -1e-6, "{case:?}: {least} kg/s back");
        assert!(*most > 0.5, "{case:?}: at most {most} kg/s");
    }
    // The first case's disc seats.
    assert!(ends[0][0] < 1e-6, "{ends:?}");
}

/// The game solver on the same disc, and the two alike.
#[test]
fn slow_the_solvers_agree_on_the_check_valve() {
    for case in [
        ("150.0", "121.0", "0.1", 2.0, true, 15),
        ("126.0", "121.0", "0.5", 5.6, true, 12),
    ] {
        let [newton, simple] = ["newton", "simple"].map(|solver| overfed(solver, case));
        for (n, s) in newton.iter().zip(&simple) {
            assert!(
                (n - s).abs() <= 1e-5 * n.abs().max(1.0),
                "{case:?}: {n} against {s}"
            );
        }
    }
}

/// A check valve on the mixed line itself: forward it passes the mixture by the
/// liquid law at its density (B63), and a full drum whose supplies are lost
/// does not run back through it.
#[test]
fn a_check_valve_on_the_mixed_line_holds_a_full_drum() {
    let src = plant("newton", 5.69)
        .replace(
            "from = \"mix\"\nto = \"drum\"\nlength_m = 20.0\ndiameter_m = 0.15",
            "from = \"disc\"\nto = \"drum\"\nlength_m = 2.0\ndiameter_m = 0.30",
        )
        .replace(
            "[[pipes]]\nname = \"feed_line\"",
            "[[pipes]]\nname = \"inlet_line\"\nfrom = \"mix\"\nto = \"disc\"\nlength_m = 20.0\n\
             diameter_m = 0.15\n\n[[pipes]]\nname = \"feed_line\"",
        )
        .replace(
            "[nodes.mix]",
            "[nodes.disc]\ntype = \"check_valve\"\nkv = 400.0\nfull_open_bar = 0.1\n\n[nodes.mix]",
        );
    let mut engine = build(&src).unwrap();
    let mut s = engine.snapshot();
    for _ in 0..20 {
        s = checked_tick(&mut engine);
    }
    let feed = &edge(&s, "feed_line").stream;
    assert!(feed.composition.fractions()[HYDROGEN] > 0.01, "a mixture");
    let drive = node(&s, "disc").pressure_pa - node(&s, "drum").pressure_pa;
    let passed = |density: f64| through_the_disc(drive, density, None, 400.0, 2.0, 0.30);
    // `ṁ ∝ √ρ`: the density its flow comes to is the mixture's, by hand from
    // the ideal gas and the oil in it (dissolved hydrogen and evaporated oil
    // are a few per cent of the gas).
    let density = (feed.mass_flow.value() / passed(1.0)).powi(2);
    let w = feed.composition.fractions();
    let gas = w[HYDROGEN] * R_GAS * 338.15 / (MOLAR_MASS[HYDROGEN] * node(&s, "disc").pressure_pa);
    let oil = w[0] / 740.0 + w[1] / 850.0 + w[2] / 900.0;
    close(density, 1.0 / (gas + oil), 0.05, "the mixture's density");

    for name in ["oil", "hydrogen"] {
        engine
            .apply(Command::SetReservoirPressure {
                node: node(&s, name).id,
                pressure: Pascal(70.0e5),
            })
            .unwrap();
    }
    for _ in 0..5 {
        s = checked_tick(&mut engine);
        let back = flow(&s, "feed_line");
        assert!(back.abs() < 1e-6, "{back} kg/s through a shut disc");
    }
    assert!(node(&s, "drum").pressure_pa > 100.0e5);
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
