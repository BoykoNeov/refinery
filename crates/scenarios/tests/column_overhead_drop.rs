//! M90.1 — the overhead's own pressure drops (docs/DESIGN.md §87; plan
//! `docs/plans/column-pressure-from-physics.md`, Level 3). The pressure loop
//! reads the reflux drum, as on a real plant; the column's top stands above
//! it by the friction the top vapour meets in the overhead line and the
//! condenser, one lumped Darcy–Weisbach resistance, `Δp = G·ṁ²/ρ` (Ludwig,
//! *Applied Process Design* vol. 1, 4th ed., Example 4-9), sized on the first
//! tick from the drop the file declares at rest.
//!
//! The fixture: the pressure plant (M89.3, `crude_unit_pressure.toml`,
//! untouched) with `overhead_drop_bar = 0.2` on its condenser.

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlledValue, LoopId};
use refinery_core::snapshot::{Command, CondenserOperation, Snapshot};
use refinery_core::units::KgPerSec;

use crate::column_empty::{engine_of, reading, refused, run, state, Books};
use crate::column_relief::SET;
use crate::product_pumps::on_solver;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_pressure.toml");
/// The pressure plant's condenser, and the fixture's with its drop.
const CONDENSER: &str = "overhead_m3 = 100.0, relief";
const DROP_BAR: f64 = 0.2;
const DROP: f64 = DROP_BAR * 1.0e5;
/// The plant's loops, as its file declares them.
const PRESSURE_LOOP: LoopId = LoopId(0);
const CHARGE_LOOP: LoopId = LoopId(1);
/// The crude the charge loop holds at rest [kg/s].
const CHARGE: f64 = 103.5692;

/// The pressure plant with `extra` written after its condenser's volume.
fn with_condenser(extra: &str) -> String {
    let src = PLANT.replace("\r\n", "\n");
    assert!(src.contains(CONDENSER), "the pressure plant's condenser");
    src.replace(CONDENSER, &format!("overhead_m3 = 100.0, {extra}relief"))
}

/// The fixture: the pressure plant with its overhead's drop declared.
fn fixture() -> String {
    with_condenser(&format!("overhead_drop_bar = {DROP_BAR}, "))
}

fn engine(src: &str, solver: &str) -> Engine {
    engine_of(&on_solver(src, solver)).unwrap()
}

fn condenser(s: &Snapshot) -> CondenserOperation {
    reading(s)
        .condenser
        .expect("the column declares its condenser")
}

/// (the top's pressure, the drum's) [Pa].
fn pressures(s: &Snapshot) -> (f64, f64) {
    let c = condenser(s);
    let overhead = c.overhead.expect("the overhead's drop is read");
    (c.pressure_pa, overhead.drum_pressure_pa)
}

/// **The drum holds the set and the top stands above it by the drop**, from
/// the first tick: the network pins the column at the set plus its drop, so
/// tick 1 runs where the column rests (no step), the loop holds the drum
/// within 10 Pa of 1.8 bar for half a minute, and the top reads the drop above it,
/// the vapour unchanged at rest (within 0.5 %), the drop the line's law on
/// the vapour every tick. The loop's share rests at
/// `1/(1 + margin)`, sized at the drum's pressure as before.
#[test]
fn the_drum_holds_the_set_and_the_top_stands_above_it() {
    let mut engine = engine(&fixture(), "newton");
    let mut below = false;
    let mut resistance = None;
    for tick in 1..=300 {
        let s = run(&mut engine, 1);
        let (top, drum) = pressures(&s);
        assert!((drum - SET).abs() <= 10.0, "tick {tick}: the drum {drum}");
        // "Above the set" is read at the drum, where the loop holds it: the
        // top's 0.2 bar above it is no alarm.
        assert_eq!(condenser(&s).at_capacity, drum > SET, "tick {tick}");
        below |= drum <= SET;
        let overhead = condenser(&s).overhead.unwrap();
        let drop = overhead.drop_pa;
        assert_eq!(drop, top - drum, "tick {tick}: the drop is the difference");
        // The line's law every tick, on the resistance tick 1 sized: a drop
        // held at its design would part from it as the vapour drifts.
        let g = *resistance
            .get_or_insert(drop * overhead.line_density_kg_m3 / overhead.line_flow_kg_s.powi(2));
        let by_hand = g * overhead.line_flow_kg_s.powi(2) / overhead.line_density_kg_m3;
        assert!(
            (drop - by_hand).abs() <= 0.2,
            "tick {tick}: {drop} against {by_hand}"
        );
        assert!(
            (drop - DROP).abs() <= 0.005 * DROP,
            "tick {tick}: the drop {drop}"
        );
        if tick == 1 {
            assert!((top - SET - DROP).abs() <= 100.0, "tick 1: the top {top}");
        }
    }
    assert!(below, "the drum at or below its set some tick");
    let u = engine.snapshot().controls[PRESSURE_LOOP.0 as usize].output;
    assert!((u - 1.0 / 1.15).abs() < 0.01, "{u}");
}

