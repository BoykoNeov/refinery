//! M91.4 — the line bed's window at its new size (plan
//! `docs/plans/crude-unit-hydrocracker.md`, M91.4; the method of DESIGN
//! §62.9, with the hydrogen in the balance).
//!
//! The bed on the cracker over cuts (M91.1), fed the drum plant's
//! (`crude_unit_overhead`) gas oil down its line (M91.2) in its hydrogen loop
//! (M91.3), swept over its catalyst volume. Three parts, each printing as it
//! ends:
//!
//! - **draws**: the drum plant settled on its calm day, its crude feed halved
//!   and its furnace fired harder (outlet setpoint +10 and +20 K): the gas
//!   oil draw's flow, temperature and make-up as it leaves the column.
//! - **checks**: the joined plant (the drum plant, its gas oil down a line
//!   through a pump, a furnace and the bed in its loop, M91.3's fixture) at
//!   two sizes, a light bed: its settled bed against the balance's cool root
//!   at the engine's own inputs; then its line furnace stepped so the bed's
//!   oil comes in 1.5 K under and over the balance's edge.
//! - **table**: per size, the balance's steady bed on the calm day and in each
//!   story, the margins to the edge on the oil's preheat and on the gas
//!   heater, the conversion, the runaway pace `C/W` at the shipped bed's
//!   1.5 MJ/K per m³ of catalyst.
//!
//! The balance is the bed's steady first law with both streams (the engine's
//! `bed_with_hydrogen`, constant cp per cut, `h = cp·(T − 273.15 K)`):
//! `ṁ_o·h(y_in, T_oil) + ṁ_g·cp_H2·(T_gas − T) = ṁ_o·[h(y_out(T), T) + Δh_rxn(T, f·τ)]`.
//!
//! To run, add this file to `crates/scenarios/tests/suite.rs` as a module
//! (`#[path = "../../../tools/steptime/prototypes/m91_4/m91_4_window.rs"]
//! mod m91_4_window;`) and run, at below-normal priority,
//! `cargo test -p refinery-scenarios --test suite m91_4_window:: -- --ignored --nocapture`.

use std::thread;

use refinery_core::components::{Composition, Phase, PseudoComponent, Slate};
use refinery_core::engine::Engine;
use refinery_core::graph::{ControlledValue, LoopId};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::traits::ReactionModel;
use refinery_core::units::{JPerKgK, Kelvin, KgPerM3, KgPerMol, Seconds, Watt};
use refinery_solvers::hydrocracking::{CutRanges, HydrocrackingCuts};

const OVERHEAD: &str = include_str!("../../../../scenarios/crude_unit_overhead.toml");

const KELVIN: f64 = 273.15;
const CHARGE: f64 = 103.5692;
const FURNACE_SET_C: f64 = 355.0;
/// The shipped bed's heat capacity per m³ of catalyst (30 MJ/K on 20 m³).
const C_PER_M3: f64 = 1.5e6;
const SIZES: [f64; 10] = [2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0];
const CHECK_SIZES: [f64; 2] = [6.0, 8.0];

/// The joined slate, in the plant's order: name, Tb °C, M, density, cp.
const MEMBERS: [(&str, f64, f64, Option<f64>, f64); 9] = [
    ("light_naphtha", 70.0, 0.095, Some(680.0), 2200.0),
    ("heavy_naphtha", 150.0, 0.13, Some(750.0), 2100.0),
    ("kerosene", 220.0, 0.17, Some(800.0), 2050.0),
    ("diesel", 300.0, 0.22, Some(850.0), 2000.0),
    ("gas_oil", 380.0, 0.3, Some(900.0), 1950.0),
    ("residue", 560.0, 0.55, Some(980.0), 1850.0),
    ("light_ends", -10.0, 0.050, Some(550.0), 2300.0),
    ("hydrogen", -252.87, 0.002016, None, 14300.0),
    ("water", 100.0, 0.018015, Some(998.0), 4180.0),
];
const GAS_OIL: usize = 4;
const LIGHT_ENDS: usize = 6;
const CP_H2: f64 = 14300.0;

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

