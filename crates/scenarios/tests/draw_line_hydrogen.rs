//! M91.3: a catalyst bed in its hydrogen loop on a column's draw line, and
//! hydrogen in a crude slate (docs/DESIGN.md §88.3).
//!
//! The joined plant's slate is the crude's six cuts, then the cracker's gas
//! cut (`light_ends`), the loop's `hydrogen` and its cooling `water`, in that
//! order. With the three at zero the drum plant (`crude_unit_overhead`) runs
//! as shipped to the bit, every tick, on both solvers: the column's heat
//! model never sees them.
//!
//! The line plant is M91.2's (`draw_line_units.rs`): the crude unit's gas oil
//! down a line through a pump, a small furnace and a catalyst bed to a tank,
//! the bed now cracking the crude's own cuts (M91.1) in a hydrogen loop as
//! `hydrocracker_hydrogen.toml` has it (M59). The loop meets the line only in
//! the bed, sharing its temperature (§64.2's compromise), so nothing of the
//! hydrogen reaches the column.

use refinery_core::snapshot::Snapshot;
use refinery_core::Engine;
use serde_json::Value;

const CRUDE_UNIT: &str = include_str!("../../../scenarios/crude_unit.toml");
const OVERHEAD: &str = include_str!("../../../scenarios/crude_unit_overhead.toml");

/// The three members the joined plant adds to a crude slate, after its cuts.
const JOINED_MEMBERS: &str = r#"
[[components]]
name = "light_ends"
tb_c = -10.0
molar_mass_kg_per_mol = 0.050
density_kg_per_m3 = 550.0
cp_j_per_kg_k = 2300.0

[[components]]
name = "hydrogen"
phase = "gas"
tb_c = -252.87
molar_mass_kg_per_mol = 0.002016
cp_j_per_kg_k = 14300.0

[[components]]
name = "water"
tb_c = 100.0
molar_mass_kg_per_mol = 0.018015
density_kg_per_m3 = 998.0
cp_j_per_kg_k = 4180.0

"#;
const ADDED: usize = 3;
const GAS_OIL: usize = 4;
const RESIDUE: usize = 5;
const LIGHT_ENDS: usize = 6;
const HYDROGEN: usize = 7;
const WATER: usize = 8;

const CP_H2: f64 = 14_300.0;
const P_REF_PA: f64 = 155.0e5;
/// The hydrogen order, read through `black_box`: as a constant, a release
/// build turns `powf(x, 0.5)` into `sqrt(x)`, one ulp from the engine's
/// `powf` (docs/DESIGN.md §64.10).
const ORDER: f64 = 0.5;

/// `src` with the joined plant's three members appended to its slate.
fn with_joined_slate(src: &str) -> String {
    let at = src.find("[fidelity]").expect("a [fidelity] table");
    format!("{}{JOINED_MEMBERS}{}", &src[..at], &src[at..])
}

fn build(src: &str, solver: &str) -> Engine {
    let src = src.replace("flow = \"newton\"", &format!("flow = \"{solver}\""));
    let file = refinery_scenarios::load_str(&src).unwrap_or_else(|e| panic!("loads: {e}"));
    refinery_scenarios::build_engine(&file).unwrap_or_else(|e| panic!("builds: {e}"))
}

fn tick(engine: &mut Engine) -> Snapshot {
    engine
        .tick()
        .unwrap_or_else(|e| panic!("the plant must run: {e}"));
    engine.snapshot()
}

/// `shipped` and `joined` alike, leaf by leaf, to the bit: every list of
/// `joined` that is `ADDED` longer than its twin in `shipped` is cut to it,
/// the cut entries zero (a fraction) or the slate's own entries (the three
/// members' declarations).
fn same_but_the_slate(shipped: &Value, joined: &Value, path: &str) {
    match (shipped, joined) {
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(
                a.keys().collect::<Vec<_>>(),
                b.keys().collect::<Vec<_>>(),
                "{path}"
            );
            for (key, value) in a {
                same_but_the_slate(value, &b[key], &format!("{path}.{key}"));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            let b = if b.len() == a.len() + ADDED {
                for extra in &b[a.len()..] {
                    match extra {
                        Value::Number(x) => {
                            assert_eq!(x.as_f64(), Some(0.0), "{path}: an added member at zero")
                        }
                        Value::Object(member) => assert!(
                            path.ends_with(".slate") && member.contains_key("name"),
                            "{path}: only the slate lists the added members"
                        ),
                        other => panic!("{path}: an added entry {other}"),
                    }
                }
                &b[..a.len()]
            } else {
                &b[..]
            };
            assert_eq!(a.len(), b.len(), "{path}");
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                same_but_the_slate(x, y, &format!("{path}[{i}]"));
            }
        }
        // Numbers by their bits: serde_json's `==` takes −0.0 for 0.0.
        (Value::Number(a), Value::Number(b)) => assert_eq!(
            a.as_f64().map(f64::to_bits),
            b.as_f64().map(f64::to_bits),
            "{path}: {a} against {b}"
        ),
        (a, b) => assert_eq!(a, b, "{path}"),
    }
}

