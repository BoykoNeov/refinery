//! M95.1 — a reflux drum that lets vapour go (docs/DESIGN.md §94): the drum
//! plant (`crude_unit_overhead.toml`, untouched) with M94's nitrogen and an
//! off-gas vent, declared inline.
//!
//! 1. refusals, each by name;
//! 2. at rest the vent is shut and the plant is the one without it;
//! 3. most of the cooling water lost, the vent holds the drum where the plant
//!    without it climbs to its relief: every tick the stream by hand (the
//!    valve's law, Raoult's vapour over the drum's liquid) and the books closed,
//!    the latent heat it carries counted; the water back, it shuts by itself;
//! 4. the same without any make-up gas;
//! 5. nitrogen left in the drum goes out mixed with the oil's vapour;
//! 6. the flare's pressure reaches it;
//! 7. a crude turned light in one tick, whose vapour the overhead line cannot
//!    carry at last tick's pressure (M97.1, §96), with and without the vent.

use refinery_core::components::Composition;
use refinery_core::engine::Engine;
use refinery_core::error::SimError;
use refinery_core::graph::{ControlMode, HoldupState};
use refinery_core::snapshot::{Command, OffGasOperation, Snapshot};
use refinery_core::traits::{CondenserRatingModel, CondensingSide, CoolingWater};
use refinery_core::units::{Kelvin, KgPerSec, Pascal, WattPerKelvin};

use crate::column_empty::{engine_of, holdup, refused, run, state, Books, FLARE_PIPE};
use crate::column_make_up_gas::{condenser, drum, operate, pipe, smooth, with_gas};
use crate::product_pumps::on_solver;

pub(crate) const VENT: &str = "drum_vent_flare_line";
const SET: f64 = 1.23e5;
pub(crate) const VENT_SET: f64 = 1.25e5;
const BAND: f64 = 0.10e5;
const KV: f64 = 1500.0;
const P_ATM: f64 = 101_325.0;
const R: f64 = 8.314462618;
const T_REF: f64 = 273.15;
/// Its place in the slate, the last (M94's fixture), and its molar mass.
const NITROGEN: usize = 6;
const NITROGEN_KG_PER_MOL: f64 = 0.0280134;
const T_MAIN: f64 = 298.15;
const DT: f64 = 0.1;
const WATER_CP: f64 = 4186.0;

const BOTH: &str = "make_up_gas = { supply = \"nitrogen_check\", vent = \"drum_vent\" }";
pub(crate) const OFF_GAS: &str = "off_gas = { vent = \"drum_vent\" }";
pub(crate) const SMALL: &str = "[nodes.drum_vent]\ntype = \"relief_valve\"\nkv = 100.0";

/// M94's fixture, its vent large enough for the vapour and carrying it.
pub(crate) fn with_off_gas() -> String {
    let src = with_gas();
    assert_eq!(
        (src.matches(BOTH).count(), src.matches(SMALL).count()),
        (1, 1)
    );
    src.replace(BOTH, &format!("{BOTH}, {OFF_GAS}"))
        .replace(SMALL, &SMALL.replace("100.0", "1500.0"))
}

/// The vent and its two pipes alone: no nitrogen on the plant.
pub(crate) fn off_gas_alone() -> String {
    let src = with_off_gas().replace(&format!("{BOTH}, "), "");
    let mut kept = String::new();
    for (i, table) in src.split("\n[").enumerate() {
        if [
            "nitrogen_main",
            "nitrogen_check",
            "nitrogen_line",
            "nitrogen_inlet",
        ]
        .iter()
        .any(|name| {
            table.contains(&format!("nodes.{name}]"))
                || table.contains(&format!("name = \"{name}\""))
        }) {
            continue;
        }
        if i > 0 {
            kept.push_str("\n[");
        }
        kept.push_str(table);
    }
    kept
}

pub(crate) fn engine(src: &str, solver: &str) -> Engine {
    engine_of(&on_solver(src, solver)).unwrap()
}

pub(crate) fn off_gas(s: &Snapshot) -> OffGasOperation {
    condenser(s).off_gas.expect("the column declares it")
}

