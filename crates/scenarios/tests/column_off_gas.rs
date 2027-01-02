//! M95.1 — a reflux drum that lets vapour go (docs/DESIGN.md §94): the drum
//! plant (`crude_unit_overhead.toml`, untouched) on a crude that carries light
//! gas, its drum vented to its flare through a spring valve, declared inline.

use refinery_core::components::Composition;
use refinery_core::engine::Engine;
use refinery_core::snapshot::{Command, CondenserOperation, ReliefOperation, Snapshot};
use refinery_core::units::Pascal;

use crate::column_empty::{engine_of, holdup, reading, refused, run, state, Books};
use crate::product_pumps::on_solver;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_overhead.toml");
/// The vent's size [m³/h], the drum's set, the vent's set and its band [Pa].
const KV: f64 = 400.0;
const SET: f64 = 1.23e5;
const VENT_SET: f64 = 1.25e5;
const BAND: f64 = 0.10e5;
const VENT: &str = "drum_vent_flare_line";

const COMPONENT: &str = "[[components]]\nname = \"light_ends\"\ntb_c = -10.0\n\
     molar_mass_kg_per_mol = 0.050\ndensity_kg_per_m3 = 550.0\ncp_j_per_kg_k = 2300.0\n\n\
     [fidelity]";

const DEVICES: &str = r#"

[nodes.drum_vent]
type = "relief_valve"
kv = 400.0
set_pressure_bar = 1.25
accumulation_bar = 0.10
x_t = 0.7

[[pipes]]
name = "drum_vent_line"
from = "column"
to = "drum_vent"
length_m = 5.0
diameter_m = 0.15

[[pipes]]
name = "drum_vent_flare_line"
from = "drum_vent"
to = "flare"
length_m = 80.0
diameter_m = 0.2
"#;

const CRUDE: [f64; 6] = [0.08, 0.14, 0.16, 0.20, 0.14, 0.28];
const CRUDE_LINE: &str = "composition = { light_naphtha = 0.08, heavy_naphtha = 0.14, \
     kerosene = 0.16, diesel = 0.20, gas_oil = 0.14, residue = 0.28 }";

/// The crude with `light` of its mass light gas, the rest as it was.
fn crude(light: f64) -> Vec<f64> {
    let mut shares: Vec<f64> = CRUDE.iter().map(|w| w * (1.0 - light)).collect();
    shares.push(light);
    shares
}

/// The plant on a 1 % crude with no vent: its condenser sized for that crude.
fn without() -> String {
    assert_eq!(PLANT.matches(CRUDE_LINE).count(), 1);
    let c = crude(0.01);
    PLANT.replace("[fidelity]", COMPONENT).replace(
        CRUDE_LINE,
        &format!(
            "composition = {{ light_naphtha = {}, heavy_naphtha = {}, kerosene = {}, \
             diesel = {}, gas_oil = {}, residue = {}, light_ends = {} }}",
            c[0], c[1], c[2], c[3], c[4], c[5], c[6]
        ),
    )
}

/// And with its drum vented.
fn vented() -> String {
    let relief = "relief = { valve = \"column_psv\" } }";
    let src = without();
    assert_eq!(src.matches(relief).count(), 1);
    src.replace(
        relief,
        "relief = { valve = \"column_psv\" }, off_gas = { valve = \"drum_vent\" } }",
    ) + DEVICES
}

fn engine(src: &str, solver: &str) -> Engine {
    engine_of(&on_solver(src, solver)).unwrap()
}

fn condenser(s: &Snapshot) -> CondenserOperation {
    reading(s).condenser.unwrap()
}

fn drum(s: &Snapshot) -> f64 {
    condenser(s).overhead.unwrap().drum_pressure_pa
}

fn off_gas(s: &Snapshot) -> ReliefOperation {
    let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
    let operation = node.column_operation.as_ref().unwrap();
    operation.off_gas.clone().expect("the column declares it")
}

fn pipe<'a>(s: &'a Snapshot, name: &str) -> &'a refinery_core::stream::Stream {
    &s.edges.iter().find(|e| e.name == name).unwrap().stream
}

/// The crude turned to one with `light` of light gas.
fn turn(engine: &mut Engine, light: f64) {
    let node = engine.graph.find_node("crude_source").unwrap();
    engine
        .apply(Command::SetSourceComposition {
            node,
            composition: Composition::from_weights(&crude(light)).unwrap(),
        })
        .unwrap();
}

