//! M93 — a relief valve where a gas travels with a liquid (docs/DESIGN.md §91):
//! refused until now past where the gas joins (§89.14). On hydrogen it is held to
//! the ISA gas law by hand; on hydrogen and oil in one stream, to the control
//! valve that stands as far open. Both solvers.

use crate::hydrocracker_mixed_plant::{edge, flow, node};
use refinery_core::snapshot::Snapshot;

/// Set point and band [bar], and the size, of the relief that stands in for the
/// letdown valve of `gas_liquid_line_reference`.
const SET: f64 = 150.0;
const BAND: f64 = 15.0;

fn relief(solver: &str, x_t: &str) -> String {
    let src = crate::gas_liquid_line_reference::plant(solver, 0.5);
    let valve = "type = \"valve\"\nkv = 150.0\nopening = 0.5\n";
    assert!(src.contains(valve));
    src.replace(
        valve,
        &format!(
            "type = \"relief_valve\"\nkv = 150.0\nset_pressure_bar = {SET:?}\n\
             accumulation_bar = {BAND:?}\n{x_t}"
        ),
    )
}

fn settled(src: &str) -> Snapshot {
    let file = refinery_scenarios::load_str(src).unwrap();
    let mut engine = refinery_scenarios::build_engine(&file).unwrap();
    for tick in 0..20 {
        engine.tick().unwrap_or_else(|e| panic!("tick {tick}: {e}"));
    }
    engine.snapshot()
}

/// The spring's curve by hand: a smoothstep over the band.
fn lift(bar: f64) -> f64 {
    let t = ((bar - SET) / BAND).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// **Gas and oil in one stream**: the relief passes what a control valve at its
/// opening passes, at the same pressures.
fn a_mixed_stream(solver: &str) {
    let s = settled(&relief(solver, "x_t = 0.7\n"));
    let bar = node(&s, "letdown").pressure_pa / 1e5;
    let opening = lift(bar);
    println!("{solver}: {bar:.3} bar, opening {opening:.4}");
    assert!(
        (0.05..0.95).contains(&opening),
        "inside its band: {opening}"
    );
    let gas = edge(&s, "mixed_line").stream.composition.fractions()[2];
    assert!((0.001..0.999).contains(&gas), "gas and liquid both: {gas}");

    let valve = crate::gas_liquid_line_reference::plant(solver, opening)
        .replace("kv = 150.0\n", "kv = 150.0\nx_t = 0.7\n");
    let v = settled(&valve);
    for pipe in ["oil_line", "hydrogen_line", "mixed_line", "product_line"] {
        let (a, b) = (flow(&s, pipe), flow(&v, pipe));
        assert!((a / b - 1.0).abs() < 1e-5, "{pipe}: {a} and {b} kg/s");
    }
}

#[test]
fn a_relief_on_gas_and_oil_is_the_valve_that_stands_as_open_newton() {
    a_mixed_stream("newton");
}

#[test]
fn a_relief_on_gas_and_oil_is_the_valve_that_stands_as_open_simple() {
    a_mixed_stream("simple");
}

/// **Hydrogen alone, choked, by hand**: the oil shut off, the relief to a low
/// back pressure. ISA-75.01 with `x ≥ F_γ·x_T`, `Y = 2/3`:
/// `W = 31.6·K_v·Y·√(x_T F_γ·p₁·ρ₁)` [kg/h, bar, kg/m³].
fn hydrogen_choked(solver: &str) {
    let src = relief(solver, "x_t = 0.7\n")
        .replace("kv = 150.0\nset", "kv = 2.5\nset")
        .replace("pressure_bar = 120.0", "pressure_bar = 1.0")
        // Downhill from the hydrogen no oil comes in: its supply is lower.
        .replace(
            "[nodes.oil]\ntype = \"source\"\npressure_bar = 160.0",
            "[nodes.oil]\ntype = \"source\"\npressure_bar = 100.0",
        )
        .replace(
            "from = \"oil\"\nto = \"mix\"",
            "from = \"oil\"\nto = \"oil_check\"\nlength_m = 1.0\ndiameter_m = 0.1\n\n\
             [[pipes]]\nname = \"checked\"\nfrom = \"oil_check\"\nto = \"mix\"",
        )
        .replace(
            "[nodes.mix]",
            "[nodes.oil_check]\ntype = \"check_valve\"\nkv = 200.0\nfull_open_bar = 0.1\n\n\
             [nodes.mix]",
        );
    let s = settled(&src);
    let inlet = node(&s, "letdown").pressure_pa;
    let stream = &edge(&s, "mixed_line").stream;
    let kelvin = stream.temperature.value();
    assert!(stream.composition.fractions()[2] > 0.999_999);
    let density = inlet * 0.002_016 / (8.314_462_618 * kelvin);
    // γ from the slate's own cp: 14 300 J/(kg·K) over 2.016 g/mol.
    let cp = 14_300.0 * 0.002_016;
    let gamma_share = cp / (cp - 8.314_462_618) / 1.4;
    let by_hand = 31.6
        * 2.5
        * lift(inlet / 1e5)
        * (2.0 / 3.0)
        * (0.7 * gamma_share * inlet / 1e5 * density).sqrt()
        / 3600.0;
    let ran = flow(&s, "product_line");
    println!(
        "{solver}: {:.3} bar, {ran:.5} kg/s, by hand {by_hand:.5}",
        inlet / 1e5
    );
    assert!(
        (ran / by_hand - 1.0).abs() < 2e-3,
        "{ran} against {by_hand}"
    );
}

#[test]
fn a_relief_on_hydrogen_is_the_gas_law_by_hand_newton() {
    hydrogen_choked("newton");
}

#[test]
fn a_relief_on_hydrogen_is_the_gas_law_by_hand_simple() {
    hydrogen_choked("simple");
}

/// Under its set pressure it is shut, whatever stands behind it.
#[test]
fn below_its_set_pressure_it_passes_nothing() {
    for solver in ["newton", "simple"] {
        let src =
            relief(solver, "x_t = 0.7\n").replace("pressure_bar = 160.0", "pressure_bar = 149.0");
        let s = settled(&src);
        assert_eq!(flow(&s, "product_line"), 0.0, "{solver}");
    }
}