/// **The pressure loop measures the drum, not the top** (Kister,
/// *Distillation Operation* §17.2: the transmitter on the reflux drum): the
/// measurement the loop acted on is the drum's pressure a tick before.
#[test]
fn the_pressure_loop_reads_the_drum() {
    let mut engine = engine(&fixture(), "newton");
    let at_load = engine.snapshot().controls[PRESSURE_LOOP.0 as usize].measurement;
    assert_eq!(
        at_load,
        Some(ControlledValue::Pressure {
            pa: refinery_core::units::Pascal(SET)
        }),
        "at load the drum stands at the set"
    );
    let before = run(&mut engine, 30);
    let (_, drum) = pressures(&before);
    run(&mut engine, 1);
    let acted = engine.snapshot().controls[PRESSURE_LOOP.0 as usize].measurement;
    assert_eq!(
        acted,
        Some(ControlledValue::Pressure {
            pa: refinery_core::units::Pascal(drum)
        })
    );
}

/// **The drop is the line's friction on the vapour it carries**: sized on the
/// first tick, `G = Δp₀·ρ₀/ṁ₀²`, and every tick after `Δp = G·ṁ²/ρ` on the
/// published line flow and density, within the drum's tolerance (0.1 Pa) —
/// here as the feed halves and the vapour falls (the reboiler is held, so
/// by about a fifth: the drop, as its square, by more than a third). The
/// books close every tick.
#[test]
fn slow_the_drop_is_the_line_friction_on_the_vapour_it_carries() {
    let mut engine = engine(&fixture(), "newton");
    let first = condenser(&run(&mut engine, 1)).overhead.unwrap();
    let resistance = first.drop_pa * first.line_density_kg_m3 / first.line_flow_kg_s.powi(2);
    engine
        .apply(Command::SetSetpoint {
            loop_id: CHARGE_LOOP,
            value: ControlledValue::Flow {
                kg_per_s: KgPerSec(CHARGE / 2.0),
            },
        })
        .unwrap();
    let books = Books::of(&engine);
    let mut worst = (0.0_f64, 0.0_f64);
    let mut lowest_drop = f64::INFINITY;
    for tick in 2..=3000 {
        let before = state(&engine);
        let s = run(&mut engine, 1);
        let (mass, heat) = books.close(&engine, &before);
        worst = (worst.0.max(mass.abs()), worst.1.max(heat.abs()));
        let overhead = condenser(&s).overhead.unwrap();
        let by_hand = resistance * overhead.line_flow_kg_s.powi(2) / overhead.line_density_kg_m3;
        assert!(
            (overhead.drop_pa - by_hand).abs() <= 0.2,
            "tick {tick}: {} against {by_hand}",
            overhead.drop_pa
        );
        lowest_drop = lowest_drop.min(overhead.drop_pa);
    }
    assert!(lowest_drop < 0.67 * DROP, "the drop fell to {lowest_drop}");
    assert!(worst.0 < 1e-8 && worst.1 < 20.0, "books {worst:?}");
}