/// **Refused where it is no drum's vent**, each by name.
#[test]
fn a_drum_vent_is_refused_where_it_is_none() {
    let src = vented() + "\n[nodes.outside]\ntype = \"atmosphere\"\n";
    let says = |from: &str, to: &str, words: &[&str]| {
        assert!(src.contains(from), "{from}");
        let e = refused(&src.replace(from, to));
        for word in words.iter().chain(&["off_gas.valve", "§94"]) {
            assert!(e.contains(word), "{word}: {e}");
        }
    };
    let named = "off_gas = { valve = \"drum_vent\" }";
    let naming = |valve: &str| format!("off_gas = {{ valve = \"{valve}\" }}");
    says(named, &naming("nowhere"), &["'nowhere'", "no node"]);
    says(named, &naming("feed_valve"), &["not a `relief_valve`"]);
    says(
        named,
        &naming("column_psv"),
        &["the column's relief valve already"],
    );
    says(
        named,
        &format!("{named}, make_up_gas = {{ supply = \"x\", vent = \"drum_vent\" }}"),
        &["make_up_gas too", "C46"],
    );
    let vent = "accumulation_bar = 0.10\nx_t = 0.7";
    says(vent, "accumulation_bar = 0.10", &["no x_t"]);
    says(
        vent,
        &format!("{vent}\nblowdown_bar = 0.05"),
        &["blowdown_bar"],
    );
    let set = "set_pressure_bar = 1.25";
    says(
        set,
        "set_pressure_bar = 1.23",
        &["is not above the 1.23000 bar"],
    );
    says(
        set,
        "set_pressure_bar = 3.60",
        &["within its design pressure"],
    );
    says(
        "to = \"drum_vent\"\nlength_m = 5.0",
        "to = \"drum_vent\"\nlength_m = 5.0\nleak_to = \"outside\"",
        &["nothing between"],
    );
    says(
        "from = \"drum_vent\"\nto = \"flare\"",
        "from = \"drum_vent\"\nto = \"residue_tank\"",
        &["a flare is a `sink`"],
    );
}

/// **At rest it is shut and nothing is moved**: the plant the one without it,
/// to the network's rounding (two more nodes, as a relief's, §80.6).
#[test]
fn at_rest_the_vent_is_shut() {
    let mut with = engine(&vented(), "newton");
    let mut bare = engine(&without(), "newton");
    let (a, b) = (run(&mut with, 100), run(&mut bare, 100));
    let gas = off_gas(&a);
    assert_eq!((gas.opening, gas.flow_kg_s, gas.heat_w), (0.0, 0.0, 0.0));
    let node = b.nodes.iter().find(|n| n.name == "column").unwrap();
    assert!(node.column_operation.as_ref().unwrap().off_gas.is_none());
    for e in &b.edges {
        let (x, y) = (
            e.stream.mass_flow.value(),
            pipe(&a, &e.name).mass_flow.value(),
        );
        assert!((x - y).abs() < 1e-6 * x.abs() + 1e-9, "{}: {x} {y}", e.name);
    }
    assert!((drum(&a) - drum(&b)).abs() < 0.2);
    for name in ["drum_vent_line", VENT] {
        assert_eq!(pipe(&a, name).mass_flow.value(), 0.0, "{name}");
        assert!(pipe(&a, name).latent.is_none());
    }
    let valve = a.nodes.iter().find(|n| n.name == "drum_vent").unwrap();
    assert!((valve.pressure_pa - drum(&a)).abs() < 1.0);
    assert!(valve.cavitation.is_none());
}

/// A cut's molar mass [kg/mol], boiling point [K] and `cp` [J/(kg·K)], in the
/// slate's order.
const CUTS: [(f64, f64, f64); 7] = [
    (0.095, 343.15, 2200.0),
    (0.13, 423.15, 2100.0),
    (0.17, 493.15, 2050.0),
    (0.22, 573.15, 2000.0),
    (0.30, 653.15, 1950.0),
    (0.55, 833.15, 1850.0),
    (0.050, 263.15, 2300.0),
];
const R: f64 = 8.314462618;
const P_ATM: f64 = 101_325.0;

