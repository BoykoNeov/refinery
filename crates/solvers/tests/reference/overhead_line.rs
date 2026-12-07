//! M90.1 — a column's overhead line, one lumped Darcy–Weisbach resistance on
//! a mass flow (docs/DESIGN.md §87): `Δp = G·ṁ²/ρ`, `G = K/(2·A²)`.
//!
//! Reference: Ludwig, *Applied Process Design for Chemical and Petrochemical
//! Plants* vol. 1, 4th ed. (Coker, 2007), Example 4-9, pp. 212–213: a
//! debutanizer's overhead gas line to its air-cooled condenser, 8 in (bore
//! 202.7 mm), 84.7 m, five 90° ells, two ball valves and three tees; the
//! vapour 17 kg/s at 17.6 bara, 35.2 kg/m³; Darcy friction factor 0.0142,
//! Darby's 3-K fittings 2.5816, so `K = 0.0142·84.7/0.2027 + 2.5816 =
//! 8.5152`; the drop 0.335 bar. (Ludwig solves the isothermal compressible
//! line, Eq. 4-165, to 17.26 bara; at a drop of 2 % of the pressure the
//! incompressible form below reads the same to three figures.)

use refinery_core::units::{KgPerM3, KgPerSec, PerMeter4};
use refinery_solvers::elements::line_drop;

/// Example 4-9's line: its whole loss coefficient and its bore [m].
const K_TOTAL: f64 = 0.0142 * 84.7 / 0.2027 + 2.5816;
const BORE: f64 = 0.2027;

fn resistance() -> PerMeter4 {
    let area = std::f64::consts::PI / 4.0 * BORE * BORE;
    PerMeter4(K_TOTAL / (2.0 * area * area))
}

/// **Ludwig's line drops 0.335 bar** at 17 kg/s of 35.2 kg/m³ vapour.
#[test]
fn ludwig_example_4_9_the_debutanizer_overhead_line() {
    assert!((K_TOTAL - 8.5152).abs() < 1e-4, "{K_TOTAL}");
    let drop = line_drop(resistance(), KgPerSec(17.0), KgPerM3(35.2)).value();
    assert!(
        (drop / 1.0e5 - 0.335).abs() < 0.0015,
        "{} bar",
        drop / 1.0e5
    );
}

/// **The drop goes as the flow squared and against the density**: twice the
/// vapour, four times the drop; half the density (half the pressure), twice
/// the drop. Nothing flowing, nothing dropped.
#[test]
fn the_drop_goes_as_the_flow_squared_over_the_density() {
    let g = resistance();
    let at = |flow: f64, density: f64| line_drop(g, KgPerSec(flow), KgPerM3(density)).value();
    let rest = at(17.0, 35.2);
    assert!((at(34.0, 35.2) / rest - 4.0).abs() < 1e-12);
    assert!((at(17.0, 17.6) / rest - 2.0).abs() < 1e-12);
    assert!((at(8.5, 70.4) / rest - 0.125).abs() < 1e-12);
    assert_eq!(at(0.0, 35.2), 0.0);
}