fn with_joined_slate(src: &str) -> String {
    // The working tree may hold the plant with CRLF line ends.
    let src = &src.replace("\r\n", "\n");
    let at = src.find("[fidelity]").expect("a [fidelity] table");
    format!("{}{JOINED_MEMBERS}{}", &src[..at], &src[at..])
}

fn build(src: &str) -> Engine {
    let file = refinery_scenarios::load_str(src).unwrap_or_else(|e| panic!("loads: {e}"));
    refinery_scenarios::build_engine(&file).unwrap_or_else(|e| panic!("builds: {e}"))
}

fn run(engine: &mut Engine, ticks: u32) -> Result<Snapshot, String> {
    for _ in 0..ticks {
        engine.tick().map_err(|e| e.to_string())?;
    }
    Ok(engine.snapshot())
}

fn node<'a>(s: &'a Snapshot, name: &str) -> &'a refinery_core::snapshot::NodeSnapshot {
    s.nodes.iter().find(|n| n.name == name).unwrap_or_else(|| panic!("node {name}"))
}

fn edge<'a>(s: &'a Snapshot, name: &str) -> &'a refinery_core::snapshot::EdgeSnapshot {
    s.edges.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("pipe {name}"))
}

fn loop_id(s: &Snapshot, name: &str) -> LoopId {
    s.controls.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("loop {name}")).id
}

/// A gas oil draw as it leaves the column: flow [kg/s], temperature [K],
/// make-up (mass fractions over the joined slate).
#[derive(Clone, Debug)]
struct Draw {
    flow: f64,
    temperature: f64,
    y: Vec<f64>,
}

fn draw_of(s: &Snapshot, pipe: &str) -> Draw {
    let e = edge(s, pipe);
    Draw {
        flow: e.stream.mass_flow.value(),
        temperature: e.stream.temperature.value(),
        y: e.stream.composition.fractions().to_vec(),
    }
}

fn print_draw(label: &str, minute: f64, d: &Draw) {
    println!(
        "DRAW {label:<14} t={minute:5.1} min  {:7.3} kg/s  {:7.2} °C  y = [{}]",
        d.flow,
        d.temperature - KELVIN,
        d.y.iter().map(|x| format!("{x:.4}")).collect::<Vec<_>>().join(", ")
    );
}

/// The drum plant with the joined slate, settled 10 minutes, then `story`
/// applied and run `after` ticks, printing the draw every 2.5 minutes.
fn draws(story: &str, after: u32) -> Result<Draw, String> {
    let mut engine = build(&with_joined_slate(OVERHEAD));
    let s = run(&mut engine, 6000)?;
    print_draw(story, 10.0, &draw_of(&s, "gas_oil_draw"));
    if story == "calm" {
        return Ok(draw_of(&s, "gas_oil_draw"));
    }
    let command = match story {
        "feed_halved" => Command::SetSetpoint {
            loop_id: loop_id(&s, "charge_flow"),
            value: ControlledValue::Flow {
                kg_per_s: refinery_core::units::KgPerSec(CHARGE / 2.0),
            },
        },
        "furnace_+10" | "furnace_+20" => {
            let up = if story == "furnace_+10" { 10.0 } else { 20.0 };
            Command::SetSetpoint {
                loop_id: loop_id(&s, "outlet_temperature"),
                value: ControlledValue::Temperature {
                    k: Kelvin(FURNACE_SET_C + up + KELVIN),
                },
            }
        }
        other => panic!("story {other}"),
    };
    engine.apply(command).map_err(|e| e.to_string())?;
    let mut last = draw_of(&s, "gas_oil_draw");
    for k in 1..=(after / 1500) {
        let s = run(&mut engine, 1500)?;
        last = draw_of(&s, "gas_oil_draw");
        print_draw(story, 10.0 + 2.5 * f64::from(k), &last);
    }
    Ok(last)
}

// ---------------------------------------------------------------------------
// The balance.

struct Balance {
    slate: Slate,
    model: HydrocrackingCuts,
    cp: Vec<f64>,
}