/// Trouton's entropy of vaporisation [J/(mol·K)] and a cut's K-value on it
/// (Raoult over Clausius–Clapeyron), the thermo model this plant runs.
const TROUTON: f64 = 88.0;
fn k(c: usize, t: f64, p: f64) -> f64 {
    P_ATM * (TROUTON / R * (1.0 - CUTS[c].1 / t)).exp() / p
}

/// The vapour over a liquid of mass fractions `w` at `t` [K] and `p` [Pa], by
/// hand: its mole fractions, and `Σ K·x`, 1 at the liquid's bubble point.
fn vapour_over(w: &[f64], t: f64, p: f64) -> (Vec<f64>, f64) {
    let moles: f64 = (0..7).map(|c| w[c] / CUTS[c].0).sum();
    let raw: Vec<f64> = (0..7)
        .map(|c| w[c] / CUTS[c].0 / moles * k(c, t, p))
        .collect();
    let sum: f64 = raw.iter().sum();
    (raw.iter().map(|y| y / sum).collect(), sum)
}

/// The vent's flow by hand [kg/s] (ISA-75.01, IEC 60534-2-1) on a vapour of
/// mole fractions `y` at `t` [K], the drum at `p` [Pa]: `Kv` in m³/h of water
/// at 1 bar, the spring's smoothstep over its band.
fn vent_by_hand(y: &[f64], t: f64, p: f64) -> f64 {
    let s = ((p - VENT_SET) / BAND).clamp(0.0, 1.0);
    let opening = s * s * (3.0 - 2.0 * s);
    let molar: f64 = (0..7).map(|c| y[c] * CUTS[c].0).sum();
    let cp: f64 = (0..7).map(|c| y[c] * CUTS[c].0 * CUTS[c].2).sum();
    let choke = cp / (cp - R) / 1.4 * 0.7;
    let x = ((p - P_ATM) / p).clamp(0.0, choke);
    let rho = p * molar / (R * t);
    let q = KV * opening * (1.0 - x / (3.0 * choke)) * (x * p / 1e5 / (rho / 998.0)).sqrt();
    rho * q / 3600.0
}

/// **The vent by hand, every tick, and the books closed**, the crude turned to
/// 3 % light gas for ten minutes and back for ten: the flow the valve's law on
/// the drum's pressure of the same tick; the gas the vapour over the drum the
/// last tick left; its heat that vapour's, latent included; every component and
/// the heat closed with the flare's pipe counted. Back on its own crude the
/// vent shuts and the drum returns to its set.
fn lighter_and_back(solver: &str) {
    let mut engine = engine(&vented(), solver);
    run(&mut engine, 50);
    let books = Books::of(&engine).with_drum_vent(&engine, VENT);
    turn(&mut engine, 0.03);
    let (mut worst_mass, mut worst_heat) = (0.0_f64, 0.0_f64);
    let (mut worst_flow, mut worst_gas, mut worst_latent) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut most, mut highest) = (0.0_f64, 0.0_f64);
    const TICKS: u32 = 6000;
    for tick in 0..2 * TICKS {
        if tick == TICKS {
            turn(&mut engine, 0.01);
        }
        let before = state(&engine);
        let s = run(&mut engine, 1);
        let (mass, heat) = books.close(&engine, &before);
        worst_mass = worst_mass.max(mass.abs());
        worst_heat = worst_heat.max(heat.abs());
        let gas = off_gas(&s);
        let out = pipe(&s, VENT);
        assert_eq!(pipe(&s, "drum_vent_line").mass_flow, out.mass_flow);
        assert_eq!(out.mass_flow.value(), gas.flow_kg_s);
        let p = drum(&s);
        (most, highest) = (most.max(gas.flow_kg_s), highest.max(p));
        let t = before.drum_temperature.value();
        let w = before.drum_composition.fractions();
        let (y, sum) = vapour_over(w, t, before.drum_pressure.unwrap().value());
        // The drum's liquid stands at its bubble point.
        assert!((sum - 1.0).abs() < 1e-6, "{sum}");
        worst_flow = worst_flow.max((gas.flow_kg_s - vent_by_hand(&y, t, p)).abs());
        if gas.flow_kg_s > 0.0 {
            let molar: f64 = (0..7).map(|c| y[c] * CUTS[c].0).sum();
            for (c, got) in out.composition.fractions().iter().enumerate() {
                worst_gas = worst_gas.max((got - y[c] * CUTS[c].0 / molar).abs());
            }
            let latent: f64 = (0..7).map(|c| y[c] * TROUTON * CUTS[c].1).sum::<f64>() / molar;
            worst_latent = worst_latent.max((out.latent.unwrap().value() / latent - 1.0).abs());
            assert!((out.temperature.value() - t).abs() < 1e-9);
        }
    }
    let s = engine.snapshot();
    println!(
        "M95.1 {solver}: off-gas at most {most:.3} kg/s, the drum at most {highest:.0} Pa, back at \
         {:.0}; by hand: flow {worst_flow:.1e} kg/s, gas {worst_gas:.1e}, latent \
         {worst_latent:.1e}; books {worst_mass:.1e} kg/s, {worst_heat:.1} W",
        drum(&s)
    );
    assert!(most > 1.0, "{most}");
    assert!(highest > VENT_SET && highest < VENT_SET + BAND, "{highest}");
    assert!(worst_flow < 1e-4, "{worst_flow}");
    assert!(worst_gas < 1e-9 && worst_latent < 1e-9);
    assert!(worst_mass < 1e-8 && worst_heat < 20.0);
    assert_eq!(off_gas(&s).flow_kg_s, 0.0, "shut again");
    assert!((drum(&s) - SET).abs() < 500.0, "{}", drum(&s));
}

