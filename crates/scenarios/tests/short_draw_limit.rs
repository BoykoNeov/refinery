//! M100: a product line that runs short while what it can deliver moves fast
//! (ledger B87, docs/DESIGN.md §100). The joined plant's gas oil pump stopped,
//! nothing climbs into its feed drum at 3.5 bar; then the crude column's cooling
//! cut, and its rising pressure begins to push some up unaided. On that tick the
//! draw ended 1.3e-9 of itself past its line's limit and the plant stopped.

use crate::hydrocracker_mixed_plant::{flow, node, plant, run};
use refinery_core::snapshot::Command;

const PLANT: &str = include_str!("../../../scenarios/crude_unit_hydrocracker_nitrogen_main.toml");

fn the_column_pushes_its_own_draw(solver: &str) {
    let mut engine = plant(PLANT, solver);
    run(&mut engine, 2);
    let pump = engine.graph.find_node("gas_oil_pump").unwrap();
    let column = engine.graph.find_node("column").unwrap();
    engine
        .apply(Command::SetPumpOn {
            node: pump,
            on: false,
        })
        .unwrap();
    let s = run(&mut engine, 1);
    assert_eq!(
        flow(&s, "gas_oil_to_drum"),
        0.0,
        "premise: short of the drum"
    );
    engine
        .apply(Command::SetCondenserCooling {
            node: column,
            on: false,
        })
        .unwrap();
    let mut pushed = 0;
    for tick in 0..90 {
        let s = engine
            .tick()
            .map(|_| engine.snapshot())
            .unwrap_or_else(|e| panic!("{solver}, tick {tick}: {e}"));
        let up = flow(&s, "gas_oil_to_drum");
        assert_eq!(
            up,
            flow(&s, "gas_oil_draw"),
            "the whole line carries one flow"
        );
        pushed += u32::from(up > 1.0);
    }
    assert!(pushed > 10, "premise: the column pushed it up, {pushed}");
    assert!(node(&engine.snapshot(), "column").pressure_pa > 2.0e5);
}

#[test]
fn slow_a_short_line_whose_limit_moves_newton() {
    the_column_pushes_its_own_draw("newton");
}

#[test]
fn slow_a_short_line_whose_limit_moves_simple() {
    the_column_pushes_its_own_draw("simple");
}