impl Balance {
    fn new() -> Self {
        let slate = Slate::new(
            MEMBERS
                .iter()
                .map(|&(name, tb_c, m, rho, cp)| PseudoComponent {
                    name: name.into(),
                    tb: Kelvin(tb_c + KELVIN),
                    molar_mass: KgPerMol(m),
                    density: rho.map(KgPerM3),
                    phase: if rho.is_some() { Phase::Liquid } else { Phase::Gas },
                    cp: JPerKgK(cp),
                    cp_shape: None,
                    dh_vap: None,
                    cp_vapour: None,
                    free_water: false,
                })
                .collect(),
        )
        .expect("slate");
        let cuts = CutRanges {
            feed: vec!["gas_oil".into()],
            distillate: vec![("kerosene".into(), 0.4), ("diesel".into(), 0.6)],
            naphtha: vec![("light_naphtha".into(), 0.4), ("heavy_naphtha".into(), 0.6)],
            gas: vec![("light_ends".into(), 1.0)],
        };
        let model = HydrocrackingCuts::song_2017(&slate, &cuts).expect("model");
        let cp = MEMBERS.iter().map(|m| m.4).collect();
        Self { slate, model, cp }
    }

    fn cp_of(&self, y: &[f64]) -> f64 {
        y.iter().zip(&self.cp).map(|(f, c)| f * c).sum()
    }

    fn density(&self, y: &[f64]) -> f64 {
        Composition::from_weights(y).unwrap().mixture_density(&self.slate).value()
    }

    /// The products and the heat of reaction [J/kg] at bed `t` over `space`.
    fn react(&self, y: &[f64], t: f64, space: f64) -> (Vec<f64>, f64) {
        let r = self
            .model
            .react(&Composition::from_weights(y).unwrap(), Kelvin(t), Seconds(space), &self.slate)
            .expect("react");
        (r.products.fractions().to_vec(), r.dh_rxn.value())
    }
}

/// What the bed sees: the oil's flow [kg/s], make-up, inlet [K]; the
/// hydrogen's flow [kg/s] and inlet [K]; the factor; the residence time [s].
#[derive(Clone, Debug)]
struct Inputs {
    m_oil: f64,
    y: Vec<f64>,
    t_oil: f64,
    m_gas: f64,
    t_gas: f64,
    factor: f64,
    tau: f64,
}

/// Where the cool branch ends, on one knob: the hottest inlet with a cool
/// steady bed [K], and the bed's temperature there [K]; `None` if the knob's
/// steady curve still climbs 150 K over the start (no edge in reach).
type Edge = Option<(f64, f64)>;

struct Answer {
    cool: Option<f64>,
    hot: Option<f64>,
    edge_oil: Edge,
    edge_gas: Edge,
    gas_oil_left: f64,
    light_ends: f64,
    reaction_w: f64,
}

impl Balance {
    /// The oil inlet [K] at which bed `t` is steady.
    fn oil_for(&self, i: &Inputs, t: f64) -> f64 {
        let (out, dh) = self.react(&i.y, t, i.factor * i.tau);
        let cp_in = self.cp_of(&i.y);
        KELVIN
            + (i.m_oil * (self.cp_of(&out) * (t - KELVIN) + dh) + i.m_gas * CP_H2 * (t - i.t_gas))
                / (i.m_oil * cp_in)
    }

    /// The hydrogen inlet [K] at which bed `t` is steady.
    fn gas_for(&self, i: &Inputs, t: f64) -> f64 {
        let (out, dh) = self.react(&i.y, t, i.factor * i.tau);
        let oil_in = i.m_oil * self.cp_of(&i.y) * (i.t_oil - KELVIN);
        let oil_out = i.m_oil * (self.cp_of(&out) * (t - KELVIN) + dh);
        t - (oil_in - oil_out) / (i.m_gas * CP_H2)
    }

    fn first_max(&self, start: f64, f: impl Fn(f64) -> f64) -> Edge {
        let step = 0.01;
        let mut t = start;
        let mut best = f(t);
        while t < start + 150.0 {
            let next = f(t + step);
            if next < best {
                // Refine on a finer step around the peak.
                let (mut tt, mut bb) = (t - step, f(t - step));
                let mut u = t - step;
                while u < t + step {
                    let v = f(u);
                    if v > bb {
                        (tt, bb) = (u, v);
                    }
                    u += 1e-3;
                }
                return Some((bb, tt));
            }
            best = next;
            t += step;
        }
        None
    }