#[test]
fn slow_the_vent_by_hand_on_a_lighter_crude_and_back_newton() {
    lighter_and_back("newton");
}

#[test]
fn slow_the_vent_by_hand_on_a_lighter_crude_and_back_simple() {
    lighter_and_back("simple");
}

/// The condenser by hand (Kern, *Process Heat Transfer*, ch. 12, as §86.2):
/// the area [W/K] that condensing `duty` [W] needs on the vapour `z` (mole
/// fractions) at `p` [Pa], from its dew point to the drum's `t_drum` [K] in ten
/// equal steps of temperature, against the plant's 1 000 kg/s of water from
/// 35 °C, counter-current. What is still vapour at the drum gives up nothing.
fn area_by_hand(z: &[f64], t_drum: f64, p: f64, duty: f64) -> f64 {
    // Rachford–Rice: the vapour's share and its mole fractions.
    let split = |t: f64| {
        let ratio = |c: usize, v: f64| z[c] * (k(c, t, p) - 1.0) / (1.0 + v * (k(c, t, p) - 1.0));
        let sum = |v: f64| (0..7).map(|c| ratio(c, v)).sum::<f64>();
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..80 {
            let mid = 0.5 * (low + high);
            if sum(mid) > 0.0 {
                low = mid;
            } else {
                high = mid;
            }
        }
        let y: Vec<f64> = (0..7)
            .map(|c| k(c, t, p) * z[c] / (1.0 + low * (k(c, t, p) - 1.0)))
            .collect();
        (low, y)
    };
    let (mut low, mut high) = (t_drum, 700.0);
    for _ in 0..80 {
        let mid = 0.5 * (low + high);
        let liquid: f64 = (0..7).map(|c| z[c] / k(c, mid, p)).sum();
        (low, high) = if liquid > 1.0 {
            (mid, high)
        } else {
            (low, mid)
        };
    }
    let dew = high;
    let cp: f64 = (0..7).map(|c| z[c] * CUTS[c].0 * CUTS[c].2).sum();
    let heat = |t: f64| {
        let (v, y) = split(t);
        cp * t + v * (0..7).map(|c| y[c] * TROUTON * CUTS[c].1).sum::<f64>()
    };
    let (at_dew, at_drum) = (heat(dew), heat(t_drum));
    let water = 1000.0 * refinery_core::energy::COOLING_WATER_CP;
    let mut area = 0.0;
    let mut last: Option<(f64, f64)> = None;
    for j in 0..=10 {
        let t = dew + (t_drum - dew) * f64::from(j) / 10.0;
        let q = (at_dew - heat(t)) / (at_dew - at_drum);
        let gap = t - (308.15 + duty * (1.0 - q) / water);
        if let Some((q_before, before)) = last {
            area += duty * (q - q_before) / ((before - gap) / (before / gap).ln());
        }
        last = Some((q, gap));
    }
    area
}

