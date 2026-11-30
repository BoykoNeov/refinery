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
/// pressure loop on it in `mode`, rated by the one-line law (M89.2a): every
/// by-hand check of M89.2a's tests is its formula.
pub(crate) fn watered(flow: f64, mode: &str) -> String {
    zoned(flow, mode).replacen(
        "[fidelity]",
        "[fidelity]\ncondenser_rating = \"one_temperature\"",
        1,
    )
}

/// The same with the condenser's rating left to the plant: `"zones"`, the
/// highest a condenser on its water supports (M89.2b).
pub(crate) fn zoned(flow: f64, mode: &str) -> String {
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
    without_loop(&watered(flow, "auto"))
}

/// `src` without its pressure loop.
fn without_loop(src: &str) -> String {
    src.split("[[controls]]").next().unwrap().to_string()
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

/// **The condensing curve's top end is the column's top stage** (M89.2b,
/// DESIGN §86.2): a total condenser's vapour has its condensate's
/// composition, so the dew point of the drum's liquid at the column's
/// pressure is where the top stage's vapour, in equilibrium with it, starts
/// to condense — the top stage's temperature, at rest, within the drum's lag.
#[test]
fn the_dew_point_is_the_top_stages() {
    let mut engine = engine_of(&watered(WATER, "auto")).unwrap();
    run(&mut engine, 300);
    let held = state(&engine);
    let x =
        refinery_solvers::MoleFractions::from_mass(&held.drum_composition, &engine.slate).unwrap();
    // The plant's `thermo = "trouton"`.
    let thermo = refinery_solvers::TroutonThermo::new();
    let dew = refinery_solvers::dew_temperature(
        &engine.slate,
        &thermo,
        &x,
        refinery_core::units::Pascal(SET),
        "the condensate",
    )
    .unwrap()
    .value();
    let bubble = held.drum_temperature.value();
    let top = held.stage_temperature[0].value();
    println!(
        "M89_2b curve: bubble {:.2} °C, dew {:.2} °C, top stage {:.2} °C",
        bubble - 273.15,
        dew - 273.15,
        top - 273.15
    );
    assert!(dew > bubble);
    assert!((dew - top).abs() < 0.05, "dew {dew} against top {top}");
}

/// The column's condensate at rest as its condenser's condensing side, and
/// what it needs: the drum's liquid in mole fractions and its bubble point.
fn drum_side_of(engine: &Engine) -> (refinery_solvers::MoleFractions, Kelvin, f64) {
    let held = state(engine);
    let x =
        refinery_solvers::MoleFractions::from_mass(&held.drum_composition, &engine.slate).unwrap();
    (x, held.drum_temperature, held.condenser_ua.unwrap().value())
}

/// **The zone count** (M89.2b, DESIGN §86.2; §67.13's probe repeated for
/// equal steps of temperature): the zones' capacity at rest, at 2 to 80
/// zones, against 640 — the reference, the many-zone limit of the same
/// curve. Each tick at rest the faceplate's capacity is the zones' at
/// `CONDENSER_ZONES` on the condensate's own curve, times the loop's share.
#[test]
fn the_zone_count_and_the_capacity_at_rest() {
    use refinery_core::traits::{CondenserRatingModel, CoolingWater};
    use refinery_core::units::{Pascal, WattPerKelvin};
    let mut engine = engine_of(&zoned(WATER, "auto")).unwrap();
    run(&mut engine, 300);
    let thermo = refinery_solvers::TroutonThermo::new();
    let (x, bubble, ua) = drum_side_of(&engine);
    let pressure = condenser(&engine).pressure_pa;
    let side = refinery_solvers::heat_balance::DrumSide::new(
        &engine.slate,
        &thermo,
        &x,
        Pascal(pressure),
        bubble,
    );
    let water = CoolingWater {
        inlet: Kelvin(holdup(&engine).condenser.unwrap().coolant.value()),
        capacity_rate: WattPerKelvin(WATER * CP),
    };
    let at = |zones: usize| {
        refinery_solvers::ZonesRating::with_zones(zones)
            .capacity(&side, water, WattPerKelvin(ua))
            .unwrap()
            .value()
    };
    let reference = at(640);
    let mut line = String::new();
    for zones in [2, 5, 10, 20, 40, 80] {
        line += &format!(" {zones}: {:+.4} %", (at(zones) / reference - 1.0) * 100.0);
    }
    println!(
        "M89_2b zones against 640 ({:.4} MW):{line}",
        reference / 1e6
    );
    let ten = at(refinery_solvers::condenser_rating::CONDENSER_ZONES);
    assert!(
        (ten / reference - 1.0).abs() < 1e-3,
        "{ten} against {reference}"
    );
    let share = holdup(&engine).condenser.unwrap().free_share;
    let c = condenser(&engine);
    assert!(
        (c.capacity_w / (share * ten) - 1.0).abs() < 1e-12,
        "{} against {}",
        c.capacity_w,
        share * ten
    );
    assert_eq!(
        c.water.unwrap().rating,
        refinery_core::traits::CondenserRating::Zones
    );
}

/// **The two ratings agree at rest, by construction** (DESIGN §86.2): the
/// condenser is sized on its first tick under whichever rating runs, so each
/// condenses the settled duty with its margin there — the first tick's
/// capacity the same — and the loop rests at `1/(1 + margin)` free under
/// both. The zones size a smaller area (the vapour arrives at its dew point,
/// hotter than the bubble point the one-line law takes). They part away from
/// the design point: the water 30 K warmer, no loop, the pressure each
/// rating gives after 30 s, printed with the cost of a tick under each.
#[test]
fn slow_the_two_ratings_agree_at_rest_and_part_off_it() {
    let mut one = engine_of(&watered(WATER, "auto")).unwrap();
    let mut zones = engine_of(&zoned(WATER, "auto")).unwrap();
    run(&mut one, 1);
    run(&mut zones, 1);
    let (a, b) = (condenser(&one).capacity_w, condenser(&zones).capacity_w);
    assert!((a / b - 1.0).abs() < 1e-12, "{a} against {b}");
    let (ua_one, ua_zones) = (
        state(&one).condenser_ua.unwrap().value(),
        state(&zones).condenser_ua.unwrap().value(),
    );
    assert!(ua_zones < ua_one, "{ua_zones} against {ua_one}");
    let timed = |engine: &mut Engine, ticks: u32| {
        let start = std::time::Instant::now();
        run(engine, ticks);
        start.elapsed().as_secs_f64() * 1e3 / f64::from(ticks)
    };
    let (rest_one, rest_zones) = (timed(&mut one, 599), timed(&mut zones, 599));
    for engine in [&one, &zones] {
        let u = engine.snapshot().controls[0].output;
        assert!((u - 1.0 / (1.0 + MARGIN)).abs() < 0.01, "{u}");
        assert!((condenser(engine).pressure_pa - SET).abs() <= 10.0);
    }
    let mut parted = Vec::new();
    for src in [watered_limit(WATER), without_loop(&zoned(WATER, "auto"))] {
        let mut engine = engine_of(&src).unwrap();
        run(&mut engine, 50);
        set_inlet(&mut engine, "column", T_IN + 30.0).unwrap();
        let warm = timed(&mut engine, 300);
        let mut quarter = engine_of(&src).unwrap();
        run(&mut quarter, 50);
        set_flow(&mut quarter, "column", 0.25 * WATER).unwrap();
        let cut = timed(&mut quarter, 300);
        parted.push((
            condenser(&engine).pressure_pa,
            condenser(&quarter).pressure_pa,
            warm,
            cut,
        ));
    }
    println!(
        "M89_2b UA one {:.4} zones {:.4} MW/K; at rest {rest_one:.2} / {rest_zones:.2} ms a tick; \
         water +30 K after 30 s: one {:.0} Pa ({:.2} ms), zones {:.0} Pa ({:.2} ms); \
         water x0.25: one {:.0} Pa ({:.2} ms), zones {:.0} Pa ({:.2} ms)",
        ua_one / 1e6,
        ua_zones / 1e6,
        parted[0].0,
        parted[0].2,
        parted[1].0,
        parted[1].2,
        parted[0].1,
        parted[0].3,
        parted[1].1,
        parted[1].3,
    );
    assert!(
        parted[0].0 > SET + 1000.0 && parted[1].0 > SET + 1000.0,
        "{parted:?}"
    );
    assert!((parted[0].0 - parted[1].0).abs() > 100.0, "{parted:?}");
}

/// **The rating's switch, a ceiling** (DESIGN §86.2, as §86.0's): absent,
/// `"zones"` where a condenser is on its water; `"zones"` written on a plant
/// with none is refused, naming the key; an unknown rating is refused;
/// `"one_temperature"` builds anywhere; a frontend's cap lowers and is never
/// refused.
#[test]
fn the_rating_switch_is_a_ceiling() {
    let plain = without_loop(&zoned(WATER, "auto")).replace(" water_flow_kg_per_s = 1000,", "");
    let rated = |src: &str, rating: &str| {
        src.replacen(
            "[fidelity]",
            &format!("[fidelity]\ncondenser_rating = \"{rating}\""),
            1,
        )
    };
    let e = refused(&rated(&plain, "zones"));
    assert!(e.contains("water_flow_kg_per_s"), "{e}");
    let e = refused(&rated(&plain, "fine"));
    assert!(e.contains("one_temperature, zones"), "{e}");
    engine_of(&rated(&plain, "one_temperature")).unwrap();
    let capped = |src: &str, cap: &str| {
        let mut file = refinery_scenarios::load_str(src).unwrap();
        file.fidelity.condenser_rating_cap = Some(cap.to_string());
        refinery_scenarios::build_engine(&file).unwrap()
    };
    capped(&plain, "zones");
    let rating = |engine: &mut Engine| {
        run(engine, 1);
        condenser(engine).water.unwrap().rating
    };
    use refinery_core::traits::CondenserRating;
    assert_eq!(
        rating(&mut engine_of(&zoned(WATER, "auto")).unwrap()),
        CondenserRating::Zones
    );
    assert_eq!(
        rating(&mut capped(&zoned(WATER, "auto"), "one_temperature")),
        CondenserRating::OneTemperature
    );
}

/// **The condensing curve by hand** (M89.2b, DESIGN §86.2): at each interior
/// point the share of the heat given up from the dew point is
/// `(H(T_d) − H(T))/H(T_d)`, `H(T) = c_p·(T − T_b) + β·Σ y_c·Δh_c(T)` per
/// mole of the condensate — `c_p = Σ x_c·M_c·cp_c`, `β` and `y` an
/// isothermal flash of `x` at `T`, `Δh_c` the thermo model's latent heat —
/// written here apart from the engine's; the points at equal steps of
/// temperature from the dew point to the bubble point.
#[test]
fn the_condensing_curve_by_hand() {
    use refinery_core::traits::{CondensingSide, ThermoModel};
    use refinery_core::units::Pascal;
    let mut engine = engine_of(&zoned(WATER, "auto")).unwrap();
    run(&mut engine, 300);
    let thermo = refinery_solvers::TroutonThermo::new();
    let (x, bubble, _) = drum_side_of(&engine);
    let pressure = Pascal(condenser(&engine).pressure_pa);
    let side =
        refinery_solvers::heat_balance::DrumSide::new(&engine.slate, &thermo, &x, pressure, bubble);
    let curve = side.curve(10).unwrap();
    let dew = refinery_solvers::dew_temperature(&engine.slate, &thermo, &x, pressure, "x")
        .unwrap()
        .value();
    let slate = &engine.slate;
    let cp: f64 = (0..slate.len())
        .map(|c| x.fractions()[c] * slate.get(c).molar_mass.value() * slate.get(c).cp.value())
        .sum();
    let latent = |y: &[f64], t: f64| -> f64 {
        (0..slate.len())
            .map(|c| y[c] * thermo.dh_vap(slate, c, Kelvin(t)).unwrap().value())
            .sum()
    };
    let b = bubble.value();
    let at_dew = cp * (dew - b) + latent(x.fractions(), dew);
    for (j, (share, t)) in curve.iter().enumerate() {
        let t = t.value();
        assert!(
            (t - (dew - (dew - b) * j as f64 / 10.0)).abs() < 1e-9,
            "point {j}: {t}"
        );
        if j == 0 || j == 10 {
            continue;
        }
        let flash =
            refinery_solvers::flash_isothermal(&x, slate, &thermo, Kelvin(t), pressure).unwrap();
        let h = cp * (t - b) + flash.vapour_fraction * latent(flash.vapour.fractions(), t);
        let by_hand = (at_dew - h) / at_dew;
        assert!(
            (share - by_hand).abs() < 1e-12,
            "point {j}: {share} against {by_hand}"
        );
    }
    let middle = curve[5].0;
    println!(
        "M89_2b curve: half way down in temperature, {:.1} % of the heat given up",
        middle * 100.0
    );
    assert!(curve.windows(2).all(|p| p[1].0 > p[0].0));
}

/// **The stories on the default rating, the zones** (M89.2b, DESIGN §86.2):
/// the water lost for 60 s — the pressure to its relief, every trial still
/// reading the condensing curve — then restored and the pressure coming back
/// down; a twentieth of the water, capped at boiling, the outlet never past
/// 100 °C; and winter water at 1 °C under the loop, the pressure dipping
/// below its set and the loop flooding tubes. The books close every tick.
#[test]
fn slow_the_stories_run_on_the_zones() {
    use refinery_core::traits::CondenserRating;
    // Lost, then restored: no loop, M75's limit.
    let mut engine = engine_of(&without_loop(&zoned(WATER, "auto"))).unwrap();
    run(&mut engine, 50);
    let books = Books::of(&engine);
    let node = engine.graph.find_node("column").unwrap();
    engine
        .apply(Command::SetCondenserCooling { node, on: false })
        .unwrap();
    let mut worst = (0.0_f64, 0.0_f64);
    let mut close = |engine: &mut Engine| {
        let before = state(engine);
        run(engine, 1);
        let (mass, heat) = books.close(engine, &before);
        worst = (worst.0.max(mass.abs()), worst.1.max(heat.abs()));
    };
    for _ in 0..600 {
        close(&mut engine);
    }
    let lost = condenser(&engine).pressure_pa;
    engine
        .apply(Command::SetCondenserCooling { node, on: true })
        .unwrap();
    for _ in 0..1200 {
        close(&mut engine);
    }
    let back = condenser(&engine).pressure_pa;
    assert_eq!(
        condenser(&engine).water.unwrap().rating,
        CondenserRating::Zones
    );
    println!(
        "M89_2b zones: water lost 60 s {lost:.0} Pa, restored 120 s {back:.0} Pa, books {:.2e} kg/s {:.2} W",
        worst.0, worst.1
    );
    assert!(lost > SET + 1.0e5, "{lost}");
    assert!(back < lost - 5.0e4, "{back} against {lost}");
    assert!(worst.0 < 1e-8 && worst.1 < 20.0, "{worst:?}");

    // A twentieth of the water: capped at boiling.
    let mut cut = engine_of(&without_loop(&zoned(WATER, "auto"))).unwrap();
    run(&mut cut, 50);
    set_flow(&mut cut, "column", 0.05 * WATER).unwrap();
    for tick in 1..=300 {
        run(&mut cut, 1);
        let water = condenser(&cut).water.unwrap();
        assert!(water.boiling, "tick {tick}");
        assert!(water.outlet_k <= 373.15 + 1e-9, "tick {tick}");
    }
    assert!(condenser(&cut).pressure_pa > SET + 1000.0);

    // Winter water under the loop.
    let mut winter = engine_of(&zoned(WATER, "auto")).unwrap();
    run(&mut winter, 100);
    let rest = winter.snapshot().controls[0].output;
    set_inlet(&mut winter, "column", 274.15).unwrap();
    let mut lowest = SET;
    for _ in 1..=600 {
        run(&mut winter, 1);
        lowest = lowest.min(condenser(&winter).pressure_pa);
    }
    let u = winter.snapshot().controls[0].output;
    println!("M89_2b zones winter: lowest {lowest:.0} Pa, output {rest:.4} -> {u:.4}");
    assert!(lowest < SET - 100.0, "{lowest}");
    assert!(u < rest, "{u} against {rest}");
}