    fn root(&self, i: &Inputs, lo: f64, hi: f64) -> Option<f64> {
        let g = |t: f64| self.oil_for(i, t) - i.t_oil;
        let step = 0.05;
        let mut t = lo;
        let mut gt = g(t);
        while t < hi {
            let gn = g(t + step);
            if gt <= 0.0 && gn > 0.0 {
                let (mut a, mut b) = (t, t + step);
                for _ in 0..60 {
                    let m = 0.5 * (a + b);
                    if g(m) <= 0.0 {
                        a = m;
                    } else {
                        b = m;
                    }
                }
                return Some(0.5 * (a + b));
            }
            if gt > 0.0 && gn <= 0.0 {
                // past a local maximum of oil_for: the cool branch ended.
                return None;
            }
            (t, gt) = (t + step, gn);
        }
        None
    }

    fn answer(&self, i: &Inputs) -> Answer {
        let start = i.t_oil.min(i.t_gas) - 2.0;
        let edge_oil = self.first_max(start, |t| self.oil_for(i, t));
        let edge_gas = self.first_max(start, |t| self.gas_for(i, t));
        let cool_top = edge_oil.map_or(start + 150.0, |(_, at)| at);
        let cool = self.root(i, start, cool_top + 0.01);
        let hot = if cool.is_none() { self.root(i, cool_top + 1.0, 1300.0) } else { None };
        let at = cool.or(hot).unwrap_or(i.t_oil);
        let (out, dh) = self.react(&i.y, at, i.factor * i.tau);
        Answer {
            cool,
            hot,
            edge_oil,
            edge_gas,
            gas_oil_left: out[GAS_OIL] / i.y[GAS_OIL],
            light_ends: out[LIGHT_ENDS],
            reaction_w: -i.m_oil * dh,
        }
    }
}

// ---------------------------------------------------------------------------
// The joined plant (M91.3's line plant, on the drum plant).

