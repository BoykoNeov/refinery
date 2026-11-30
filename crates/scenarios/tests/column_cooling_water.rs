//! M89.2 — a column's condenser on its cooling water (docs/DESIGN.md §86.2;
//! plan `docs/plans/column-pressure-from-physics.md`, 1b.2): its capacity
//! from the water's inlet temperature and flow, not a fixed coolant; two
//! commands for them; the water capped at boiling, said so on the faceplate.
//!
//! The law (`condenser_rating = "one_temperature"`): the condensate at one
//! temperature, its bubble point `T_b`, against water heating along the
//! tubes — a counter-current exchanger whose hot side has no capacity rate
//! to spend, `C_r = 0` (Incropera & DeWitt, 6th ed., Table 11.3):
//! `C = min(u, 1 − f) · min(ε·C_w·(T_b − T_in), C_w·(100 °C − T_in))`,
//! `ε = 1 − e^(−UA/C_w)`, `C_w = ṁ_w·cp_w`.

use refinery_core::engine::Engine;
use refinery_core::graph::NodeKind;
use refinery_core::snapshot::{Command, CondenserOperation};
use refinery_core::units::{Kelvin, KgPerSec};

use crate::column_empty::{engine_of, holdup, reading, refused, run, state, Books};
use crate::column_pressure_control::controlled;
use crate::column_relief::SET;

/// Cooling water's heat capacity [J/(kg·K)] (DESIGN §67.13).
const CP: f64 = 4186.0;
/// The overfill plant's water inlet, its `coolant_c` [K].
const T_IN: f64 = 308.15;
/// The tests' water [kg/s]: ~1 000 kg/s, a crude unit's overhead condenser's
/// order (about 10 K rise on ~40 MW).
const WATER: f64 = 1000.0;
/// The tests' condenser margin and loop tuning (M89.1's, DESIGN §86.1).
const MARGIN: f64 = 0.25;
const GAIN: f64 = 8.0;
const INTEGRAL_S: f64 = 30.0;

/// The overfill plant, its condenser on `flow` kg/s of water, with a PI
/// pressure loop on it in `mode`.
pub(crate) fn watered(flow: f64, mode: &str) -> String {
    let src = controlled(MARGIN, GAIN, INTEGRAL_S, mode);
    let old = "coolant_c = 35.0,";
    assert!(src.contains(old), "the overfill plant's coolant");
    src.replace(
        old,
        &format!("coolant_c = 35.0, water_flow_kg_per_s = {flow},"),
    )
}

/// The same, with no pressure loop: the condenser a limit (M75).
fn watered_limit(flow: f64) -> String {
    watered(flow, "auto")
        .split("[[controls]]")
        .next()
        .unwrap()
        .to_string()
}

/// `src` with `column_pressure = "<level>"` written into its `[fidelity]`.
fn at_level(src: &str, level: &str) -> String {
    src.replacen(
        "[fidelity]",
        &format!("[fidelity]\ncolumn_pressure = \"{level}\""),
        1,
    )
}

fn condenser(engine: &Engine) -> CondenserOperation {
    reading(&engine.snapshot()).condenser.unwrap()
}

fn set_flow(engine: &mut Engine, node: &str, flow: f64) -> Result<(), String> {
    let node = engine.graph.find_node(node).unwrap();
    engine
        .apply(Command::SetCoolingWaterFlow {
            node,
            flow: KgPerSec(flow),
        })
        .map_err(|e| e.to_string())
}

fn set_inlet(engine: &mut Engine, node: &str, kelvin: f64) -> Result<(), String> {
    let node = engine.graph.find_node(node).unwrap();
    engine
        .apply(Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(kelvin),
        })
        .map_err(|e| e.to_string())
}

/// The capacity by hand at the drum's bubble point `drum` [K], `UA` [W/K],
/// the free share `share` and the water `flow` [kg/s] from `inlet` [K].
fn capacity_by_hand(ua: f64, flow: f64, inlet: f64, drum: f64, share: f64) -> f64 {
    let cw = flow * CP;
    let effective = -(-ua / cw).exp_m1() * cw * (drum - inlet);
    share * effective.min(cw * (373.15 - inlet))
}