/// The cooling water's flow, of its 1000 kg/s at rest.
pub(crate) fn water(engine: &mut Engine, kg_per_s: f64) {
    let node = engine.graph.find_node("column").unwrap();
    engine
        .apply(Command::SetCoolingWaterFlow {
            node,
            flow: KgPerSec(kg_per_s),
        })
        .unwrap();
}

/// **Refused where it is no vent**, each by name; and a drum has one.
#[test]
fn off_gas_is_refused_where_it_has_no_vent() {
    let src = with_off_gas();
    let says = |src: &str, from: &str, to: &str, words: &[&str]| {
        assert!(src.contains(from), "{from}");
        let e = refused(&src.replace(from, to));
        for word in words.iter().chain(&["off_gas.vent", "§94"]) {
            assert!(e.contains(word), "{word}: {e}");
        }
    };
    says(
        &src,
        OFF_GAS,
        "off_gas = { vent = \"column_psv\" }",
        &["a drum has one vent", "'drum_vent'"],
    );
    let alone = off_gas_alone();
    let named = |vent: &str| format!("off_gas = {{ vent = \"{vent}\" }}");
    says(
        &alone,
        OFF_GAS,
        &named("nowhere"),
        &["no node has that name"],
    );
    says(
        &alone,
        OFF_GAS,
        &named("flare"),
        &["not a `relief_valve`", "nor a `valve`"],
    );
    says(
        &alone,
        OFF_GAS,
        &named("column_psv"),
        &["the column's relief valve already"],
    );
    let set = "set_pressure_bar = 1.25";
    says(
        &alone,
        set,
        "set_pressure_bar = 1.23",
        &["is not above the 1.23000 bar"],
    );
    let vent = "accumulation_bar = 0.10\nx_t = 0.7";
    says(&alone, vent, "accumulation_bar = 0.10", &["no x_t"]);
}

/// **At rest it is not there**: shut, nothing in its line, and every stream the
/// one of the plant whose vent takes nitrogen alone, to the bit.
#[test]
fn at_rest_the_vent_is_shut_and_nothing_moves() {
    let mut with = engine(&with_off_gas(), "newton");
    let mut without = engine(&with_gas(), "newton");
    let (a, b) = (run(&mut with, 100), run(&mut without, 100));
    let g = off_gas(&a);
    assert_eq!((g.opening, g.vent_kg_s, g.oil_kg_s), (0.0, 0.0, 0.0));
    assert!(condenser(&b).off_gas.is_none());
    for e in &b.edges {
        assert_eq!(
            e.stream.mass_flow,
            pipe(&a, &e.name).mass_flow,
            "{}",
            e.name
        );
    }
    assert_eq!(drum(&a), drum(&b));
}

/// Raoult's vapour over the drum's liquid by hand (mole fractions), its cuts'
/// vapour pressures by Trouton's rule, `P_sat = 1 atm·exp(88/R·(1 − T_b/T))`;
/// and `Σ K·x`, 1 at the liquid's bubble point.
pub(crate) fn over_the_drum(engine: &Engine, st: &HoldupState) -> (Vec<f64>, f64) {
    let t = st.drum_temperature.value();
    let p = st.drum_pressure.unwrap().value();
    let cuts = st.drum_composition.fractions().iter().enumerate();
    let moles: Vec<f64> = cuts
        .map(|(c, w)| w / engine.slate.get(c).molar_mass.value())
        .collect();
    let total: f64 = moles.iter().sum();
    let y: Vec<f64> = moles
        .iter()
        .enumerate()
        .map(|(c, n)| {
            let boils = engine.slate.get(c).tb.value();
            n / total * P_ATM / p * (88.0 / R * (1.0 - boils / t)).exp()
        })
        .collect();
    let sum = y.iter().sum();
    (y.into_iter().map(|v| v / sum).collect(), sum)
}

/// The spring vent by hand [kg/s]: the valve's law at the opening its spring gives.
fn by_hand(engine: &Engine, y: &[f64], p1: f64, t: f64) -> f64 {
    valve_by_hand(engine, y, p1, t, smooth((p1 - VENT_SET) / BAND))
}