/// 1. The drum plant with `light_ends`, `hydrogen` and `water` at zero runs
///    as shipped to the bit, every tick: Trouton's rule on a member boiling
///    at −253 °C, and the others, never reach the column's numbers.
fn the_drum_plant_runs_unchanged_with_the_joined_slate(solver: &str) {
    let mut shipped = build(OVERHEAD, solver);
    let mut joined = build(&with_joined_slate(OVERHEAD), solver);
    for _ in 0..600 {
        let a = serde_json::to_value(tick(&mut shipped)).unwrap();
        let b = serde_json::to_value(tick(&mut joined)).unwrap();
        same_but_the_slate(&a, &b, "snapshot");
    }
}

#[test]
fn slow_the_drum_plant_runs_unchanged_with_the_joined_slate_newton() {
    the_drum_plant_runs_unchanged_with_the_joined_slate("newton");
}

#[test]
fn slow_the_drum_plant_runs_unchanged_with_the_joined_slate_simple() {
    the_drum_plant_runs_unchanged_with_the_joined_slate("simple");
}

/// The line's pipes in order from the column (M91.2's), the furnace's and
/// the bed's dormant holes splitting their outlets.
const LINE: [&str; 6] = [
    "gas_oil_draw",
    "gas_oil_discharge",
    "gas_oil_heater_outlet",
    "gas_oil_heater_outlet__downstream",
    "gas_oil_rundown",
    "gas_oil_rundown__downstream",
];
const BED_HOLE: &str = "gas_oil_rundown__leak";
const GAS_IN: &str = "reactor_gas_line__downstream";
const GAS_OUT: &str = "reactor_gas_outlet";
const GAS_HOLE: &str = "reactor_gas_outlet__leak";
/// The hydrogen loop's and its cooling water's pipes, by name prefix; every
/// other pipe of the plant is the crude unit's or its line's.
const LOOP_PIPES: [&str; 12] = [
    "suction_line",
    "discharge_line",
    "heater_inlet",
    "reactor_gas_line",
    "reactor_gas_outlet",
    "separator_inlet",
    "cw_inlet",
    "cw_outlet",
    "makeup_line",
    "makeup_inlet",
    "vent_line",
    "flare_line",
];