/// **Below its level the drop is not built, to the bit.** `[fidelity]
/// overhead_drop = "none"` (or the CLI's cap) leaves the key unread: the run
/// is the pressure plant's, every tick, and the condenser's faceplate says
/// the drop is unread. The column's declared strength stays the file's (its
/// design pressure on the top the file declares, M90.2), so its design
/// pressure and its relief's ceiling read higher; nothing that runs differs. So is a column run below `"controlled"`: the drop
/// needs the loop that reads the drum.
#[test]
fn below_its_level_the_drop_is_unbuilt_to_the_bit() {
    let written = fixture().replace("[fidelity]", "[fidelity]\noverhead_drop = \"none\"");
    // The cap, as a frontend writes it, and the pressure capped at "limit".
    let capped = |src: &str, drop: Option<&str>, level: Option<&str>| {
        let mut file = refinery_scenarios::load_str(&on_solver(src, "newton")).unwrap();
        file.fidelity.overhead_drop_cap = drop.map(str::to_string);
        file.fidelity.column_pressure_cap = level.map(str::to_string);
        refinery_scenarios::build_engine(&file).unwrap()
    };
    let pairs = [
        (engine(&written, "newton"), engine(PLANT, "newton")),
        (
            capped(&fixture(), Some("none"), None),
            capped(PLANT, None, None),
        ),
        (
            capped(&fixture(), None, Some("limit")),
            capped(PLANT, None, Some("limit")),
        ),
    ];
    for (case, (mut unread, mut plain)) in pairs.into_iter().enumerate() {
        for tick in 1..=200 {
            let a = run(&mut unread, 1);
            let b = run(&mut plain, 1);
            let said = condenser(&a);
            assert!(said.overhead_unread, "case {case}: said unread");
            assert!(said.overhead.is_none(), "case {case}: no overhead read");
            // What differs is the saying: the faceplate's flag, the
            // declared drop in the column's own description, and the
            // vessel's strength, sized on the top the file declares (M90.2):
            // its design pressure 0.2 bar higher, and its relief's ceiling,
            // 121 % of it gauge, with it. Nothing that runs.
            let a = serde_json::to_string(&a)
                .unwrap()
                .replace(",\"overhead_unread\":true", "")
                .replace(",\"overhead_drop\":{\"design\":20000.0,\"read\":false}", "")
                .replace(
                    "\"design_pressure\":372000.0",
                    "\"design_pressure\":352000.0",
                )
                .replace("\"ceiling\":428841.75", "\"ceiling\":404641.75");
            assert_eq!(
                a,
                serde_json::to_string(&b).unwrap(),
                "case {case}, tick {tick}"
            );
        }
    }
}

/// **Refused at load**: a drop not above zero or not finite; one whose top
/// would stand at rest at or past its relief's set (it would vent at rest:
/// the design pressure is the top's, so no drop reaches it, M90.2); one on a
/// condenser with no pressure loop (nothing reads the drum); `[fidelity]
/// overhead_drop = "lumped"` on a plant that declares no drop (nothing would
/// read it); an unknown level.
#[test]
fn the_drop_refused_at_load() {
    for bad in ["0.0", "-0.1", "nan", "inf"] {
        let e = refused(&with_condenser(&format!("overhead_drop_bar = {bad}, ")));
        assert!(e.contains("overhead_drop_bar"), "{bad}: {e}");
    }
    let e = refused(&with_condenser("overhead_drop_bar = 1.8, "));
    assert!(e.contains("would vent at rest"), "{e}");
    // The overfill plant: the same condenser, no pressure loop.
    let overfill =
        include_str!("../../../scenarios/crude_unit_overfill.toml").replace("\r\n", "\n");
    let line = "overhead_m3 = 100.0";
    assert!(overfill.contains(line), "the overfill plant's condenser");
    let e = refused(&overfill.replacen(line, "overhead_m3 = 100.0, overhead_drop_bar = 0.2", 1));
    assert!(e.contains("pressure loop"), "{e}");
    let e = refused(&PLANT.replace("[fidelity]", "[fidelity]\noverhead_drop = \"lumped\""));
    assert!(e.contains("overhead_drop"), "{e}");
    let e = refused(&fixture().replace("[fidelity]", "[fidelity]\noverhead_drop = \"pipes\""));
    assert!(e.contains("unknown overhead_drop 'pipes'"), "{e}");
}