/// The area the column's capacity needs by hand, all its tubes free, the area
/// it has [W/K], and the share of what reaches it that leaves as gas: the top's
/// vapour less what the relief took before it.
fn condenser_by_hand(engine: &Engine, s: &Snapshot) -> (f64, f64, f64) {
    let (st, p) = (state(engine), drum(s));
    let t = st.drum_temperature.value();
    let w = st.drum_composition.fractions();
    let molar_mass = |w: &[f64]| 1.0 / (0..7).map(|c| w[c] / CUTS[c].0).sum::<f64>();
    let (y, _) = vapour_over(w, t, p);
    // The gas the vent took stood over the drum of the tick before, its moles
    // counted on the vapour over this one's, as the engine's curve is.
    let vented = off_gas(s).flow_kg_s / (0..7).map(|c| y[c] * CUTS[c].0).sum::<f64>();
    let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
    let operation = node.column_operation.as_ref().unwrap();
    let relief = operation.relief.as_ref().unwrap();
    let relieved = relief.flow_kg_s / molar_mass(relief.composition.fractions());
    let share = vented / (operation.stage_vapour_mol_s[0] - relieved);
    let z: Vec<f64> = (0..7)
        .map(|c| (1.0 - share) * w[c] / CUTS[c].0 * molar_mass(w) + share * y[c])
        .collect();
    let face = condenser(s);
    let loop_share = holdup(engine).condenser.unwrap().free_share;
    let free = loop_share.min(1.0 - face.flooded_share);
    (
        area_by_hand(&z, t, p, face.capacity_w / free),
        st.condenser_ua.unwrap().value(),
        share,
    )
}

/// **At steady state the light gas in with the crude is the light gas out**,
/// and the drum is a partial condenser's: what the condenser condenses is the
/// column's duty, on the curve of what arrives (condensate and off-gas
/// together) stopped at the drum.
#[test]
fn slow_at_steady_state_the_drum_passes_on_what_it_is_sent() {
    let mut engine = engine(&vented(), "newton");
    run(&mut engine, 50);
    turn(&mut engine, 0.03);
    run(&mut engine, 30_000);
    let s = engine.snapshot();
    let light = |name: &str| {
        let stream = pipe(&s, name);
        stream.mass_flow.value() * stream.composition.fractions()[6]
    };
    let fed = light("transfer_line__downstream");
    let out: f64 = [
        "naphtha_draw",
        "kerosene_draw",
        "diesel_draw",
        "gas_oil_draw",
        "residue_draw",
        VENT,
    ]
    .iter()
    .map(|name| light(name))
    .sum();
    let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
    let duty = node.column_duty.unwrap().condenser_w;
    let capacity = condenser(&s).capacity_w;
    println!(
        "M95.1 steady: light gas {fed:.4} kg/s in, {out:.4} out, {:.4} of it vented in {:.3}; \
         drum {:.0} Pa {:.1} °C; duty {:.3} MW, capacity {:.3}; tray 1 flood {:.3}",
        light(VENT),
        off_gas(&s).flow_kg_s,
        drum(&s),
        state(&engine).drum_temperature.value() - 273.15,
        duty / 1e6,
        capacity / 1e6,
        node.column_operation.as_ref().unwrap().trays[0].flood_fraction,
    );
    // The condenser by hand: the area its capacity needs, all tubes free, is
    // the area it has.
    let (area, ua, share) = condenser_by_hand(&engine, &s);
    println!("M95.1 steady: {share:.4} uncondensed; {area:.0} W/K by hand of {ua:.0}");
    assert!((area / ua - 1.0).abs() < 1e-3, "{area} {ua}");
    assert!((out / fed - 1.0).abs() < 2e-3, "{fed} {out}");
    assert!((duty / capacity - 1.0).abs() < 1e-3, "{duty} {capacity}");
    assert!(light(VENT) > 0.25 * fed);
}