/// The crude unit with the joined slate, its gas oil down a line through a
/// pump, a furnace and a bed (the bed loaded at `bed_c` [°C], its heat
/// capacity `bed_mj_per_k` [MJ/K], its wall failing at `wall_c` [°C]) to a
/// tank 40 m up, the bed cracking the crude's cuts in a hydrogen loop whose
/// gas heater holds `gas_c` [°C]; the line's pump on if `pump_on`.
fn line_plant(bed_c: f64, bed_mj_per_k: f64, wall_c: f64, gas_c: f64, pump_on: bool) -> String {
    let mut src = with_joined_slate(CRUDE_UNIT)
        .replace("reactions = \"none\"", "reactions = \"hydrocracking_cuts\"");
    let before = src.clone();
    src = src
        .replace(
            "{ outlet = \"gas_oil_tank\",",
            "{ outlet = \"gas_oil_pump\",",
        )
        .replace(
            "name = \"gas_oil_draw\"\nfrom = \"column\"\nto = \"gas_oil_tank\"\nlength_m = 20.0\ndiameter_m = 0.15",
            "name = \"gas_oil_draw\"\nfrom = \"column\"\nto = \"gas_oil_pump\"\nlength_m = 20.0\n\
             diameter_m = 0.20\nelevation_change_m = -15.0",
        );
    assert_ne!(src, before);
    assert!(
        src.contains("to = \"gas_oil_pump\""),
        "the draw pipe was rewired"
    );
    assert!(src.contains("hydrocracking_cuts"), "the cracker over cuts");
    src.push_str(&format!(
        r#"
[nodes.gas_oil_pump]
type = "pump"
h0_m = 60.0
a = 2000.0
on = {pump_on}

[nodes.gas_oil_heater]
type = "furnace"
duty_mw = 0.3
coil_heat_capacity_mj_per_k = 2.0
coil_ua_kw_per_k = 100.0
coil_temperature_c = 365.0
flame_temperature_c = 1951.1
tube_failure_c = 550.0
tube_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 42.686

[nodes.gas_oil_bed]
type = "bed_reactor"
bed_heat_capacity_mj_per_k = {bed_mj_per_k}
catalyst_volume_m3 = 5.0
bed_temperature_c = {bed_c}
wall_failure_c = {wall_c}
wall_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 42.8
wall_fire_share = 0.1

[[pipes]]
name = "gas_oil_discharge"
from = "gas_oil_pump"
to = "gas_oil_heater"
length_m = 30.0
diameter_m = 0.15

[[pipes]]
name = "gas_oil_heater_outlet"
from = "gas_oil_heater"
to = "gas_oil_bed"
length_m = 10.0
diameter_m = 0.15

[[pipes]]
name = "gas_oil_rundown"
from = "gas_oil_bed"
to = "gas_oil_tank"
length_m = 100.0
diameter_m = 0.15
elevation_change_m = 40.0

[nodes.separator]
type = "vessel"
volume_m3 = 100.0
pressure_bar = 150.0
temperature_c = 50.0
composition = {{ hydrogen = 1.0 }}

[nodes.compressor]
type = "compressor"
head_kj_per_kg = 120.0
head_curve_kj_per_kg_s2_per_m6 = 100.0
polytropic_efficiency = 0.75

[nodes.loop_valve]
type = "valve"
kv = 20.0
opening = 1.0
x_t = 0.7

[nodes.gas_heater]
type = "furnace"
duty_mw = 8.0
coil_heat_capacity_mj_per_k = 5.0
coil_ua_kw_per_k = 200.0
coil_temperature_c = 375.0
flame_temperature_c = 1951.1
tube_failure_c = 650.0
tube_rupture_area_cm2 = 1.0
fluid_heating_value_mj_per_kg = 119.96

[nodes.pass]
type = "bed_hydrogen"
bed = "gas_oil_bed"
hydrogen_order = {ORDER}
hydrogen_reference_bar = 155.0
fluid_heating_value_mj_per_kg = 119.96
hydrogen_uptake_kg_per_kg = {{ kerosene = 0.020, diesel = 0.020, light_naphtha = 0.035, heavy_naphtha = 0.035, light_ends = 0.070 }}

[nodes.gas_cooler]
type = "heat_exchanger"

[nodes.cw_side]
type = "heat_exchanger"

[nodes.cw_supply]
type = "source"
pressure_bar = 5.0
temperature_c = 30.0
composition = {{ water = 1.0 }}

[nodes.cw_return]
type = "sink"
pressure_bar = 2.0
temperature_c = 30.0
composition = {{ water = 1.0 }}

[[exchangers]]
side_a = "gas_cooler"
side_b = "cw_side"
effectiveness = 0.9

[nodes.makeup]
type = "source"
pressure_bar = 170.0
temperature_c = 40.0
composition = {{ hydrogen = 1.0 }}

[nodes.makeup_valve]
type = "valve"
kv = 5.0
opening = 0.0
x_t = 0.7

[nodes.vent_valve]
type = "valve"
kv = 10.0
opening = 0.0
x_t = 0.7

[nodes.h2_flare]
type = "sink"
pressure_bar = 2.0
temperature_c = 40.0
composition = {{ hydrogen = 1.0 }}

[[pipes]]
name = "suction_line"
from = "separator"
to = "compressor"
length_m = 20.0
diameter_m = 0.2

[[pipes]]
name = "discharge_line"
from = "compressor"
to = "loop_valve"
length_m = 20.0
diameter_m = 0.2

[[pipes]]
name = "heater_inlet"
from = "loop_valve"
to = "gas_heater"
length_m = 10.0
diameter_m = 0.2

[[pipes]]
name = "reactor_gas_line"
from = "gas_heater"
to = "pass"
length_m = 20.0
diameter_m = 0.2

[[pipes]]
name = "reactor_gas_outlet"
from = "pass"
to = "gas_cooler"
length_m = 20.0
diameter_m = 0.2

[[pipes]]
name = "separator_inlet"
from = "gas_cooler"
to = "separator"
length_m = 20.0
diameter_m = 0.2

[[pipes]]
name = "cw_inlet"
from = "cw_supply"
to = "cw_side"
length_m = 30.0
diameter_m = 0.1

[[pipes]]
name = "cw_outlet"
from = "cw_side"
to = "cw_return"
length_m = 30.0
diameter_m = 0.15

[[pipes]]
name = "makeup_line"
from = "makeup"
to = "makeup_valve"
length_m = 20.0
diameter_m = 0.05

[[pipes]]
name = "makeup_inlet"
from = "makeup_valve"
to = "separator"
length_m = 10.0
diameter_m = 0.05

[[pipes]]
name = "vent_line"
from = "separator"
to = "vent_valve"
length_m = 10.0
diameter_m = 0.1

[[pipes]]
name = "flare_line"
from = "vent_valve"
to = "h2_flare"
length_m = 30.0
diameter_m = 0.15

[[controls]]
name = "separator_pressure"
measurement = {{ node = "separator", variable = "pressure" }}
actuator = "makeup_valve"
algorithm = "pi"
mode = "auto"
action = "reverse"
setpoint_bar = 150.0
gain_per_bar = 0.2
integral_time_s = 30.0
initial_output = 0.0

[[controls]]
name = "gas_heater_outlet"
measurement = {{ node = "gas_heater", variable = "temperature" }}
actuator = "gas_heater"
algorithm = "pi"
mode = "auto"
action = "reverse"
setpoint_c = {gas_c}
gain_per_k = 0.02
integral_time_s = 60.0
initial_output = 0.5
max_duty_mw = 16.0

[hydrocracking_cuts]
feed = ["gas_oil"]
distillate = {{ kerosene = 0.4, diesel = 0.6 }}
naphtha = {{ light_naphtha = 0.4, heavy_naphtha = 0.6 }}
gas = {{ light_ends = 1.0 }}
"#
    ));
    src
}

