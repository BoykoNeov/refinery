//! M92.4d — a hydrocracker's loop of gas and oil, closed (docs/DESIGN.md
//! §89.10): the two drafted M92.4 plants, and each with pipes so wide that
//! hardly any pressure is lost round the loop, on both solvers.

use refinery_core::snapshot::Snapshot;

const MIX_THEN_HEAT: &str =
    include_str!("../../../tools/steptime/prototypes/m92_4/hydrocracker_mixed.toml");
const HEAT_THEN_MIX: &str =
    include_str!("../../../tools/steptime/prototypes/m92_4/hydrocracker_mixed_hot_gas.toml");

/// The reactor circuit at 0.3 m and the gas side at 0.2: 0.6 bar round the loop
/// outside its valve.
fn wide(src: &str) -> String {
    let wider = src
        .replace("diameter_m = 0.2\n", "diameter_m = 0.3\n")
        .replace("\ndiameter_m = 0.15\n", "\ndiameter_m = 0.2\n");
    assert_ne!(wider, src);
    wider
}

/// `ticks` of the plant, with the most sweeps a tick after the first took.
fn run(src: &str, solver: &str, ticks: u32) -> (Snapshot, u32) {
    let src = src.replace("flow = \"newton\"", &format!("flow = \"{solver}\""));
    let file = refinery_scenarios::load_str(&src).unwrap();
    let mut engine = refinery_scenarios::build_engine(&file).unwrap();
    let mut most = 0;
    for tick in 0..ticks {
        engine
            .tick()
            .unwrap_or_else(|e| panic!("{solver}, tick {tick}: {e}"));
        if tick > 0 {
            most = most.max(engine.snapshot().solver.iterations);
        }
    }
    (engine.snapshot(), most)
}

fn the_solvers_agree(src: &str, ticks: u32, most_sweeps: u32) {
    let (game, sweeps) = run(src, "simple", ticks);
    let (newton, _) = run(src, "newton", ticks);
    println!("most sweeps after the first tick: {sweeps}");
    for (g, n) in game.nodes.iter().zip(&newton.nodes) {
        let (g_p, n_p) = (g.pressure_pa, n.pressure_pa);
        assert!((g_p / n_p - 1.0).abs() < 1e-6, "{}: {g_p} / {n_p}", n.name);
    }
    for (g, n) in game.edges.iter().zip(&newton.edges) {
        let (g_m, n_m) = (g.stream.mass_flow.value(), n.stream.mass_flow.value());
        assert!((g_m - n_m).abs() < 1e-3, "{}: {g_m} / {n_m}", n.name);
    }
    let recycle = newton
        .edges
        .iter()
        .find(|e| e.name == "discharge_line")
        .unwrap();
    assert!(recycle.stream.mass_flow.value() > 3.0, "the loop runs");
    assert!(sweeps <= most_sweeps, "{sweeps} sweeps");
}

#[test]
fn slow_mix_then_heat() {
    the_solvers_agree(MIX_THEN_HEAT, 30, 150);
}

#[test]
fn slow_heat_then_mix() {
    the_solvers_agree(HEAT_THEN_MIX, 30, 200);
}

/// 5 000 sweeps and no answer before M92.4d: the groups' shifts were halved
/// away and never tried again.
#[test]
fn slow_mix_then_heat_with_hardly_any_pressure_drop() {
    the_solvers_agree(&wide(MIX_THEN_HEAT), 10, 1000);
}

#[test]
fn slow_heat_then_mix_with_hardly_any_pressure_drop() {
    the_solvers_agree(&wide(HEAT_THEN_MIX), 10, 1000);
}