/// **The condenser is sized on its water, and its water side closes**: on
/// the first tick `UA` solves `Q₀·(1 + margin) = ε·C_w·(T_b − T_in)`, so
/// `UA = −C_w·ln(1 − Q₀(1+m)/(C_w·ΔT))` by hand; then, at rest under its
/// loop for 30 s, every tick the capacity is the law's by hand, the heat the
/// water took is the column's condenser duty (it condenses all it is sent at
/// its set), and that heat is `ṁ_w·cp_w·(T_out − T_in)` on the published
/// outlet — the plan's reference check for 1b.2 — nothing near boiling.
#[test]
fn the_condenser_is_sized_on_its_water_and_closes_on_its_water_side() {
    let mut engine = engine_of(&watered(WATER, "auto")).unwrap();
    let declared = holdup(&engine).condenser.unwrap();
    assert_eq!(declared.water_flow, Some(KgPerSec(WATER)));
    run(&mut engine, 1);
    let first = condenser(&engine);
    let cw = WATER * CP;
    let drum = state(&engine).drum_temperature.value();
    let ua = state(&engine).condenser_ua.unwrap().value();
    let by_hand = -cw * (-first.capacity_w / (cw * (drum - T_IN))).ln_1p();
    assert!((ua / by_hand - 1.0).abs() < 1e-12, "{ua} against {by_hand}");
    println!(
        "M89_2 sized: Q0(1+m) {:.3} MW, UA {:.4} MW/K (constant sink {:.4}), T_b {:.2} °C",
        first.capacity_w / 1e6,
        ua / 1e6,
        first.capacity_w / (drum - T_IN) / 1e6,
        drum - 273.15
    );
    for tick in 1..=300 {
        let s = run(&mut engine, 1);
        let c = condenser(&engine);
        let water = c.water.unwrap();
        let share = holdup(&engine).condenser.unwrap().free_share;
        let drum = state(&engine).drum_temperature.value();
        let capacity = capacity_by_hand(ua, WATER, T_IN, drum, share);
        assert!(
            (c.capacity_w / capacity - 1.0).abs() < 1e-9,
            "tick {tick}: {} against {capacity}",
            c.capacity_w
        );
        let node = s.nodes.iter().find(|n| n.name == "column").unwrap();
        let duty = node.column_duty.unwrap().condenser_w;
        assert!(
            (water.duty_w - duty.min(c.capacity_w)).abs() <= 1e-9 * duty,
            "tick {tick}: {} against {duty}",
            water.duty_w
        );
        let water_side = cw * (water.outlet_k - T_IN);
        assert!(
            (water_side / water.duty_w - 1.0).abs() < 1e-9,
            "tick {tick}: {water_side} against {}",
            water.duty_w
        );
        assert!(!water.boiling, "tick {tick}");
        assert!((c.pressure_pa - SET).abs() <= 10.0, "tick {tick}");
    }
}

/// **Without a water flow, nothing moves**: the condenser's water is off its
/// faceplate and off the column's kind. **A great flow is the constant
/// sink**: water so plentiful it never warms condenses what M75's coolant at
/// one temperature condenses — `ε·C_w → UA` as `C_w → ∞` — the same plant
/// without the key, its inlet warmed 30 K by the command on both (past the
/// 25 % margin: 30/81.6 of the driving difference), the
/// pressure leaving its set and the two within a millionth every tick (not
/// to the bit: the law is another formula).
#[test]
fn slow_a_great_flow_is_the_constant_sink() {
    let plain_src = watered_limit(WATER).replace(" water_flow_kg_per_s = 1000,", "");
    assert!(!plain_src.contains("water_flow"));
    let mut plain = engine_of(&plain_src).unwrap();
    let mut great = engine_of(&watered_limit(1.0e9)).unwrap();
    run(&mut plain, 1);
    run(&mut great, 1);
    assert!(condenser(&plain).water.is_none());
    assert!(holdup(&plain).condenser.unwrap().water_flow.is_none());
    let json = serde_json::to_string(&plain.snapshot()).unwrap();
    assert!(!json.contains("water"), "the water on the wire");
    set_inlet(&mut plain, "column", T_IN + 30.0).unwrap();
    set_inlet(&mut great, "column", T_IN + 30.0).unwrap();
    for tick in 1..=100 {
        run(&mut plain, 1);
        run(&mut great, 1);
        let (a, b) = (condenser(&plain), condenser(&great));
        assert!(
            (a.pressure_pa / b.pressure_pa - 1.0).abs() < 1e-6,
            "tick {tick}: {} against {}",
            a.pressure_pa,
            b.pressure_pa
        );
        assert!(
            (a.capacity_w / b.capacity_w - 1.0).abs() < 1e-6,
            "tick {tick}"
        );
    }
    assert!(condenser(&plain).pressure_pa > SET + 100.0);
}