/// The calm line plant: the bed loaded at 380 °C, 10 MJ/K, its wall at
/// 550 °C, its hydrogen at 375 °C, the pump running.
fn calm() -> String {
    line_plant(380.0, 10.0, 550.0, 375.0, true)
}

fn node<'a>(s: &'a Snapshot, name: &str) -> &'a refinery_core::snapshot::NodeSnapshot {
    s.nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("a node named '{name}'"))
}

fn edge<'a>(s: &'a Snapshot, name: &str) -> &'a refinery_core::snapshot::EdgeSnapshot {
    s.edges
        .iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("a pipe named '{name}'"))
}

fn flow(s: &Snapshot, pipe: &str) -> f64 {
    edge(s, pipe).stream.mass_flow.value()
}

fn temperature(s: &Snapshot, pipe: &str) -> f64 {
    edge(s, pipe).stream.temperature.value()
}

fn fraction(s: &Snapshot, pipe: &str, member: usize) -> f64 {
    edge(s, pipe).stream.composition.fractions()[member]
}

fn tank_mass(s: &Snapshot) -> f64 {
    s.tanks
        .iter()
        .find(|(n, _)| n == "gas_oil_tank")
        .map(|(_, t)| t.mass.value())
        .expect("the gas oil tank")
}

/// The bed's hydrogen, checked on this tick's snapshot: its factor is
/// `(p/p_ref)^n` of its pass's solved pressure to the bit; its heat is its
/// own inflow's, `ṁ·cp·(T_in − T_bed)`, from THIS tick's inflow (a bed on a
/// line stepped before its pass's inflow is known would read last tick's,
/// and the gas heater's loop moves it each tick); and the oil and the
/// hydrogen leave the bed at one temperature.
fn hydrogen_checked(s: &Snapshot) {
    let bed = node(s, "gas_oil_bed");
    let pass_pressure = node(s, "pass").pressure_pa;
    assert_eq!(
        bed.hydrogen_factor.map(f64::to_bits),
        Some(
            (pass_pressure / P_REF_PA)
                .powf(std::hint::black_box(ORDER))
                .to_bits()
        ),
        "tick {}: the factor of the pass's {pass_pressure} Pa",
        s.tick
    );
    let out = bed.temperature_k;
    let hydrogen = bed.hydrogen_heat_w.expect("a bed with a pass");
    let own = flow(s, GAS_IN) * CP_H2 * (temperature(s, GAS_IN) - out);
    assert!(
        (hydrogen - own).abs() <= 1e-9 * own.abs().max(1.0),
        "tick {}: the hydrogen's heat {hydrogen} W is its own inflow's {own} W",
        s.tick
    );
    assert_eq!(
        node(s, "pass").temperature_k.to_bits(),
        out.to_bits(),
        "tick {}: the hydrogen leaves at the bed's temperature",
        s.tick
    );
    assert_eq!(
        temperature(s, "gas_oil_rundown").to_bits(),
        out.to_bits(),
        "tick {}: so does the oil",
        s.tick
    );
}

