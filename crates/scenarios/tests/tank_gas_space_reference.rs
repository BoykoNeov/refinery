//! M99 (docs/DESIGN.md §99): a closed tank that counts its blanket's gas.
//!
//! 1. the gas it holds at load, and what its liquid's vapour leaves for it, by hand;
//! 2. the level falling expands it, by Boyle's law;
//! 3. what its supply passes, by ISA-75.01, and none of it backwards;
//! 4. its vent carries the liquid's vapour by Raoult's and Dalton's laws, and the
//!    tank's books close: the gas, every cut, and the heat;
//! 5. two loops on its valves hold it;
//! 6. a drum run dry, and valves far too large, stop nothing;
//! 7. what is refused, at load and by command.

use refinery_core::components::Composition;
use refinery_core::graph::{GasSpace, NodeId, TankState};
use refinery_core::snapshot::Command;
use refinery_core::units::{Kelvin, Pascal};
use refinery_core::Engine;

const R: f64 = 8.314_462_618;
const T: f64 = 393.15;
const M_N2: f64 = 0.028_013_4;
const AREA: f64 = 4.0;

/// 24 m³ of drum on 120 °C oil of two cuts, nitrogen at 7 bar behind one valve,
/// the air behind another, and a line out to 1.2 bar.
fn plant(solver: &str, outlet_opening: f64, loops: &str) -> String {
    format!(
        r#"
[meta]
name = "closed drum"

[simulation]
dt = 0.5

[fidelity]
flow = "{solver}"
thermo = "trouton"
reactions = "none"
boiloff = "flash"

[[components]]
name = "light"
tb_c = 90.0
molar_mass_kg_per_mol = 0.100
density_kg_per_m3 = 700.0
cp_j_per_kg_k = 2300.0

[[components]]
name = "heavy"
tb_c = 200.0
molar_mass_kg_per_mol = 0.170
density_kg_per_m3 = 780.0
cp_j_per_kg_k = 2300.0

[[components]]
name = "nitrogen"
tb_c = -195.8
molar_mass_kg_per_mol = 0.0280134
phase = "gas"
cp_j_per_kg_k = 1040.0

[nodes.drum]
type = "tank"
area_m2 = {AREA}
height_m = 6.0
initial_level_m = 3.0
temperature_c = 120.0
composition = {{ light = 0.4, heavy = 0.6 }}
blanket_bar = 3.5
blanket = {{ supply = "supply", vent = "vent" }}

[nodes.main]
type = "source"
pressure_bar = 7.0
temperature_c = 25.0
composition = {{ nitrogen = 1.0 }}

[nodes.supply]
type = "valve"
kv = 10.0
opening = 0.0
x_t = 0.7

[nodes.vent]
type = "valve"
kv = 10.0
opening = 0.0
x_t = 0.7

[nodes.flare]
type = "atmosphere"

[nodes.outlet]
type = "valve"
kv = 40.0
opening = {outlet_opening}

[nodes.out]
type = "sink"
pressure_bar = 1.2
temperature_c = 20.0
composition = {{ heavy = 1.0 }}

[[pipes]]
name = "main_line"
from = "main"
to = "supply"
length_m = 30.0
diameter_m = 0.05

[[pipes]]
name = "gas_in"
from = "supply"
to = "drum"
length_m = 5.0
diameter_m = 0.05

[[pipes]]
name = "gas_out"
from = "drum"
to = "vent"
length_m = 5.0
diameter_m = 0.05

[[pipes]]
name = "flare_line"
from = "vent"
to = "flare"
length_m = 30.0
diameter_m = 0.05

[[pipes]]
name = "line"
from = "drum"
to = "outlet"
length_m = 10.0
diameter_m = 0.1

[[pipes]]
name = "line_out"
from = "outlet"
to = "out"
length_m = 10.0
diameter_m = 0.1
{loops}"#
    )
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

fn node(engine: &Engine, name: &str) -> NodeId {
    engine.graph.find_node(name).unwrap()
}

fn drum(engine: &Engine) -> TankState {
    let s = engine.snapshot();
    s.tanks
        .iter()
        .find(|(name, _)| name == "drum")
        .unwrap()
        .1
        .clone()
}

fn space(engine: &Engine) -> GasSpace {
    *drum(engine).gas_space.unwrap()
}

/// The drum's pressure over its liquid [Pa].
fn pressure(engine: &Engine) -> f64 {
    drum(engine).surface_pressure().value()
}

fn stream(engine: &Engine, name: &str) -> refinery_core::stream::Stream {
    let s = engine.snapshot();
    let edge = s.edges.iter().find(|e| e.name == name).unwrap();
    edge.stream.clone()
}

fn open(engine: &mut Engine, valve: &str, opening: f64) {
    let node = node(engine, valve);
    engine
        .apply(Command::SetValveOpening { node, opening })
        .unwrap();
}

fn run(engine: &mut Engine, ticks: u32) {
    for _ in 0..ticks {
        engine.tick().unwrap();
    }
}

/// Trouton's rule, `Δh = 88·Tb` [J/mol], and Clausius–Clapeyron from the normal
/// boiling point [Pa].
fn vapour_pressure(tb: f64) -> f64 {
    101_325.0 * (88.0 * tb / R * (1.0 / tb - 1.0 / T)).exp()
}

/// The two cuts' partial pressures over 40 % light by mass, by Raoult [Pa].
fn partials() -> [f64; 2] {
    let moles = [0.4 / 0.100, 0.6 / 0.170];
    let total = moles[0] + moles[1];
    [
        moles[0] / total * vapour_pressure(363.15),
        moles[1] / total * vapour_pressure(473.15),
    ]
}

/// 1. `m = (P − P_oil)·V·M/(R·T)`, 12 m³ of the drum's 24 left to the gas; with
///    both valves shut and nothing drawn it stands there.
#[test]
fn the_gas_held_at_load_is_what_the_liquids_vapour_leaves() {
    let mut engine = build(&plant("newton", 0.0, "")).unwrap();
    let oil: f64 = partials().iter().sum();
    let by_hand = (3.5e5 - oil) * 12.0 * M_N2 / (R * T);
    let held = space(&engine).mass.value();
    assert!((held / by_hand - 1.0).abs() < 1e-6, "{held} {by_hand}");
    run(&mut engine, 200);
    assert!((pressure(&engine) - 3.5e5).abs() < 1.0);
    assert_eq!(space(&engine).mass.value(), held);
}

fn boyle(solver: &str) {
    let mut engine = build(&plant(solver, 0.3, "")).unwrap();
    let held = space(&engine).mass.value();
    let oil: f64 = partials().iter().sum();
    run(&mut engine, 1800);
    let level = drum(&engine).level(&engine.slate).value();
    assert!(level < 2.0, "{solver} {level}");
    let by_hand = oil + (3.5e5 - oil) * 3.0 / (6.0 - level);
    let is = pressure(&engine);
    assert!((is / by_hand - 1.0).abs() < 1e-6, "{solver} {is} {by_hand}");
    assert_eq!(space(&engine).mass.value(), held, "no gas came or went");
}

#[test]
fn the_level_falling_expands_the_gas_newton() {
    boyle("newton");
}

#[test]
fn the_level_falling_expands_the_gas_simple() {
    boyle("simple");
}

fn supply(solver: &str) {
    let mut engine = build(&plant(solver, 0.0, "")).unwrap();
    open(&mut engine, "supply", 0.5);
    let before = space(&engine).mass.value();
    engine.tick().unwrap();
    // ISA-75.01, compressible: ṁ = Y·√(x·ρ₁·P₁)·Cv, at Kv = 5: a drop of 1 bar
    // passes Kv m³/h of water. x = 0.5, x_choke = γ/1.4·0.7, Y = 1 − x/(3·x_choke).
    let gamma = 1040.0 / (1040.0 - R / M_N2);
    let x_choke = gamma / 1.4 * 0.7;
    let density = 7.0e5 * M_N2 / (R * 298.15);
    let expansion = 1.0 - 0.5 / (3.0 * x_choke);
    let volume = 5.0 / 3600.0 * (0.5 * 7.0 * 999.0 / density).sqrt() * expansion;
    let flow = stream(&engine, "gas_in").mass_flow.value();
    assert!(
        (flow / (volume * density) - 1.0).abs() < 2e-3,
        "{solver} {flow} {}",
        volume * density
    );
    let gained = space(&engine).mass.value() - before;
    assert!((gained - flow * 0.5).abs() < 1e-12);

    // Left open it stops at the main's pressure and never passes it, and a main
    // lost takes nothing back.
    run(&mut engine, 1200);
    let full = pressure(&engine);
    assert!((full - 7.0e5).abs() < 200.0, "{solver} {full}");
    let main = node(&engine, "main");
    engine
        .apply(Command::SetReservoirPressure {
            node: main,
            pressure: Pascal(1.0e5),
        })
        .unwrap();
    let held = space(&engine).mass.value();
    run(&mut engine, 20);
    assert_eq!(stream(&engine, "gas_in").mass_flow.value(), 0.0);
    assert_eq!(space(&engine).mass.value(), held);
}

#[test]
fn the_supply_passes_what_isa_says_and_nothing_back_newton() {
    supply("newton");
}

#[test]
fn the_supply_passes_what_isa_says_and_nothing_back_simple() {
    supply("simple");
}

/// The liquid's and the gas's heat, on the engine's own datum [J].
fn heat(engine: &Engine) -> f64 {
    let tank = drum(engine);
    let space = tank.gas_space.as_ref().unwrap();
    let of = |composition: &Composition, mass| {
        engine
            .enthalpy()
            .enthalpy_stock(&engine.slate, composition, mass, tank.temperature)
            .unwrap()
    };
    of(&tank.composition, tank.mass) + of(&Composition::pure(3, space.component), space.mass)
}

fn vent(solver: &str) {
    let mut engine = build(&plant(solver, 0.0, "")).unwrap();
    open(&mut engine, "vent", 1.0);
    engine.tick().unwrap();
    // The first tick's stream, by Raoult and Dalton.
    let [light, heavy] = partials();
    let shares = [light * 0.100, heavy * 0.170, (3.5e5 - light - heavy) * M_N2];
    let total: f64 = shares.iter().sum();
    let gas = stream(&engine, "gas_out");
    for (is, by_hand) in gas.composition.fractions().iter().zip(shares) {
        assert!((is - by_hand / total).abs() < 1e-6, "{solver} {is}");
    }
    // ISA-75.01 on that mixture, choked: Y = 2/3 at x_choke = γ/1.4·0.7, Kv = 10.
    let moles_per_kg = (light + heavy + (3.5e5 - light - heavy)) / total;
    let cp = (2300.0 * (shares[0] + shares[1]) + 1040.0 * shares[2]) / total;
    let x_choke = cp / (cp - R * moles_per_kg) / 1.4 * 0.7;
    assert!(x_choke < 1.0 - 1.01325 / 3.5, "premise: choked");
    let density = 3.5e5 / (moles_per_kg * R * T);
    let volume = 10.0 / 3600.0 * (x_choke * 3.5 * 999.0 / density).sqrt() * 2.0 / 3.0;
    let flow = gas.mass_flow.value();
    assert!(
        (flow / (volume * density) - 1.0).abs() < 2e-3,
        "{solver} {flow} {}",
        volume * density
    );
    // Trouton's latent heat, a mole.
    let latent = 88.0 * (light * 363.15 + heavy * 473.15) / total;
    assert!((gas.latent.unwrap().value() / latent - 1.0).abs() < 1e-6);

    // Both valves open and the oil drawn: every member and the heat, over the ticks.
    open(&mut engine, "supply", 0.4);
    open(&mut engine, "outlet", 0.2);
    let start = drum(&engine);
    let heat_before = heat(&engine);
    let (mut members, mut heat_in) = ([0.0; 3], 0.0);
    for _ in 0..400 {
        engine.tick().unwrap();
        for (name, sign) in [("gas_in", 1.0), ("gas_out", -1.0), ("line", -1.0)] {
            let stream = stream(&engine, name);
            for (sum, share) in members.iter_mut().zip(stream.composition.fractions()) {
                *sum += sign * stream.mass_flow.value() * share * 0.5;
            }
            heat_in += sign
                * 0.5
                * engine
                    .enthalpy()
                    .stream_enthalpy_flux(&engine.slate, &stream)
                    .unwrap()
                    .value();
            // A stream is published at its pipe's far end: the line's friction in
            // it, which the drum did not give it.
            if name == "line" {
                let s = engine.snapshot();
                let line = s.edges.iter().find(|e| e.name == name).unwrap();
                heat_in += 0.5 * line.dissipation_w;
            }
        }
    }
    let end = drum(&engine);
    let held = |tank: &TankState, c: usize| {
        let gas = tank.gas_space.as_ref().unwrap();
        tank.mass.value() * tank.composition.fractions()[c]
            + if c == gas.component {
                gas.mass.value()
            } else {
                0.0
            }
    };
    for (c, moved) in members.iter().enumerate() {
        let change = held(&end, c) - held(&start, c);
        assert!(
            (change - moved).abs() < 1e-7,
            "{solver} {c} {change} {moved}"
        );
        assert!(
            moved.abs() > 1.0,
            "{solver} {c} {moved}: every member moved"
        );
    }
    let warmed = heat(&engine) - heat_before;
    assert!(
        (warmed - heat_in).abs() < 1e-9 * heat_in.abs(),
        "{solver} {warmed} {heat_in}"
    );
    assert!(end.temperature.value() < T - 0.05, "the vapour took heat");
    // Only the vent carries latent heat, and only while it passes.
    open(&mut engine, "vent", 0.0);
    engine.tick().unwrap();
    assert_eq!(stream(&engine, "gas_out").latent, None);
}

#[test]
fn the_vent_takes_the_liquids_vapour_and_the_books_close_newton() {
    vent("newton");
}

#[test]
fn the_vent_takes_the_liquids_vapour_and_the_books_close_simple() {
    vent("simple");
}

const LOOPS: &str = r#"
[[controls]]
name = "gas_in"
measurement = { node = "drum", variable = "pressure" }
actuator = "supply"
algorithm = "pi"
mode = "auto"
action = "reverse"
setpoint_bar = 3.5
gain_per_bar = 2.0
integral_time_s = 30.0
initial_output = 0.0

[[controls]]
name = "gas_out"
measurement = { node = "drum", variable = "pressure" }
actuator = "vent"
algorithm = "pi"
mode = "auto"
setpoint_bar = 3.7
gain_per_bar = 2.0
integral_time_s = 30.0
initial_output = 0.0
"#;

/// 5. The level drawn down 2 m, the supply makes up the volume: the drum on its
///    set, and the gas half as much again.
#[test]
fn two_loops_hold_it() {
    let mut engine = build(&plant("newton", 0.3, LOOPS)).unwrap();
    let held = space(&engine).mass.value();
    let mut lowest = f64::INFINITY;
    for _ in 0..1800 {
        engine.tick().unwrap();
        lowest = lowest.min(pressure(&engine));
    }
    assert!(lowest > 3.40e5, "{lowest}");
    let volume = drum(&engine).gas_volume(&engine.slate).value();
    let gained = space(&engine).mass.value() / held;
    assert!(volume > 16.0, "{volume}");
    assert!((gained / (volume / 12.0) - 1.0).abs() < 0.02, "{gained}");
    // Both setpoints lowered with the level still: the vent lets it down to its
    // own, and past it by what its memory takes to run down, short of the supply's.
    open(&mut engine, "outlet", 0.0);
    engine
        .apply(Command::SetSetpoint {
            loop_id: refinery_core::graph::LoopId(1),
            value: refinery_core::graph::ControlledValue::Pressure { pa: Pascal(2.8e5) },
        })
        .unwrap();
    engine
        .apply(Command::SetSetpoint {
            loop_id: refinery_core::graph::LoopId(0),
            value: refinery_core::graph::ControlledValue::Pressure { pa: Pascal(2.5e5) },
        })
        .unwrap();
    run(&mut engine, 1500);
    let now = pressure(&engine);
    assert!((2.51e5..=2.8e5).contains(&now), "{now}");
}

fn corners(solver: &str) {
    // Drawn dry with its gas on, then its gas let go: only a dry drum's vent
    // passes the gas alone, down to what the last of the liquid makes.
    let wide = plant(solver, 1.0, "").replace("kv = 40.0", "kv = 200.0");
    let mut engine = build(&wide).unwrap();
    run(&mut engine, 2000);
    let left = drum(&engine).mass.value();
    assert!(left < 60.0, "{solver} {left}");
    open(&mut engine, "outlet", 0.0);
    open(&mut engine, "vent", 1.0);
    engine.tick().unwrap();
    assert_eq!(
        stream(&engine, "gas_out").composition.fractions(),
        [0.0, 0.0, 1.0]
    );
    run(&mut engine, 1000);
    let left = pressure(&engine);
    assert!((101_000.0..=1.35e5).contains(&left), "{solver} {left}");

    // Valves a hundred times too large: the pressure goes to what drives it, and
    // stops there.
    let huge = plant(solver, 0.0, "").replace("kv = 10.0", "kv = 1000.0");
    let mut engine = build(&huge).unwrap();
    open(&mut engine, "supply", 1.0);
    for _ in 0..50 {
        engine.tick().unwrap();
        let now = pressure(&engine);
        assert!((3.49e5..7.0e5 * 1.001).contains(&now), "{solver} {now}");
    }
    open(&mut engine, "supply", 0.0);
    open(&mut engine, "vent", 1.0);
    let mut last = pressure(&engine);
    for _ in 0..50 {
        engine.tick().unwrap();
        let now = pressure(&engine);
        assert!(now <= last && now > 1.0e5, "{solver} {last} {now}");
        last = now;
    }
}

#[test]
fn a_dry_drum_and_huge_valves_stop_nothing_newton() {
    corners("newton");
}

#[test]
fn a_dry_drum_and_huge_valves_stop_nothing_simple() {
    corners("simple");
}

const FEED: &str = r#"
[nodes.feed]
type = "source"
pressure_bar = 5.0
temperature_c = 120.0
composition = { light = 0.4, heavy = 0.6 }

[nodes.inlet]
type = "valve"
kv = 20.0
opening = 1.0

[[pipes]]
name = "feed_line"
from = "feed"
to = "inlet"
length_m = 10.0
diameter_m = 0.1

[[pipes]]
name = "feed_in"
from = "inlet"
to = "drum"
length_m = 10.0
diameter_m = 0.1
"#;

/// A dry drum that is fed passes its feed on, and its gas stays: the supply open
/// against an open vent, none of the nitrogen going out with the liquid. The first
/// build mixed it in, and the joined plant stopped on the tick its drum ran dry.
fn fed_and_dry(solver: &str) {
    let src = plant(solver, 1.0, FEED)
        .replace("kv = 40.0", "kv = 200.0")
        .replace("initial_level_m = 3.0", "initial_level_m = 0.05");
    let mut engine = build(&src).unwrap();
    open(&mut engine, "supply", 0.3);
    open(&mut engine, "vent", 1.0);
    run(&mut engine, 200);
    assert!(drum(&engine).mass.value() < 1.0, "premise: dry");
    let (fed, line) = (stream(&engine, "feed_in"), stream(&engine, "line"));
    let gas = stream(&engine, "gas_in").mass_flow.value();
    assert!(gas > 0.05, "premise: gas going in, {gas}");
    assert_eq!(line.composition.fractions()[2], 0.0, "{solver}");
    assert!(
        (line.mass_flow.value() - fed.mass_flow.value()).abs() < 1e-6,
        "{solver}: {} {}",
        line.mass_flow.value(),
        fed.mass_flow.value()
    );
}

#[test]
fn a_dry_drum_passes_its_feed_on_and_not_its_gas_newton() {
    fed_and_dry("newton");
}

#[test]
fn a_dry_drum_passes_its_feed_on_and_not_its_gas_simple() {
    fed_and_dry("simple");
}

/// A drum with next to no gas, warmed by a hotter feed: its pressure follows its
/// liquid's, so nothing boils off and what came in is what it holds.
#[test]
fn a_warming_drum_does_not_boil() {
    let oil: f64 = partials().iter().sum();
    let src = plant("newton", 0.0, FEED)
        .replace(
            "blanket_bar = 3.5",
            &format!("blanket_bar = {}", (oil + 1.0) / 1e5),
        )
        .replacen(
            "pressure_bar = 5.0\ntemperature_c = 120.0",
            "pressure_bar = 8.0\ntemperature_c = 200.0",
            1,
        )
        .replace("kv = 20.0", "kv = 100.0");
    let mut engine = build(&src).unwrap();
    let start = drum(&engine);
    let mut fed = 0.0;
    for _ in 0..200 {
        engine.tick().unwrap();
        fed += 0.5 * stream(&engine, "feed_in").mass_flow.value();
    }
    let end = drum(&engine);
    assert!(end.temperature.value() > T + 1.0, "premise: warmed");
    let gained = end.mass.value() - start.mass.value();
    assert!((gained - fed).abs() < 1e-6, "{gained} {fed}");
}

/// A huge vent on a cold liquid, which makes less than the air's pressure of its
/// own: the drum comes down to the flare's and no further. And on a hot one with a
/// trace of a light cut, more of it in the space than in the liquid: the vent
/// takes no more of that than there is.
#[test]
fn a_huge_vent_takes_no_more_than_there_is() {
    let huge = plant("newton", 0.0, "").replace("kv = 10.0", "kv = 1000.0");
    let cold = huge.replace("temperature_c = 120.0", "temperature_c = 40.0");
    let mut engine = build(&cold).unwrap();
    open(&mut engine, "vent", 1.0);
    for _ in 0..50 {
        engine.tick().unwrap();
        let now = pressure(&engine);
        assert!(now > 101_325.0 * (1.0 - 1e-6), "{now}");
    }
    assert!(pressure(&engine) < 1.02e5, "{}", pressure(&engine));

    let trace = huge
        .replace("tb_c = 90.0", "tb_c = -20.0")
        .replace("light = 0.4, heavy = 0.6", "light = 0.001, heavy = 0.999")
        .replace("initial_level_m = 3.0", "initial_level_m = 0.07");
    let mut engine = build(&trace).unwrap();
    let light = |engine: &Engine| {
        let tank = drum(engine);
        tank.mass.value() * tank.composition.fractions()[0]
    };
    let held = light(&engine);
    open(&mut engine, "vent", 1.0);
    engine.tick().unwrap();
    let left = light(&engine);
    // Half of it, a tick's most.
    assert!((left / held - 0.5).abs() < 1e-6, "{left} of {held}");
}

/// 7. At load, each by name.
#[test]
fn what_is_refused_at_load() {
    let good = plant("newton", 0.0, "");
    for (from, to, says) in [
        ("blanket_bar = 3.5\n", "", "no blanket_bar"),
        (
            "blanket_bar = 3.5",
            "blanket_bar = 1.02",
            "its own liquid makes",
        ),
        (
            "supply = \"supply\"",
            "supply = \"nowhere\"",
            "no node has that name",
        ),
        (
            "supply = \"supply\"",
            "supply = \"flare\"",
            "it is not a `valve`",
        ),
        (
            "supply = \"supply\"",
            "supply = \"vent\"",
            "declared from a `source`",
        ),
        (
            "vent = \"vent\"",
            "vent = \"supply\"",
            "declared from the tank",
        ),
        (
            "vent = \"vent\" }",
            "vent = \"vent\", set = 1 }",
            "unknown field",
        ),
        (
            "composition = { nitrogen = 1.0 }",
            "composition = { light = 1.0 }",
            "one pure gas",
        ),
        (
            "opening = 0.0\nx_t = 0.7",
            "opening = 0.0",
            "declares no x_t",
        ),
        ("thermo = \"trouton\"", "thermo = \"constant\"", ""),
    ] {
        assert!(good.contains(from), "{from}");
        let refused = build(&good.replacen(from, to, 1)).err().unwrap_or_default();
        assert!(
            !refused.is_empty() && refused.contains(says),
            "{from} → {to}: {refused}"
        );
    }
    let to_the_sink = good.replace(
        "from = \"vent\"\nto = \"flare\"",
        "from = \"vent\"\nto = \"out\"",
    );
    build(&to_the_sink).expect("a sink takes what is vented");
    let to_a_tank = good.replace(
        "[nodes.flare]\ntype = \"atmosphere\"",
        "[nodes.flare]\ntype = \"tank\"\narea_m2 = 1.0\nheight_m = 1.0\ninitial_level_m = 0.5\ntemperature_c = 20.0\ncomposition = { heavy = 1.0 }",
    );
    assert!(build(&to_a_tank).err().unwrap().contains("no `atmosphere`"));
}

/// 7. By command: the drum's pressure is no longer a number to set; its main's is,
///    and its gas is one gas at one temperature.
#[test]
fn what_is_refused_by_command() {
    let mut engine = build(&plant("newton", 0.0, "")).unwrap();
    let (drum, main) = (node(&engine, "drum"), node(&engine, "main"));
    let refused = |engine: &mut Engine, command| engine.apply(command).unwrap_err().to_string();
    assert!(refused(
        &mut engine,
        Command::SetReservoirPressure {
            node: drum,
            pressure: Pascal(3.0e5)
        }
    )
    .contains("holds its blanket's gas"));
    assert!(refused(
        &mut engine,
        Command::SetSourceTemperature {
            node: main,
            temperature: Kelvin(350.0)
        }
    )
    .contains("supplies tank 'drum'"));
}