/// **A water flow is refused at load where it could not be one**: not above
/// zero, or not a number; and, on the first tick where the condenser is
/// sized, water too little to carry the design duty with its margin
/// (`Q₀(1+m) ≥ C_w·ΔT`: no area would do), or water that would boil doing
/// it (`Q₀(1+m) > C_w·(100 °C − T_in)`) — each naming its numbers.
#[test]
fn a_water_flow_is_refused_where_it_cannot_cool() {
    for wrong in ["0.0", "-5.0", "nan"] {
        let e = refused(&watered_limit(WATER).replace(
            "water_flow_kg_per_s = 1000,",
            &format!("water_flow_kg_per_s = {wrong},"),
        ));
        assert!(e.contains("water_flow_kg_per_s"), "{wrong}: {e}");
    }
    let mut engine = engine_of(&watered_limit(WATER)).unwrap();
    run(&mut engine, 1);
    let design = condenser(&engine).capacity_w;
    let drum = state(&engine).drum_temperature.value();

    let short = 0.9 * design / (CP * (drum - T_IN));
    let mut little = engine_of(&watered_limit(short)).unwrap();
    let e = little.tick().unwrap_err().to_string();
    for word in ["cannot carry", "water_flow_kg_per_s"] {
        assert!(e.contains(word), "{word}: {e}");
    }

    // Enough to carry it with a great area, but only by heating the water
    // past 100 °C on the way.
    let boiling = design / (CP * 0.5 * (373.15 - T_IN + drum - T_IN));
    let mut hot = engine_of(&watered_limit(boiling)).unwrap();
    let e = hot.tick().unwrap_err().to_string();
    for word in ["boil", "100 °C"] {
        assert!(e.contains(word), "{word}: {e}");
    }
}

/// **The two water commands act where the water is read, and only there**:
/// the flow refused off a condenser that declares none (it would change
/// nothing), not finite or below zero; the inlet refused outside liquid
/// water's (0, 100) °C; both refused on a column whose pressure is held
/// (its condenser unread, its water off its faceplate), naming the level;
/// the inlet taken by a product
/// water cooler too, its water then that.
#[test]
fn the_water_commands_act_where_the_water_is_read() {
    let plain = watered_limit(WATER).replace(" water_flow_kg_per_s = 1000,", "");
    let mut engine = engine_of(&plain).unwrap();
    let e = set_flow(&mut engine, "column", 500.0).unwrap_err();
    assert!(e.contains("water_flow_kg_per_s"), "{e}");
    set_inlet(&mut engine, "column", 300.0).unwrap();
    assert_eq!(holdup(&engine).condenser.unwrap().coolant, Kelvin(300.0));

    let mut engine = engine_of(&watered_limit(WATER)).unwrap();
    for wrong in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(set_flow(&mut engine, "column", wrong).is_err(), "{wrong}");
    }
    for wrong in [273.15, 373.15, 200.0, f64::NAN] {
        let e = set_inlet(&mut engine, "column", wrong).unwrap_err();
        assert!(e.contains("100"), "{wrong}: {e}");
    }
    set_flow(&mut engine, "column", 500.0).unwrap();
    assert_eq!(
        holdup(&engine).condenser.unwrap().water_flow,
        Some(KgPerSec(500.0))
    );

    let mut held = engine_of(&at_level(&watered_limit(WATER), "held")).unwrap();
    // The first tick's faceplate, then a stepped tick's.
    for tick in 1..=2 {
        run(&mut held, 1);
        assert!(
            condenser(&held).water.is_none(),
            "tick {tick}: a held column's water read"
        );
    }
    for e in [
        set_flow(&mut held, "column", 500.0).unwrap_err(),
        set_inlet(&mut held, "column", 300.0).unwrap_err(),
    ] {
        assert!(e.contains("held"), "{e}");
    }

    let cooler_plant = include_str!("../../../scenarios/product_cooler.toml");
    let mut cooler = engine_of(cooler_plant).unwrap();
    set_inlet(&mut cooler, "product_cooler", 290.0).unwrap();
    let node = cooler.graph.find_node("product_cooler").unwrap();
    let NodeKind::WaterCooler { water_inlet, .. } = &cooler.graph.node(node).kind else {
        panic!("a water cooler");
    };
    assert_eq!(*water_inlet, Kelvin(290.0));
}