/// Nothing of the hydrogen loop is on the crude unit's side: every pipe that
/// is not the loop's (the column's, its line's, the bed's product's) carries
/// exactly no hydrogen and no water.
fn nothing_crosses(s: &Snapshot) {
    for e in &s.edges {
        if LOOP_PIPES.iter().any(|p| e.name.starts_with(p)) {
            continue;
        }
        let x = e.stream.composition.fractions();
        assert_eq!(
            (x[HYDROGEN], x[WATER]),
            (0.0, 0.0),
            "tick {}: {} carries the loop's hydrogen or water",
            s.tick,
            e.name
        );
    }
}

/// 2. The calm line bed in its loop: every line pipe carries the column's
///    draw to the bit, the hydrogen as above every tick, the bed consuming
///    exactly the pass's net inflow, nothing of the loop on the crude unit's
///    side; the gas oil cracks into lighter cuts and the residue passes.
fn a_line_bed_in_its_hydrogen_loop(solver: &str) {
    let mut engine = build(&calm(), solver);
    let mut s = tick(&mut engine);
    for _ in 0..300 {
        s = tick(&mut engine);
        let drawn = flow(&s, LINE[0]);
        for pipe in LINE {
            assert_eq!(flow(&s, pipe).to_bits(), drawn.to_bits(), "{pipe}");
        }
        assert_eq!(flow(&s, BED_HOLE), 0.0);
        hydrogen_checked(&s);
        nothing_crosses(&s);
        let bed = node(&s, "gas_oil_bed");
        let consumed = bed.hydrogen_consumed_kg_s.expect("a consuming pass");
        let net = flow(&s, GAS_IN) - flow(&s, GAS_OUT);
        assert!(
            (consumed - net).abs() <= 1e-9 * flow(&s, GAS_IN),
            "tick {}: consumed {consumed} kg/s, the pass's net inflow {net} kg/s",
            s.tick
        );
    }
    let drawn = flow(&s, LINE[0]);
    assert!(drawn > 5.0, "the column draws its gas oil: {drawn} kg/s");
    let bed = node(&s, "gas_oil_bed");
    let factor = bed.hydrogen_factor.unwrap();
    assert!(
        (0.97..1.02).contains(&factor),
        "near the design pressure: {factor}"
    );
    assert!(bed.reaction_heat_w.unwrap() > 1e5, "the bed reacts");
    assert!(bed.hydrogen_heat_w.unwrap() < 0.0, "the hydrogen cools it");
    assert!(bed.hydrogen_consumed_kg_s.unwrap() > 0.0, "and is consumed");
    let (feed, product) = ("gas_oil_heater_outlet__downstream", "gas_oil_rundown");
    assert!(
        fraction(&s, product, GAS_OIL) < fraction(&s, feed, GAS_OIL),
        "the gas oil cracks"
    );
    assert_eq!(fraction(&s, feed, LIGHT_ENDS), 0.0);
    assert!(
        fraction(&s, product, LIGHT_ENDS) > 0.0,
        "into the gas cut too"
    );
    let residue = |pipe| flow(&s, pipe) * fraction(&s, pipe, RESIDUE);
    assert!(
        (residue(product) - residue(feed)).abs() <= 1e-9 * residue(feed),
        "the residue passes uncracked"
    );
}

#[test]
fn a_line_bed_in_its_hydrogen_loop_newton() {
    a_line_bed_in_its_hydrogen_loop("newton");
}