fn joined_plant(volume: f64, bed_c: f64, bed_mj_per_k: f64) -> String {
    let mut src = with_joined_slate(OVERHEAD)
        .replace("reactions = \"none\"", "reactions = \"hydrocracking_cuts\"");
    let before = src.clone();
    src = src
        .replace("{ outlet = \"gas_oil_tank\",", "{ outlet = \"gas_oil_pump\",")
        .replace(
            "name = \"gas_oil_draw\"\nfrom = \"column\"\nto = \"gas_oil_tank\"\nlength_m = 20.0\ndiameter_m = 0.15",
            "name = \"gas_oil_draw\"\nfrom = \"column\"\nto = \"gas_oil_pump\"\nlength_m = 20.0\n\
             diameter_m = 0.20\nelevation_change_m = -15.0",
        );
    assert_ne!(src, before);
    assert!(src.contains("to = \"gas_oil_pump\""));
    src.push_str(&format!(
        r#"
[nodes.gas_oil_pump]
type = "pump"
h0_m = 60.0
a = 2000.0
on = true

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
catalyst_volume_m3 = {volume}
bed_temperature_c = {bed_c}
wall_failure_c = 3000.0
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
hydrogen_order = 0.5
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
setpoint_c = 375.0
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

const OIL_IN: &str = "gas_oil_heater_outlet__downstream";
const GAS_IN: &str = "reactor_gas_line__downstream";

fn inputs_of(s: &Snapshot) -> Inputs {
    let bed = node(s, "gas_oil_bed");
    let oil = edge(s, OIL_IN);
    let gas = edge(s, GAS_IN);
    Inputs {
        m_oil: oil.stream.mass_flow.value(),
        y: oil.stream.composition.fractions().to_vec(),
        t_oil: oil.stream.temperature.value(),
        m_gas: gas.stream.mass_flow.value(),
        t_gas: gas.stream.temperature.value(),
        factor: bed.hydrogen_factor.expect("a pass"),
        tau: bed.residence_time_s.expect("a flowing bed"),
    }
}

fn bed_t(s: &Snapshot) -> f64 {
    node(s, "gas_oil_bed").temperature_k
}

/// Steer the line furnace until the bed's oil comes in at `target` [K]:
/// a 0.1 MW step for the slope, then secant steps, each run 3 minutes (the
/// coil's lag), approached from below (`target − 3 K` first), so a light
/// bed is never carried past the edge on the way.
fn steer(engine: &mut Engine, s: Snapshot, target: f64) -> Result<(Snapshot, f64), String> {
    let heater = node(&s, "gas_oil_heater").id;
    let set = |engine: &mut Engine, duty: f64| {
        engine
            .apply(Command::SetFurnaceDuty { node: heater, duty: Watt(duty.max(0.0)) })
            .map_err(|e| e.to_string())
    };
    let (mut duty, mut t) = (0.3e6, inputs_of(&s).t_oil);
    let mut s = s;
    let mut slope = {
        set(engine, duty + 0.1e6)?;
        s = run(engine, 1800)?;
        let t1 = inputs_of(&s).t_oil;
        let slope = (t1 - t) / 0.1e6;
        (duty, t) = (duty + 0.1e6, t1);
        slope
    };
    for aim in [target - 3.0, target - 1.0, target, target, target] {
        let next = (duty + (aim - t) / slope).max(0.0);
        set(engine, next)?;
        s = run(engine, 1800)?;
        let t1 = inputs_of(&s).t_oil;
        if (next - duty).abs() > 2e3 {
            slope = (t1 - t) / (next - duty);
        }
        (duty, t) = (next, t1);
    }
    Ok((s, duty))
}

fn c_of(t: Option<f64>) -> String {
    t.map_or("none".into(), |t| format!("{:.2} °C", t - KELVIN))
}

/// The calm joined plant at `volume`, a light bed (0.5 MJ/K), settled 6
/// minutes: its bed against the balance's cool root at the same tick's
/// inputs.
fn check_calm(volume: f64) -> Result<String, String> {
    let balance = Balance::new();
    let mut engine = build(&joined_plant(volume, 380.0, 0.5));
    let s = run(&mut engine, 3600)?;
    let i = inputs_of(&s);
    let a = balance.answer(&i);
    Ok(format!(
        "CHECK V={volume:4.1} calm: engine bed {:.3} °C, the balance's cool root {} at the same \
         tick's inputs (oil in {:.2} °C at {:.3} kg/s, H2 {:.3} kg/s at {:.2} °C, f {:.4}, τ \
         {:.1} s); the balance's edge on the oil {}",
        bed_t(&s) - KELVIN,
        c_of(a.cool),
        i.t_oil - KELVIN,
        i.m_oil,
        i.m_gas,
        i.t_gas - KELVIN,
        i.factor,
        i.tau,
        a.edge_oil.map_or("none".into(), |(e, at)| format!(
            "{:.2} °C (bed {:.2})",
            e - KELVIN,
            at - KELVIN
        )),
    ))
}

/// The light bed at `volume` with its oil steered to the balance's edge
/// plus `offset` [K], then watched 10 minutes.
fn check_edge(volume: f64, offset: f64) -> Result<String, String> {
    let balance = Balance::new();
    let mut engine = build(&joined_plant(volume, 380.0, 0.5));
    let s = run(&mut engine, 2400)?;
    let Some((edge, _)) = balance.answer(&inputs_of(&s)).edge_oil else {
        return Ok(format!("CHECK V={volume} no edge within reach"));
    };
    let (mut s, duty) = steer(&mut engine, s, edge + offset)?;
    let i0 = inputs_of(&s);
    let (edge0, edge_bed) = balance.answer(&i0).edge_oil.unwrap_or((f64::NAN, f64::NAN));
    let mut hottest = bed_t(&s);
    for _ in 0..20 {
        s = run(&mut engine, 300)?;
        hottest = hottest.max(bed_t(&s));
    }
    let i = inputs_of(&s);
    let a = balance.answer(&i);
    let edge1 = a.edge_oil.map_or(f64::NAN, |(e, _)| e);
    let verdict = if bed_t(&s) > edge_bed + 30.0 { "RAN AWAY" } else { "settled" };
    Ok(format!(
        "CHECK V={volume:4.1} edge {offset:+.1} K: duty {:.3} MW; oil in {:.2} °C when \
         steered ({:+.2} K from the balance's edge), {:.2} °C 10 min later ({:+.2} K); bed \
         {:.2} °C (hottest {:.2}), the balance's cool root {} -> {verdict}",
        duty / 1e6,
        i0.t_oil - KELVIN,
        i0.t_oil - edge0,
        i.t_oil - KELVIN,
        i.t_oil - edge1,
        bed_t(&s) - KELVIN,
        hottest - KELVIN,
        c_of(a.cool),
    ))
}

/// The real bed (1.5 MJ/K per m³) at `volume`, its oil steered to the
/// balance's edge + `aim` K: where the oil actually came in against the
/// balance's edge at those inputs, and the minutes from the last step until
/// the bed passes 450 and 550 °C (at most 40).
fn check_pace(volume: f64, aim: f64) -> Result<String, String> {
    let balance = Balance::new();
    let mut engine = build(&joined_plant(volume, 385.0, C_PER_M3 * volume / 1e6));
    let s = run(&mut engine, 6000)?;
    let Some((edge, _)) = balance.answer(&inputs_of(&s)).edge_oil else {
        return Ok(format!("PACE V={volume} no edge within reach"));
    };
    let (steered, duty) = steer(&mut engine, s, edge + aim)?;
    let i0 = inputs_of(&steered);
    let past = i0.t_oil - balance.answer(&i0).edge_oil.map_or(f64::NAN, |(e, _)| e);
    let (mut t450, mut t550) = (None, None);
    let mut last = 0.0;
    for k in 1..=2400 {
        let s = run(&mut engine, 10)?;
        last = bed_t(&s);
        let minute = f64::from(k) / 60.0;
        if t450.is_none() && last > 450.0 + KELVIN {
            t450 = Some(minute);
        }
        if last > 550.0 + KELVIN {
            t550 = Some(minute);
            break;
        }
    }
    let m = |t: Option<f64>| t.map_or("> 40".into(), |t| format!("{t:.1}"));
    Ok(format!(
        "PACE V={volume:4.1} real bed {:.1} MJ/K, aimed {aim:+.1} K, the oil in {:.2} °C = \
         {past:+.2} K past the balance's edge at its inputs (duty {:.3} MW): 450 °C after {} min, \
         550 °C after {} min (bed last {:.1} °C)",
        C_PER_M3 * volume / 1e6,
        i0.t_oil - KELVIN,
        duty / 1e6,
        m(t450),
        m(t550),
        last - KELVIN
    ))
}

/// The real bed at `volume` in the joined plant, the crude feed halved after
/// 10 minutes, the line furnace at its calm duty (fixed firing): the bed
/// every 10 minutes for 70 minutes, against the balance at the same tick.
fn check_halved(volume: f64) -> Result<String, String> {
    let balance = Balance::new();
    let mut engine = build(&joined_plant(volume, 385.0, C_PER_M3 * volume / 1e6));
    let s = run(&mut engine, 6000)?;
    engine
        .apply(Command::SetSetpoint {
            loop_id: loop_id(&s, "charge_flow"),
            value: ControlledValue::Flow {
                kg_per_s: refinery_core::units::KgPerSec(CHARGE / 2.0),
            },
        })
        .map_err(|e| e.to_string())?;
    let mut lines = vec![format!(
        "HALVED V={volume:4.1} real bed: at 10 min bed {:.2} °C",
        bed_t(&s) - KELVIN
    )];
    let mut hottest = bed_t(&s);
    for k in 1..=7 {
        let mut s = engine.snapshot();
        for _ in 0..20 {
            s = run(&mut engine, 300)?;
            hottest = hottest.max(bed_t(&s));
        }
        let i = inputs_of(&s);
        let a = balance.answer(&i);
        lines.push(format!(
            "    +{:2} min: oil in {:.2} °C at {:.3} kg/s, gas oil {:.3}, residue {:.3}; bed \
             {:.2} °C (hottest so far {:.2}), the balance's cool root {}, its edge {}",
            10 * k,
            i.t_oil - KELVIN,
            i.m_oil,
            i.y[GAS_OIL],
            i.y[5],
            bed_t(&s) - KELVIN,
            hottest - KELVIN,
            c_of(a.cool),
            a.edge_oil.map_or("none".into(), |(e, _)| format!("{:+.1} K", e - i.t_oil)),
        ));
    }
    Ok(lines.join("\n"))
}

#[test]
#[ignore = "M91.4 probe, run by hand"]
fn m91_4_window() {
    let started = std::time::Instant::now();
    let only = std::env::var("ONLY").unwrap_or_default();
    let want = |part: &str| only.is_empty() || only.split(',').any(|p| p == part);

    // Draws and checks run together, one thread each.
    let mut draw_jobs = Vec::new();
    if want("draws") || want("table") {
        for story in ["calm", "feed_halved", "furnace_+10", "furnace_+20"] {
            let after = if story == "feed_halved" { 36000 } else { 15000 };
            draw_jobs.push((story, thread::spawn(move || draws(story, after))));
        }
    }
    let mut check_jobs = Vec::new();
    if want("checks") || want("table") {
        for volume in CHECK_SIZES {
            check_jobs.push(thread::spawn(move || check_calm(volume)));
            for offset in [-1.5, 1.5] {
                check_jobs.push(thread::spawn(move || check_edge(volume, offset)));
            }
            for aim in [2.0, 5.0] {
                check_jobs.push(thread::spawn(move || check_pace(volume, aim)));
            }
        }
        check_jobs.push(thread::spawn(|| check_halved(8.0)));
    }
    // The calm joined plant at 6 m³: the bed's inputs on the calm day.
    let calm_inputs = if want("table") {
        Some(thread::spawn(|| {
            let mut engine = build(&joined_plant(6.0, 380.0, 0.5));
            run(&mut engine, 3000).map(|s| (inputs_of(&s), draw_of(&s, "gas_oil_draw")))
        }))
    } else {
        None
    };
    let mut story_draws = Vec::new();
    for (story, job) in draw_jobs {
        match job.join().expect("draw thread") {
            Ok(d) => story_draws.push((story, d)),
            Err(e) => println!("DRAW {story}: REFUSED: {e}"),
        }
    }
    for job in check_jobs {
        match job.join().unwrap_or_else(|_| Err("panicked".into())) {
            Ok(line) => println!("{line}"),
            Err(e) => println!("CHECK refused: {e}"),
        }
    }
    println!("({:.1} s)", started.elapsed().as_secs_f64());
    let Some(calm_inputs) = calm_inputs else { return };
    let (calm, calm_draw) = calm_inputs.join().expect("calm thread").expect("calm runs");
    let balance = Balance::new();
    let rho_calm = balance.density(&calm.y);
    let preheat_w = calm.m_oil * balance.cp_of(&calm.y) * (calm.t_oil - calm_draw.temperature);
    println!(
        "CALM joined plant: draw {:.3} kg/s at {:.2} °C, bed oil in {:.2} °C (line furnace adds \
         {:.3} MW), H2 {:.3} kg/s at {:.2} °C, factor {:.4}, ρ {:.1} kg/m³",
        calm_draw.flow,
        calm_draw.temperature - KELVIN,
        calm.t_oil - KELVIN,
        preheat_w / 1e6,
        calm.m_gas,
        calm.t_gas - KELVIN,
        calm.factor,
        rho_calm
    );

    // The stories' bed inputs, from their draws: the hydrogen loop as calm;
    // the oil's preheat either the line furnace's calm duty (fixed firing) or
    // the calm bed inlet held (an outlet loop on the line furnace).
    let story_inputs = |volume: f64, d: &Draw, held: bool| -> Inputs {
        // Held: an outlet loop on the line furnace, which can only heat — a
        // draw hotter than the calm inlet passes with the furnace off.
        let t_oil = if held {
            calm.t_oil.max(d.temperature)
        } else {
            d.temperature + preheat_w / (d.flow * balance.cp_of(&d.y))
        };
        Inputs {
            m_oil: d.flow,
            y: d.y.clone(),
            t_oil,
            m_gas: calm.m_gas,
            t_gas: calm.t_gas,
            factor: calm.factor,
            tau: volume * balance.density(&d.y) / d.flow,
        }
    };
    let c = |t: Option<f64>| t.map_or("—".to_string(), |t| format!("{:.1}", t - KELVIN));
    for volume in SIZES {
        let w = calm.m_oil * balance.cp_of(&calm.y) + calm.m_gas * CP_H2;
        let pace_min = C_PER_M3 * volume / w / 60.0;
        let base = Inputs { tau: volume * rho_calm / calm.m_oil, ..calm.clone() };
        let a = balance.answer(&base);
        println!(
            "SIZE {volume:4.1} m³ (τ {:.0} s, C/W {:.1} min): calm bed {} °C (+{:.1} K over the \
             oil), {:.2} MW released, gas oil left {:.1} %, light ends {:.2} %; edge on the oil \
             {}, on the gas heater {}",
            base.tau,
            pace_min,
            c(a.cool.or(a.hot)),
            a.cool.or(a.hot).map_or(f64::NAN, |t| t - base.t_oil),
            a.reaction_w / 1e6,
            100.0 * a.gas_oil_left,
            100.0 * a.light_ends,
            a.edge_oil.map_or("none in reach".into(), |(e, _)| format!(
                "{:.1} °C ({:+.1} K)",
                e - KELVIN,
                e - base.t_oil
            )),
            a.edge_gas.map_or("none in reach".into(), |(e, _)| format!(
                "{:.1} °C ({:+.1} K)",
                e - KELVIN,
                e - base.t_gas
            )),
        );
        // The hydrogen flow is the M91.3 fixture's (its loop valve wide open),
        // not chosen for the plant: the same size at other flows.
        for scale in [0.5, 1.5] {
            let m_gas = calm.m_gas * scale;
            let i = Inputs { m_gas, ..base.clone() };
            let a = balance.answer(&i);
            let stories: Vec<String> = story_draws
                .iter()
                .filter(|(story, _)| *story != "calm")
                .map(|(story, d)| {
                    let mut si = story_inputs(volume, d, false);
                    si.m_gas = m_gas;
                    let mut held = story_inputs(volume, d, true);
                    held.m_gas = m_gas;
                    let v = |x: &Inputs| {
                        if balance.answer(x).cool.is_some() {
                            "settles"
                        } else {
                            "RUNS AWAY"
                        }
                    };
                    format!("{story} {}/{}", v(&si), v(&held))
                })
                .collect();
            println!(
                "    H2 x{scale} ({m_gas:.2} kg/s): calm bed {} °C, gas oil left {:.1} %, edge on \
                 the oil {}, on the gas heater {}; stories (fixed firing/held inlet): {}",
                c(a.cool.or(a.hot)),
                100.0 * a.gas_oil_left,
                a.edge_oil.map_or("none in reach".into(), |(e, _)| format!(
                    "{:+.1} K",
                    e - i.t_oil
                )),
                a.edge_gas.map_or("none in reach".into(), |(e, _)| format!(
                    "{:+.1} K",
                    e - i.t_gas
                )),
                stories.join(", ")
            );
        }
        for (story, d) in &story_draws {
            if *story == "calm" {
                continue;
            }
            for held in [false, true] {
                let i = story_inputs(volume, d, held);
                let a = balance.answer(&i);
                let verdict = if a.cool.is_some() { "settles" } else { "RUNS AWAY" };
                println!(
                    "    {story:<12} {:<12} oil in {:.1} °C, τ {:.0} s: {verdict} at {} °C \
                     (hot root {}), edge {}, gas oil left {:.1} %",
                    if held { "held inlet" } else { "fixed firing" },
                    i.t_oil - KELVIN,
                    i.tau,
                    c(a.cool),
                    c(a.hot),
                    a.edge_oil.map_or("none".into(), |(e, _)| format!("{:+.1} K", e - i.t_oil)),
                    100.0 * a.gas_oil_left,
                );
            }
        }
    }
    println!("({:.1} s)", started.elapsed().as_secs_f64());
}