/// **Water cut, the pressure climbs; cut far, the water is capped at
/// boiling** (the user's choice, 2026-11-30: the run goes on, said so):
/// a quarter of the water, the condenser short and the pressure rising off
/// its set (no loop: M75's limit); a twentieth, the water would leave past
/// 100 °C, so the condenser takes only what heats it to 100 °C — its
/// faceplate says `boiling`, the outlet at 100 °C exactly, the capacity the
/// cap by hand — and the run goes on, the books closed every tick; its
/// cooling then lost, nothing boils. No water
/// at all condenses nothing.
#[test]
fn slow_water_cut_the_pressure_climbs_and_boiling_is_capped() {
    for (share, capped) in [(0.25, false), (0.05, true)] {
        let mut engine = engine_of(&watered_limit(WATER)).unwrap();
        run(&mut engine, 50);
        let books = Books::of(&engine);
        set_flow(&mut engine, "column", share * WATER).unwrap();
        let mut worst = (0.0_f64, 0.0_f64);
        for tick in 1..=300 {
            let before = state(&engine);
            run(&mut engine, 1);
            let (mass, heat) = books.close(&engine, &before);
            worst = (worst.0.max(mass.abs()), worst.1.max(heat.abs()));
            let c = condenser(&engine);
            let water = c.water.unwrap();
            assert_eq!(water.boiling, capped, "{share}: tick {tick}");
            assert!(water.outlet_k <= 373.15 + 1e-9, "{share}: tick {tick}");
            if capped {
                let cap = share * WATER * CP * (373.15 - T_IN);
                assert!((c.capacity_w / cap - 1.0).abs() < 1e-12, "tick {tick}");
            }
        }
        let p = condenser(&engine).pressure_pa;
        println!(
            "M89_2 water x{share}: {p:.0} Pa after 30 s, books {:.2e} kg/s {:.2} W",
            worst.0, worst.1
        );
        assert!(p > SET + 1000.0, "{share}: {p}");
        assert!(worst.0 < 1e-8 && worst.1 < 20.0, "{share}: {worst:?}");
        if capped {
            // The water lost altogether: nothing condensed, nothing boiling.
            let node = engine.graph.find_node("column").unwrap();
            engine
                .apply(Command::SetCondenserCooling { node, on: false })
                .unwrap();
            run(&mut engine, 1);
            let c = condenser(&engine);
            assert_eq!(c.capacity_w, 0.0);
            assert!(!c.water.unwrap().boiling);
        }
    }
    let mut engine = engine_of(&watered_limit(WATER)).unwrap();
    run(&mut engine, 50);
    set_flow(&mut engine, "column", 0.0).unwrap();
    for _ in 0..5 {
        run(&mut engine, 1);
        let c = condenser(&engine);
        assert_eq!(c.capacity_w, 0.0);
        let water = c.water.unwrap();
        let inlet = holdup(&engine).condenser.unwrap().coolant.value();
        assert_eq!((water.duty_w, water.outlet_k), (0.0, inlet));
    }
}

/// **Winter water under the loop** (the roadmap's cold-end check, M89.3's
/// note, brought here with the command that makes it): the inlet put at
/// 1 °C, the coldest liquid water the command takes; the loop reads the
/// pressure's floor every tick off the set, the condensate's bubble
/// pressure at 1 °C — which must not be refused — the pressure dips below
/// its set and the loop floods tubes to bring it back.
#[test]
fn slow_winter_water_under_the_loop() {
    let mut engine = engine_of(&watered(WATER, "auto")).unwrap();
    run(&mut engine, 100);
    let rest = engine.snapshot().controls[0].output;
    set_inlet(&mut engine, "column", 274.15).unwrap();
    let mut lowest = SET;
    for _ in 1..=600 {
        run(&mut engine, 1);
        lowest = lowest.min(condenser(&engine).pressure_pa);
    }
    let u = engine.snapshot().controls[0].output;
    println!("M89_2 winter: lowest {lowest:.0} Pa, output {rest:.4} -> {u:.4}");
    assert!(lowest < SET - 100.0, "{lowest}");
    assert!(u < rest, "{u} against {rest}");
}