#[test]
fn a_line_bed_in_its_hydrogen_loop_simple() {
    a_line_bed_in_its_hydrogen_loop("simple");
}

/// 3. The line's pump stopped: the column can push almost nothing up to the
///    tank (§84.2's short line), and a bed loaded at 450 °C is cooled by its
///    hydrogen toward the gas's own temperature — what lets a bed on a line
///    lose its oil and still clear (§64.7).
fn the_hydrogen_cools_a_bed_whose_line_stopped(solver: &str) {
    let mut engine = build(&line_plant(450.0, 10.0, 550.0, 375.0, false), solver);
    let mut s = tick(&mut engine);
    let start = node(&s, "gas_oil_bed").temperature_k;
    for _ in 0..300 {
        let before = node(&s, "gas_oil_bed").temperature_k;
        s = tick(&mut engine);
        hydrogen_checked(&s);
        nothing_crosses(&s);
        let now = node(&s, "gas_oil_bed").temperature_k;
        assert!(
            now < before && now > temperature(&s, GAS_IN),
            "tick {}: the bed cools toward its hydrogen: {before} → {now} K",
            s.tick
        );
    }
    assert!(
        flow(&s, LINE[0]) < 1e-2,
        "the line barely flows: {}",
        flow(&s, LINE[0])
    );
    let end = node(&s, "gas_oil_bed").temperature_k;
    assert!(start - end > 5.0, "{start} → {end} K in 30 s");
}

#[test]
fn the_hydrogen_cools_a_bed_whose_line_stopped_newton() {
    the_hydrogen_cools_a_bed_whose_line_stopped("newton");
}

#[test]
fn the_hydrogen_cools_a_bed_whose_line_stopped_simple() {
    the_hydrogen_cools_a_bed_whose_line_stopped("simple");
}

/// 4. The bed's wall fails on the line: both its holes open — the oil's on
///    the line, which leaks off it (M91.2), the tank taking exactly the rest;
///    the hydrogen's in the loop — and the fire burns each leak at its own
///    heating value (§64.7).
fn a_line_bed_wall_fails_with_both_holes(solver: &str) {
    // A light bed, its hydrogen held at 420 °C, warms past its 381 °C wall.
    let mut engine = build(&line_plant(380.0, 0.5, 381.0, 420.0, true), solver);
    let mut ticks = 0;
    while flow(&tick(&mut engine), BED_HOLE) == 0.0 {
        ticks += 1;
        assert!(ticks < 2000, "the wall fails within 200 s");
    }
    for _ in 0..50 {
        let before = tank_mass(&engine.snapshot());
        let s = tick(&mut engine);
        let (drawn, oil, gas) = (flow(&s, LINE[0]), flow(&s, BED_HOLE), flow(&s, GAS_HOLE));
        assert!(
            oil > 0.0 && oil < drawn,
            "tick {}: the oil hole leaks part: {oil} of {drawn}",
            s.tick
        );
        assert!(gas > 0.0, "tick {}: the hydrogen hole leaks: {gas}", s.tick);
        let rest = flow(&s, "gas_oil_rundown__downstream");
        assert_eq!(
            rest,
            drawn - oil,
            "tick {}: the tank takes the rest",
            s.tick
        );
        let gained = tank_mass(&s) - before;
        assert!(
            (gained - rest * 0.1).abs() <= 1e-9 * tank_mass(&s),
            "tick {}: the tank gained {gained} kg",
            s.tick
        );
        let fire = node(&s, "gas_oil_bed").wall_fire_w.unwrap();
        let expected = 42.8e6 * oil + 119.96e6 * gas;
        assert!(
            (fire - expected).abs() <= 1e-9 * expected,
            "tick {}: the fire {fire} W burns both leaks, {expected} W",
            s.tick
        );
        assert_eq!(
            fraction(&s, GAS_HOLE, HYDROGEN),
            1.0,
            "the loop's hole leaks hydrogen"
        );
        nothing_crosses(&s);
    }
}

#[test]
fn a_line_bed_wall_fails_with_both_holes_newton() {
    a_line_bed_wall_fails_with_both_holes("newton");
}

#[test]
fn a_line_bed_wall_fails_with_both_holes_simple() {
    a_line_bed_wall_fails_with_both_holes("simple");
}
