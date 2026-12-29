//! M95.1: the joined plant with its reflux drum's vapour let out,
//! `scenarios/crude_unit_hydrocracker_offgas.toml` (docs/DESIGN.md §94).
//!
//! 1. it is `crude_unit_hydrocracker_nitrogen` with a larger vent that carries
//!    the drum's vapour, nothing else, and on ordinary crude that vent is shut;
//! 2. the crude turned lighter while it runs: the vent opens by itself and holds
//!    the drum, all the light gas fed leaves by it and the naphtha, and nothing
//!    else trips or lifts;
//! 3. the plant without it, on the same crude, climbs.

use crate::hydrocracker_mixed_plant::{edge, flow, node, plant, run, tripped, MINUTE};
use refinery_core::components::Composition;
use refinery_core::graph::NodeKind;
use refinery_core::snapshot::{Command, CondenserOperation, Snapshot};
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_offgas.toml");
const WITHOUT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_nitrogen.toml");

/// Everything from `[simulation]` on.
pub(crate) fn body(src: &str) -> &str {
    &src[src.find("[simulation]").unwrap()..]
}

/// **M94's plant, and four numbers and a key on its vent.**
#[test]
fn the_plant_is_the_nitrogen_one_with_off_gas() {
    let mut src = body(PLANT).to_string();
    let vent = "[nodes.drum_vent]\ntype = \"relief_valve\"\n";
    let line = "to = \"drum_vent\"\nlength_m = 5.0\n";
    let out = "from = \"drum_vent\"\nto = \"flare\"\nlength_m = 80.0\n";
    for (new, old) in [
        (
            ", off_gas = { vent = \"drum_vent\" }".to_string(),
            String::new(),
        ),
        (format!("{vent}kv = 1500.0"), format!("{vent}kv = 100.0")),
        (
            format!("{line}diameter_m = 0.4"),
            format!("{line}diameter_m = 0.08"),
        ),
        (
            format!("{out}diameter_m = 0.4"),
            format!("{out}diameter_m = 0.1"),
        ),
    ] {
        assert_eq!(src.matches(&new).count(), 1, "{new}");
        src = src.replace(&new, &old);
    }
    assert!(src == body(WITHOUT), "something else differs");
}

pub(crate) fn condenser(s: &Snapshot) -> CondenserOperation {
    let operation = node(s, "column").column_operation.as_ref().unwrap();
    operation.holdup.unwrap().condenser.unwrap()
}

pub(crate) fn drum_bar(s: &Snapshot) -> f64 {
    condenser(s).overhead.unwrap().drum_pressure_pa / 1e5
}

/// The light gas's place in the slate.
fn light(engine: &Engine) -> usize {
    (0..engine.slate.len())
        .find(|c| engine.slate.get(*c).name == "light_ends")
        .unwrap()
}

/// The crude with `share` of its mass light gas.
pub(crate) fn crude(engine: &mut Engine, share: f64) {
    let s = engine.snapshot();
    let source = node(&s, "crude_source");
    let NodeKind::Source { composition, .. } = &source.kind else {
        panic!("{:?}", source.kind)
    };
    let gas = light(engine);
    let rest = 1.0 - composition.fractions()[gas];
    let weights: Vec<f64> = composition
        .fractions()
        .iter()
        .enumerate()
        .map(|(c, w)| {
            if c == gas {
                share
            } else {
                w / rest * (1.0 - share)
            }
        })
        .collect();
    engine
        .apply(Command::SetSourceComposition {
            node: source.id,
            composition: Composition::from_weights(&weights).unwrap(),
        })
        .unwrap();
}

/// A minute calm, then the light gas in over five.
pub(crate) fn lighter(engine: &mut Engine, share: f64) {
    run(engine, MINUTE);
    for step in 1..=30 {
        crude(engine, share * f64::from(step) / 30.0);
        run(engine, MINUTE / 6);
    }
}

pub(crate) fn of_light(engine: &Engine, s: &Snapshot, pipe: &str) -> f64 {
    flow(s, pipe) * edge(s, pipe).stream.composition.fractions()[light(engine)]
}

fn light_crude(solver: &str) {
    let mut engine = plant(PLANT, solver);
    let s = run(&mut engine, 20);
    let vent = condenser(&s).off_gas.unwrap();
    assert_eq!((vent.opening, vent.vent_kg_s), (0.0, 0.0), "shut at rest");
    lighter(&mut engine, 0.02);
    let mut most = 0.0_f64;
    for _ in 0..8 * MINUTE {
        most = most.max(drum_bar(&run(&mut engine, 1)));
    }
    let s = engine.snapshot();
    let vent = condenser(&s).off_gas.unwrap();
    let fed = of_light(&engine, &s, "transfer_line");
    let gone = of_light(&engine, &s, "drum_vent_flare_line");
    let naphtha = of_light(&engine, &s, "naphtha_draw");
    println!(
        "M95.1 {solver}: drum {:.4} bar, at most {most:.4}; {:.2} kg/s of off-gas; light gas \
         {fed:.3} fed, {gone:.3} off, {naphtha:.3} in the naphtha",
        drum_bar(&s),
        vent.oil_kg_s
    );
    assert!(most < 1.35, "{most}");
    assert!((3.0..4.5).contains(&vent.oil_kg_s), "{vent:?}");
    assert!(
        ((gone + naphtha) / fed - 1.0).abs() < 0.03,
        "{fed} {gone} {naphtha}"
    );
    assert!(gone > naphtha, "most of it leaves as gas");
    // And most of what leaves is not that gas.
    assert!(vent.oil_kg_s > 2.0 * gone, "{gone} of {}", vent.oil_kg_s);
    assert_eq!(flow(&s, "flare_header"), 0.0, "the relief never lifted");
    assert!(!tripped(&s, "bed_high") && !tripped(&s, "loop_pressure_low"));
}

#[test]
fn slow_the_vent_holds_the_drum_on_a_lighter_crude_newton() {
    light_crude("newton");
}

#[test]
fn slow_the_vent_holds_the_drum_on_a_lighter_crude_simple() {
    light_crude("simple");
}

/// M94's plant on half that gas is past the vent's whole band and climbing.
#[test]
fn slow_without_the_vent_a_lighter_crude_lifts_the_drum() {
    let mut engine = plant(WITHOUT, "newton");
    lighter(&mut engine, 0.01);
    let s = run(&mut engine, 8 * MINUTE);
    println!("M95.1 without: drum {:.4} bar", drum_bar(&s));
    assert!(drum_bar(&s) > 1.4, "{}", drum_bar(&s));
}