/// **Both vents at once**: the cooling lost on the lighter crude takes the
/// column through the drum's vent to its relief; each off its own place, both
/// into the one flare, and the books closed every tick with both counted.
#[test]
fn slow_the_relief_and_the_vent_open_together() {
    let mut engine = engine(&vented(), "newton");
    run(&mut engine, 50);
    let books = Books::of(&engine).with_drum_vent(&engine, VENT);
    turn(&mut engine, 0.03);
    let node = engine.graph.find_node("column").unwrap();
    engine
        .apply(Command::SetCondenserCooling { node, on: false })
        .unwrap();
    let (mut worst_mass, mut worst_heat) = (0.0_f64, 0.0_f64);
    let (mut together, mut most) = (0, (0.0_f64, 0.0_f64));
    for _ in 0..1200 {
        let before = state(&engine);
        let s = run(&mut engine, 1);
        let (mass, heat) = books.close(&engine, &before);
        worst_mass = worst_mass.max(mass.abs());
        worst_heat = worst_heat.max(heat.abs());
        let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
        let relief = node.column_operation.as_ref().unwrap().relief.as_ref();
        let (relief, vent) = (relief.map_or(0.0, |r| r.flow_kg_s), off_gas(&s).flow_kg_s);
        together += u32::from(relief > 0.0 && vent > 0.0);
        most = (most.0.max(relief), most.1.max(vent));
    }
    println!(
        "M95.1 cooling lost: relief at most {:.1} kg/s, drum's vent {:.1}, {together} ticks \
         together; books {worst_mass:.1e} kg/s, {worst_heat:.1} W",
        most.0, most.1
    );
    assert!(together > 100, "{together}");
    // The cooling back, the relief still open: the condenser by hand on what
    // the relief leaves it.
    engine
        .apply(Command::SetCondenserCooling { node, on: true })
        .unwrap();
    let s = run(&mut engine, 2);
    let (area, ua, share) = condenser_by_hand(&engine, &s);
    let column = s.nodes.iter().find(|n| n.name == "column").unwrap();
    let relief = column.column_operation.as_ref().unwrap().relief.as_ref();
    println!(
        "M95.1 cooling back: relief {:.1} kg/s, {share:.3} uncondensed; {area:.0} W/K by hand of \
         {ua:.0}",
        relief.unwrap().flow_kg_s
    );
    assert!(relief.unwrap().flow_kg_s > 10.0);
    assert!((area / ua - 1.0).abs() < 1e-3, "{area} {ua}");
    assert!(worst_mass < 1e-8 && worst_heat < 20.0);
}

/// **The flare's pressure reaches the vent**: raised above the drum, nothing
/// leaves however far the vent is open.
#[test]
fn slow_the_flares_pressure_reaches_the_vent() {
    let mut engine = engine(&vented(), "newton");
    run(&mut engine, 50);
    turn(&mut engine, 0.03);
    let open = off_gas(&run(&mut engine, 4000));
    assert!(open.flow_kg_s > 0.5, "{}", open.flow_kg_s);
    let node = engine.graph.find_node("flare").unwrap();
    engine
        .apply(Command::SetReservoirPressure {
            node,
            pressure: Pascal(1.6e5),
        })
        .unwrap();
    let shut = off_gas(&run(&mut engine, 10));
    assert!(shut.opening > 0.0);
    assert_eq!(shut.flow_kg_s, 0.0);
}

/// **The crude turned lighter, the vent holds the drum**: on a condenser sized
/// for a 1 % crude, 3 % takes the drum past the vent's whole band without the
/// vent and keeps it inside with it.
#[test]
fn slow_the_vent_holds_the_drum_on_a_lighter_crude() {
    let highest = |src: &str| {
        let mut engine = engine(src, "newton");
        let rest = drum(&run(&mut engine, 100));
        assert!((rest - SET).abs() < 50.0, "{rest}");
        turn(&mut engine, 0.03);
        (0..120)
            .map(|_| drum(&run(&mut engine, 100)))
            .fold(0.0, f64::max)
    };
    let (shut, open) = std::thread::scope(|s| {
        let shut = s.spawn(|| highest(&without()));
        let open = s.spawn(|| highest(&vented()));
        (shut.join(), open.join())
    });
    let (shut, open) = (shut.unwrap(), open.unwrap());
    println!("M95.1: the drum at most {shut:.0} Pa without the vent, {open:.0} with it");
    assert!(shut > VENT_SET + 2.0 * BAND, "{shut}");
    assert!(open > VENT_SET && open < VENT_SET + BAND, "{open}");
}
