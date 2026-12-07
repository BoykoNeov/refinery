//! M91.1: the cracker over a slate's own cuts against a hand calculation
//! (docs/DESIGN.md §88.1).
//!
//! The lump model's own reference (`hydrocracking.rs`) and the unit test that
//! the cut model IS the lump model on the four lumps lock the network; this one
//! checks what only the cut model does: several cuts in one range, each keeping
//! `f·e^(−λτ)` of itself, and what forms in the range shared by the declared
//! shares. At 390 °C (the rates' reference temperature) and `τ` of one hour the
//! rates are Song 2017's calibrated ones per hour: distillate → naphtha 0.10,
//! distillate → gas 0.03, naphtha → gas 0.04 (`HydrocrackingParams::song_2017`).
//!
//! The feed: kerosene 0.5 (distillate), light naphtha 0.2 and heavy naphtha 0.3
//! (naphtha), nothing in the feed or gas ranges. By hand, with `λ_D = 0.13` and
//! `λ_N = 0.04` per hour:
//!
//! - the distillate decays alone: `D = 0.5·e^(−0.13)`;
//! - the naphtha, `dN/dτ = 0.10·D − 0.04·N` from `N₀ = 0.5`:
//!   `N = 0.5·e^(−0.04) + 0.5·(0.10/0.09)·(e^(−0.04) − e^(−0.13))`, of which
//!   `0.5·e^(−0.04)` is the feed's own naphtha kept, the rest formed;
//! - each naphtha cut keeps its own `f·e^(−0.04)` and takes its share (0.4 light,
//!   0.6 heavy) of what formed;
//! - the gas is the rest: `G = 1 − D − N`;
//! - the heat, by the formation enthalpies (0, −350, −600, −1 200 kJ/kg):
//!   `Δh = (D − 0.5)(−350) + (N − 0.5)(−600) + G·(−1 200)` kJ/kg.

use refinery_core::components::{Composition, Phase, PseudoComponent, Slate};
use refinery_core::traits::ReactionModel;
use refinery_core::units::{JPerKgK, Kelvin, KgPerM3, KgPerMol, Seconds};
use refinery_solvers::hydrocracking::T_REF_K;
use refinery_solvers::{CutRanges, HydrocrackingCuts};

/// Slate order deliberately not the ranges' order.
const CUTS: [(&str, f64); 6] = [
    ("heavy_naphtha", 150.0),
    ("gas_oil", 380.0),
    ("light_ends", -10.0),
    ("kerosene", 220.0),
    ("light_naphtha", 70.0),
    ("diesel", 300.0),
];

fn slate() -> Slate {
    Slate::new(
        CUTS.iter()
            .map(|(n, tb_c)| PseudoComponent {
                name: (*n).into(),
                tb: Kelvin(tb_c + 273.15),
                molar_mass: KgPerMol(0.2),
                density: Some(KgPerM3(800.0)),
                phase: Phase::Liquid,
                cp: JPerKgK(2000.0),
                cp_shape: None,
                dh_vap: None,
                cp_vapour: None,
                free_water: false,
            })
            .collect(),
    )
    .expect("test slate")
}

fn cuts() -> CutRanges {
    CutRanges {
        feed: vec!["gas_oil".into()],
        distillate: vec![("kerosene".into(), 0.5), ("diesel".into(), 0.5)],
        naphtha: vec![("light_naphtha".into(), 0.4), ("heavy_naphtha".into(), 0.6)],
        gas: vec![("light_ends".into(), 1.0)],
    }
}

#[test]
fn two_naphtha_cuts_keep_their_own_and_share_what_forms_as_by_hand() {
    let slate = slate();
    let model = HydrocrackingCuts::song_2017(&slate, &cuts()).unwrap();
    // Slate order: heavy naphtha, gas oil, light ends, kerosene, light naphtha, diesel.
    let feed = Composition::from_weights(&[0.3, 0.0, 0.0, 0.5, 0.2, 0.0]).unwrap();
    let out = model
        .react(&feed, Kelvin(T_REF_K), Seconds(3600.0), &slate)
        .unwrap();
    let f = out.products.fractions();

    let (keep_d, keep_n) = ((-0.13f64).exp(), (-0.04f64).exp());
    let d = 0.5 * keep_d;
    let formed = 0.5 * (0.10 / 0.09) * (keep_n - keep_d);
    let n = 0.5 * keep_n + formed;
    let g = 1.0 - d - n;
    let close = |got: f64, want: f64, what: &str| {
        assert!(
            (got - want).abs() < 1e-12,
            "{what}: {got} against {want} by hand"
        );
    };
    close(f[3], d, "kerosene");
    close(
        f[5],
        0.0,
        "diesel: none in the feed, and nothing forms in its own range",
    );
    close(f[4], 0.2 * keep_n + 0.4 * formed, "light naphtha");
    close(f[0], 0.3 * keep_n + 0.6 * formed, "heavy naphtha");
    close(f[2], g, "light ends");
    close(f[1], 0.0, "gas oil");
    let dh = (d - 0.5) * -350.0e3 + (n - 0.5) * -600.0e3 + g * -1_200.0e3;
    assert!(
        (out.dh_rxn.value() - dh).abs() < 1e-6,
        "{} against {dh} J/kg",
        out.dh_rxn.value()
    );
}

/// At `τ = +∞` everything that cracks ends in the gas range, shared by its
/// shares; a cut the model does not name, none here, would keep its mass.
#[test]
fn at_infinite_residence_time_everything_ends_as_gas() {
    let slate = slate();
    let model = HydrocrackingCuts::song_2017(&slate, &cuts()).unwrap();
    let feed = Composition::from_weights(&[0.3, 0.2, 0.0, 0.5, 0.0, 0.0]).unwrap();
    let out = model
        .react(&feed, Kelvin(T_REF_K), Seconds(f64::INFINITY), &slate)
        .unwrap();
    let f = out.products.fractions();
    assert!((f[2] - 1.0).abs() < 1e-12, "{f:?}");
    assert!(
        (out.dh_rxn.value() - (0.2 * -1_200.0e3 + 0.5 * -850.0e3 + 0.3 * -600.0e3)).abs() < 1e-6
    );
}