/// The vent's valve by hand [kg/s] (ISA-75.01, IEC 60534-2-1), `y` through it.
pub(crate) fn valve_by_hand(engine: &Engine, y: &[f64], p1: f64, t: f64, opening: f64) -> f64 {
    let cut = |c: usize| engine.slate.get(c);
    let m: f64 = (0..y.len()).map(|c| y[c] * cut(c).molar_mass.value()).sum();
    let cp: f64 = (0..y.len())
        .map(|c| y[c] * cut(c).molar_mass.value() * cut(c).cp.value())
        .sum::<f64>();
    let choke = cp / (cp - R) / 1.4 * 0.7;
    let x = ((p1 - P_ATM) / p1).clamp(0.0, choke);
    let expansion = 1.0 - x / (3.0 * choke);
    let rho = p1 * m / (R * t);
    rho * KV * opening * expansion * (x * p1 / 1e5 / (rho / 998.0)).sqrt() / 3600.0
}

/// A partial condenser's condensing side by hand: `sent` (mole fractions), of
/// which the share `left` stays vapour of composition `y` down to the drum's
/// `drum_k`, at `pressure`. Raoult on Trouton's vapour pressures, Rachford–Rice
/// by halving, `H = c_p·(T − T_drum) + β·Σ y·88·T_b`.
struct ByHand<'a> {
    engine: &'a Engine,
    sent: Vec<f64>,
    left: (f64, Vec<f64>),
    drum_k: f64,
    pressure: f64,
}

impl ByHand<'_> {
    fn k(&self, c: usize, t: f64) -> f64 {
        let boils = self.engine.slate.get(c).tb.value();
        P_ATM / self.pressure * (88.0 / R * (1.0 - boils / t)).exp()
    }

    fn heat(&self, t: f64, vapour: f64, y: &[f64]) -> f64 {
        let cut = |c: usize| self.engine.slate.get(c);
        let sum = |f: &dyn Fn(usize) -> f64| (0..y.len()).map(f).sum::<f64>();
        let cp = sum(&|c| self.sent[c] * cut(c).molar_mass.value() * cut(c).cp.value());
        cp * (t - self.drum_k) + vapour * sum(&|c| y[c] * 88.0 * cut(c).tb.value())
    }

    /// The share vaporized at `t` and that vapour.
    fn flash(&self, t: f64) -> (f64, Vec<f64>) {
        let at = |v: f64, c: usize| self.sent[c] / (1.0 + v * (self.k(c, t) - 1.0));
        let gap = |v: f64| -> f64 {
            (0..self.sent.len())
                .map(|c| at(v, c) * (self.k(c, t) - 1.0))
                .sum()
        };
        let v = halved(0.0, 1.0, |v| gap(v) > 0.0);
        (
            v,
            (0..self.sent.len())
                .map(|c| at(v, c) * self.k(c, t))
                .collect(),
        )
    }
}

