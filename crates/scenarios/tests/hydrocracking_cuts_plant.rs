//! M91.1: the cracker over cuts in a plant (docs/DESIGN.md §88.1).
//!
//! The chemistry is gated in `solvers` (the lump model to the bit on the four
//! lumps; a hand calculation with two cuts in a range). Here: the plant file's
//! `[hydrocracking_cuts]` table reaches it, a bed admits it, the calm bed run
//! on it is the shipped plant to the last bit, a bed of crude-like cuts cracks
//! them and leaves the residue alone, and the table's misuses are refused.

use refinery_core::engine::Engine;

const CALM: &str = include_str!("../../../scenarios/hydrocracker_bed.toml");

/// The four lumps, one cut to a range.
const FOUR_LUMPS: &str = r#"
[hydrocracking_cuts]
feed = ["vgo"]
distillate = { distillate = 1.0 }
naphtha = { naphtha = 1.0 }
gas = { gas = 1.0 }
"#;

fn on_cuts(src: &str, table: &str) -> String {
    let swapped = src.replace(
        "reactions = \"hydrocracking\"",
        "reactions = \"hydrocracking_cuts\"",
    );
    assert_ne!(swapped, src, "the fixture must change the model");
    format!("{swapped}\n{table}")
}

fn build(src: &str) -> Result<Engine, String> {
    let file = refinery_scenarios::load_str(src).map_err(|e| e.to_string())?;
    refinery_scenarios::build_engine(&file).map_err(|e| e.to_string())
}

/// The calm bed on the cracker over cuts, one cut to a range, runs as the
/// shipped plant to the bit for a minute, its bed releasing heat.
#[test]
fn the_calm_bed_on_its_four_lumps_is_the_shipped_plant_to_the_bit() {
    let mut shipped = build(CALM).unwrap();
    let mut over_cuts = build(&on_cuts(CALM, FOUR_LUMPS)).unwrap();
    for tick in 0..600 {
        shipped.tick().unwrap();
        over_cuts.tick().unwrap();
        let json = |e: &Engine| serde_json::to_string(&e.snapshot()).unwrap();
        assert_eq!(json(&shipped), json(&over_cuts), "tick {tick}");
    }
    let released = over_cuts
        .snapshot()
        .nodes
        .iter()
        .find(|n| n.name == "bed")
        .and_then(|n| n.reaction_heat_w)
        .unwrap();
    assert!(released > 1.0e6, "the bed cracks: {released} W");
}

/// A bed fed crude-like cuts (a gas oil, a diesel, a residue) cracks the gas
/// oil and the diesel into the lighter ranges' cuts by their shares, and
/// passes the residue (above 540 °C, not named) through.
#[test]
fn a_bed_of_crude_cuts_cracks_them_and_passes_the_residue() {
    // Each lump renamed as a cut (its boiling point moved below).
    let mut src = CALM.to_string();
    for (lump, cut) in [
        ("vgo", "gas_oil"),
        ("distillate", "diesel"),
        ("naphtha", "heavy_naphtha"),
        ("gas", "light_ends"),
    ] {
        let from = format!(
            "name = \"{lump}\"
"
        );
        assert!(src.contains(&from), "{lump}");
        src = src.replace(
            &from,
            &format!(
                "name = \"{cut}\"
"
            ),
        );
        src = src.replace(&format!("{lump} = 1.0"), &format!("{cut} = 1.0"));
    }
    // The cuts' boiling points, in the order the file declares them.
    for (old, new) in [
        ("tb_c = 450.0", "tb_c = 380.0"),
        ("tb_c = 260.0", "tb_c = 300.0"),
        ("tb_c = 120.0", "tb_c = 150.0"),
    ] {
        assert!(src.contains(old));
        src = src.replace(old, new);
    }
    src = src.replace(
        "# --- the plant",
        "[[components]]\nname = \"residue\"\ntb_c = 560.0\nmolar_mass_kg_per_mol = 0.55\n\
         density_kg_per_m3 = 980.0\ncp_j_per_kg_k = 3200.0\n\n# --- the plant",
    );
    src = src.replace(
        "composition = { gas_oil = 1.0 }\n\n[nodes.feed_valve]",
        "composition = { gas_oil = 0.75, diesel = 0.2, residue = 0.05 }\n\n[nodes.feed_valve]",
    );
    assert!(
        src.contains("residue = 0.05"),
        "the feed carries the residue"
    );
    let table = r#"
[hydrocracking_cuts]
feed = ["gas_oil"]
distillate = { diesel = 1.0 }
naphtha = { heavy_naphtha = 1.0 }
gas = { light_ends = 1.0 }
"#;
    let mut engine = build(&on_cuts(&src, table)).unwrap();
    for _ in 0..600 {
        engine.tick().unwrap();
    }
    let snapshot = engine.snapshot();
    let names: Vec<&str> = snapshot.slate.iter().map(|c| c.name.as_str()).collect();
    let product = snapshot
        .edges
        .iter()
        .find(|e| e.name == "product_line")
        .unwrap()
        .stream
        .composition
        .fractions()
        .to_vec();
    let of = |cut: &str| product[names.iter().position(|n| *n == cut).unwrap()];
    assert!(of("gas_oil") < 0.75, "the gas oil cracks: {product:?}");
    assert!(
        of("heavy_naphtha") > 0.0 && of("light_ends") > 0.0,
        "{product:?}"
    );
    assert!(
        (of("residue") - 0.05).abs() < 1e-9,
        "the residue passes: {product:?}"
    );
}

#[test]
fn the_table_and_the_model_come_together() {
    let without_table = on_cuts(CALM, "");
    let e = build(&without_table).err().unwrap();
    assert!(e.contains("needs a [hydrocracking_cuts] table"), "{e}");

    let table_alone = format!("{CALM}\n{FOUR_LUMPS}");
    let e = build(&table_alone).err().unwrap();
    assert!(e.contains("would change nothing"), "{e}");

    let unknown = on_cuts(
        CALM,
        &FOUR_LUMPS.replace("gas = {", "residue = [\"vgo\"]\ngas = {"),
    );
    let e = build(&unknown).err().unwrap();
    assert!(e.contains("unknown field"), "{e}");

    let short = on_cuts(
        CALM,
        &FOUR_LUMPS.replace("naphtha = { naphtha = 1.0 }", "naphtha = { naphtha = 0.5 }"),
    );
    let e = build(&short).err().unwrap();
    assert!(e.contains("sum to 0.5"), "{e}");
}