/// Where `low_side` stops holding between `low` and `high`.
fn halved(mut low: f64, mut high: f64, low_side: impl Fn(f64) -> bool) -> f64 {
    for _ in 0..80 {
        let middle = 0.5 * (low + high);
        if low_side(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

impl CondensingSide for ByHand<'_> {
    fn bubble(&self) -> Result<Kelvin, SimError> {
        Ok(Kelvin(self.drum_k))
    }

    fn curve(&self, zones: usize) -> Result<Vec<(f64, Kelvin)>, SimError> {
        let wet = |t: f64| {
            (0..self.sent.len())
                .map(|c| self.sent[c] / self.k(c, t))
                .sum::<f64>()
        };
        let dew = halved(self.drum_k, self.drum_k + 200.0, |t| wet(t) > 1.0);
        let all = self.heat(dew, 1.0, &self.sent);
        let given = all - self.heat(self.drum_k, self.left.0, &self.left.1);
        Ok((0..=zones)
            .map(|j| {
                let t = dew - (dew - self.drum_k) * j as f64 / zones as f64;
                let share = match j {
                    0 => 0.0,
                    _ if j == zones => 1.0,
                    _ => {
                        let (vapour, y) = self.flash(t);
                        (all - self.heat(t, vapour, &y)) / given
                    }
                };
                (share, Kelvin(t))
            })
            .collect())
    }
}

/// What the condenser's tubes, all free, take by hand on `water` [kg/s] at 35 °C
/// with the drum as the tick left it (`after`), `off_gas` [mol/s] through its vent.
fn capacity_by_hand(engine: &Engine, s: &Snapshot, off_gas: f64, water: f64) -> f64 {
    let after = state(engine);
    let pressure = after.drum_pressure.unwrap().value();
    let drum_k = after.drum_temperature.value();
    let (y, _) = over_the_drum(engine, &after);
    let cut = |c: usize| engine.slate.get(c);
    let moles = |w: &[f64]| -> Vec<f64> {
        let n: Vec<f64> = (0..w.len())
            .map(|c| w[c] / cut(c).molar_mass.value())
            .collect();
        let total: f64 = n.iter().sum();
        n.iter().map(|n| n / total).collect()
    };
    let x = moles(after.drum_composition.fractions());
    // What arrives [mol/s]: the line's mass at the top stage's vapour.
    let (top_x, top_t) = (
        moles(after.stage_composition[0].fractions()),
        after.stage_temperature[0].value(),
    );
    let top: Vec<f64> = (0..top_x.len())
        .map(|c| top_x[c] * (88.0 / R * (1.0 - cut(c).tb.value() / top_t)).exp())
        .collect();
    let mean = (0..top.len())
        .map(|c| top[c] * cut(c).molar_mass.value())
        .sum::<f64>()
        / top.iter().sum::<f64>();
    let arriving = condenser(s).overhead.unwrap().line_flow_kg_s / mean;
    let left = off_gas / arriving;
    let side = ByHand {
        engine,
        sent: (0..x.len())
            .map(|c| (1.0 - left) * x[c] + left * y[c])
            .collect(),
        left: (left, y),
        drum_k,
        pressure,
    };
    let water = CoolingWater {
        inlet: Kelvin(35.0 + 273.15),
        capacity_rate: WattPerKelvin(water * WATER_CP),
    };
    refinery_solvers::ZonesRating::default()
        .capacity(&side, water, after.condenser_ua.unwrap())
        .unwrap()
        .value()
}

/// The column's books with the vent's pipe counted: the worst component [kg/s]
/// and the heat [W].
pub(crate) fn books(of: &Books, engine: &Engine, s: &Snapshot, before: &HoldupState) -> (f64, f64) {
    let vent = pipe(s, VENT);
    let flow = vent.mass_flow.value();
    let cp = |c: usize| engine.slate.get(c).cp.value();
    let w = vent.composition.fractions();
    let mix: f64 = (0..w.len()).map(|c| w[c] * cp(c)).sum();
    let latent = vent.latent.map_or(0.0, |l| l.value());
    // Nitrogen is the fixture's last component; on the plant without it nothing
    // is: the last is the oil's.
    // Nitrogen's own heat came in with it, at its main's temperature.
    let brought = flow * w[NITROGEN] * cp(NITROGEN) * (T_MAIN - T_REF);
    let carried = flow * (mix * (vent.temperature.value() - T_REF) + latent) - brought;
    // The nitrogen is no part of the oil's balance.
    let (component, heat) = of.close_with(engine, before, &|c| {
        if c == NITROGEN {
            0.0
        } else {
            flow * w[c]
        }
    });
    (component, heat - carried)
}

/// Four fifths of the cooling water lost for three minutes, then back.
fn water_lost(src: &str, solver: &str) {
    let mut engine = engine(src, solver);
    run(&mut engine, 20);
    let of = Books::of(&engine);
    water(&mut engine, 200.0);
    let (mut most, mut most_flow, mut reversal) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut worst_mass, mut worst_heat) = (0.0_f64, 0.0_f64);
    let (mut worst_flow, mut worst_y, mut worst_bubble) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut steps = (drum(&engine.snapshot()), 0.0_f64);
    for _ in 0..1800 {
        let before = state(&engine);
        let s = run(&mut engine, 1);
        let (mass, heat) = books(&of, &engine, &s, &before);
        worst_mass = worst_mass.max(mass.abs());
        worst_heat = worst_heat.max(heat.abs());
        let g = off_gas(&s);
        let stream = pipe(&s, VENT);
        assert_eq!(stream.mass_flow.value(), g.vent_kg_s);
        assert_eq!(pipe(&s, "drum_vent_line").mass_flow.value(), g.vent_kg_s);
        assert!(
            (g.oil_kg_s - g.vent_kg_s).abs() < 1e-12,
            "no nitrogen in it"
        );
        // The tick's stream is the drum's as the last tick left it.
        let (y, sum) = over_the_drum(&engine, &before);
        let (p, t) = (
            before.drum_pressure.unwrap().value(),
            before.drum_temperature.value(),
        );
        worst_bubble = worst_bubble.max((sum - 1.0).abs());
        worst_flow = worst_flow.max((by_hand(&engine, &y, p, t) - g.vent_kg_s).abs());
        if g.vent_kg_s > 0.0 {
            assert!((stream.temperature.value() - t).abs() < 1e-9);
            let w = stream.composition.fractions();
            let moles: Vec<f64> = (0..w.len())
                .map(|c| w[c] / engine.slate.get(c).molar_mass.value())
                .collect();
            let total: f64 = moles.iter().sum();
            for c in 0..y.len() {
                worst_y = worst_y.max((moles[c] / total - y[c]).abs());
            }
        }
        let step = drum(&s) - steps.0;
        if step * steps.1 < 0.0 {
            reversal = reversal.max(step.abs().min(steps.1.abs()));
        }
        steps = (drum(&s), step);
        most = most.max(drum(&s));
        most_flow = most_flow.max(g.vent_kg_s);
    }
    let s = engine.snapshot();
    let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
    let (duty, capacity) = (
        node.column_duty.unwrap().condenser_w,
        condenser(&s).capacity_w,
    );
    // The condenser as the partial one it is, by hand, all its tubes free.
    let vent = pipe(&s, VENT);
    let off: f64 = (0..engine.slate.len())
        .map(|c| {
            vent.mass_flow.value() * vent.composition.fractions()[c]
                / engine.slate.get(c).molar_mass.value()
        })
        .sum();
    assert_eq!(holdup(&engine).condenser.unwrap().free_share, 1.0);
    let partial = capacity_by_hand(&engine, &s, off, 200.0);
    let total = capacity_by_hand(&engine, &s, 0.0, 200.0);
    println!(
        "M95.1 {solver}: capacity by hand {:.1e} off, a total condenser's {:.2} % off",
        capacity / partial - 1.0,
        (capacity / total - 1.0) * 100.0
    );
    assert!(
        (capacity / partial - 1.0).abs() < 1e-6,
        "{capacity} {partial}"
    );
    assert!((capacity / total - 1.0).abs() > 1e-3, "{capacity} {total}");
    println!(
        "M95.1 {solver}: drum at most {most:.0} Pa, at the end {:.0}; vent at most {most_flow:.3} \
         kg/s, at the end {:.3}; duty {duty:.4e} of {capacity:.4e} W; books {worst_mass:.1e} kg/s \
         {worst_heat:.1} W; by hand: flow to {worst_flow:.1e}, y {worst_y:.1e}, bubble \
         {worst_bubble:.1e}; reversal {reversal:.2} Pa",
        drum(&s),
        off_gas(&s).vent_kg_s
    );
    assert!(most_flow > 1.0, "{most_flow}");
    assert!(most < VENT_SET + BAND + 0.01e5, "{most}");
    assert_eq!(pipe(&s, FLARE_PIPE).mass_flow.value(), 0.0, "no relief");
    assert!(
        worst_mass < 1e-8 && worst_heat < 20.0,
        "{worst_mass} {worst_heat}"
    );
    assert!(worst_flow < 1e-6, "{worst_flow}");
    assert!(
        worst_y < 1e-9 && worst_bubble < 1e-6,
        "{worst_y} {worst_bubble}"
    );
    assert!(reversal < 5.0, "the vent rings: {reversal} Pa");
    // What does not leave is condensed: the balance at rest again.
    assert!((duty / capacity - 1.0).abs() < 0.01, "{duty} {capacity}");

    water(&mut engine, 1000.0);
    let s = run(&mut engine, 3000);
    println!("M95.1 {solver}: the water back, drum {:.0} Pa", drum(&s));
    assert_eq!(off_gas(&s).vent_kg_s, 0.0, "shut by itself");
    assert!((drum(&s) - SET).abs() < 0.01e5, "{}", drum(&s));
}

#[test]
fn slow_the_vent_holds_the_drum_on_little_water_newton() {
    water_lost(&with_off_gas(), "newton");
}

#[test]
fn slow_the_vent_holds_the_drum_on_little_water_simple() {
    water_lost(&with_off_gas(), "simple");
}

/// The vent stands on a plant with no make-up gas too.
#[test]
fn slow_the_vent_alone_holds_the_drum() {
    water_lost(&off_gas_alone(), "newton");
}

/// Without it, the same fault climbs past the vent's whole band.
#[test]
fn slow_without_the_vent_the_drum_climbs() {
    let mut engine = engine(&with_gas(), "newton");
    run(&mut engine, 20);
    water(&mut engine, 200.0);
    let s = run(&mut engine, 1800);
    println!("M95.1 without: drum {:.0} Pa", drum(&s));
    assert!(drum(&s) > VENT_SET + BAND, "{}", drum(&s));
}

/// **Nitrogen left in the drum goes out with the oil's vapour** (closes C46): let
/// in on cold water, then vented as the pressure comes back. The stream holds the
/// two by their shares of the drum's space, the nitrogen's balance closes off its
/// pipes and it thins without ever being the whole stream.
#[test]
fn slow_nitrogen_leaves_mixed_with_the_oils_vapour() {
    let mut engine = engine(&with_off_gas(), "newton");
    run(&mut engine, 20);
    let of = Books::of(&engine);
    operate(&mut engine, ControlMode::Manual, 5.0);
    run(&mut engine, 4000);
    operate(&mut engine, ControlMode::Auto, 35.0);
    water(&mut engine, 500.0);
    let (mut both, mut richest, mut worst_share) = (0, 0.0_f64, 0.0_f64);
    let (mut worst_mass, mut worst_heat, mut worst_flow) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut held = Vec::new();
    for _ in 0..3000 {
        let before = state(&engine);
        let earlier = condenser(&engine.snapshot()).make_up_gas.unwrap();
        let s = run(&mut engine, 1);
        let (mass, heat) = books(&of, &engine, &s, &before);
        worst_mass = worst_mass.max(mass.abs());
        worst_heat = worst_heat.max(heat.abs());
        let gas = condenser(&s).make_up_gas.unwrap();
        let stream = pipe(&s, VENT);
        let w = *stream.composition.fractions().last().unwrap();
        let flow = stream.mass_flow.value();
        assert!(
            (gas.held_kg - earlier.held_kg - (gas.supply_kg_s - gas.vent_kg_s) * DT).abs() < 1e-12
        );
        if flow > 0.0 {
            assert!((gas.vent_kg_s - flow * w).abs() < 1e-12);
            assert!((off_gas(&s).oil_kg_s - flow * (1.0 - w)).abs() < 1e-9);
            // By hand: its mole share is the share of the space it filled.
            let moles = |c: usize| {
                stream.composition.fractions()[c] / engine.slate.get(c).molar_mass.value()
            };
            let all: f64 = (0..engine.slate.len()).map(moles).sum();
            worst_share =
                worst_share.max((w / NITROGEN_KG_PER_MOL / all - earlier.covered_share).abs());
            richest = richest.max(w);
            // And the valve passes the two mixed.
            let share = earlier.covered_share;
            let (mut y, _) = over_the_drum(&engine, &before);
            y.iter_mut().for_each(|y| *y *= 1.0 - share);
            y[NITROGEN] += share;
            let t = before.drum_temperature.value() * (1.0 - share) + T_MAIN * share;
            let p = before.drum_pressure.unwrap().value();
            worst_flow = worst_flow.max((by_hand(&engine, &y, p, t) - flow).abs());
            both += 1;
        }
        held.push(gas.held_kg);
    }
    println!(
        "M95.1 nitrogen: {:.2} kg at the return, {:.4} left, at most {richest:.3} of the stream, \
         {both} ticks; books {worst_mass:.1e} kg/s {worst_heat:.1} W; share by hand {worst_share:.1e}",
        held[0],
        held[held.len() - 1]
    );
    assert!(both > 100, "{both}");
    assert!(richest > 0.02 && richest < 0.9, "{richest}");
    assert!(held[held.len() - 1] < 0.5 * held[0]);
    assert!(worst_share < 1e-9, "{worst_share}");
    assert!(worst_flow < 1e-6, "{worst_flow}");
    assert!(
        worst_mass < 1e-8 && worst_heat < 20.0,
        "{worst_mass} {worst_heat}"
    );
}

/// **The flare's pressure reaches the vent's own copy** of it.
#[test]
fn the_flares_pressure_reaches_the_vent() {
    let mut engine = engine(&off_gas_alone(), "newton");
    let node = engine.graph.find_node("flare").unwrap();
    engine
        .apply(Command::SetReservoirPressure {
            node,
            pressure: Pascal(1.1e5),
        })
        .unwrap();
    let vent = holdup(&engine).condenser.unwrap().off_gas.unwrap();
    assert_eq!(vent.flare_pressure.value(), 1.1e5);
}

/// **A crude turned light in one tick runs** (M97.1, docs/DESIGN.md §96): half
/// of it light naphtha in place of 8 %, so much more vapour within the tick that
/// at last tick's top the overhead line would drop more than the top has, which
/// refused the tick. The top rises instead, by about a hundredth of a bar a tick
/// and no more, the line's drop its friction at the pressure the tick settles
/// at, and the books close on every tick.
fn light_at_once(src: &str, solver: &str) {
    const NAPHTHA: f64 = 0.5;
    let mut engine = engine(src, solver);
    let vented = src.contains(OFF_GAS);
    let rest = run(&mut engine, 20);
    let of = Books::of(&engine);
    let node = engine.graph.find_node("crude_source").unwrap();
    let others = (1.0 - NAPHTHA) / 0.92;
    let mut crude = vec![NAPHTHA];
    crude.extend([0.14, 0.16, 0.20, 0.14, 0.28].map(|w| w * others));
    crude.resize(engine.slate.len(), 0.0);
    let composition = Composition::from_weights(&crude).unwrap();
    engine
        .apply(Command::SetSourceComposition { node, composition })
        .unwrap();
    let top = |s: &Snapshot| {
        let line = condenser(s).overhead.unwrap();
        line.drum_pressure_pa + line.drop_pa
    };
    let mut last = top(&rest);
    let start = last;
    let (mut most, mut worst_mass, mut worst_heat) = (0.0_f64, 0.0_f64, 0.0_f64);
    for _ in 0..100 {
        let before = state(&engine);
        let s = run(&mut engine, 1);
        let (mass, heat) = if vented {
            books(&of, &engine, &s, &before)
        } else {
            of.close(&engine, &before)
        };
        worst_mass = worst_mass.max(mass.abs());
        worst_heat = worst_heat.max(heat.abs());
        let line = condenser(&s).overhead.unwrap();
        assert!(line.drum_pressure_pa > 0.0 && line.line_flow_kg_s > 0.0);
        most = most.max((top(&s) - last).abs());
        last = top(&s);
    }
    println!(
        "M97.1 {solver}, vent {vented}: top {:.4} to {:.4} bar, at most {most:.0} Pa a tick; \
         books {worst_mass:.1e} kg/s, {worst_heat:.1e} W",
        start / 1e5,
        last / 1e5
    );
    assert!(last > start + 5.0e3, "it rises: {start} to {last}");
    assert!(most < 5.0e3, "{most} Pa in one tick");
    assert!(worst_mass < 1e-8, "{worst_mass} kg/s");
    assert!(worst_heat < 20.0, "{worst_heat} W");
}

#[test]
fn a_crude_turned_light_at_once_runs_newton() {
    light_at_once(&with_off_gas(), "newton");
}

#[test]
fn a_crude_turned_light_at_once_runs_simple() {
    light_at_once(&with_off_gas(), "simple");
}

/// The drum plant as shipped, no vent and no nitrogen: C38's refusal, met on it.
#[test]
fn a_crude_turned_light_at_once_runs_without_a_vent() {
    light_at_once(
        include_str!("../../../scenarios/crude_unit_overhead.toml"),
        "newton",
    );
}
