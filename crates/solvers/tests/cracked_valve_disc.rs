//! A check valve ahead of a nearly shut valve (M45.1, docs/DESIGN.md §50).
//!
//! A pump — here a 5 bar header — feeds a check valve, 1 m of pipe, and a valve
//! cracked open, as a level loop leaves its fill valve when it starts opening
//! from shut. The game solver's node step on the valve's node sees only the
//! valve's tiny slope while the disc is shut, so the Newton step is hundreds of
//! times too long and lands where the disc is wide open; the line search's 1/256
//! still overshoots, every step is refused, and the node crawls. Before M45.1
//! the solve diverged at 5 000 sweeps with the valve 0.001% open, and took 208
//! with it 0.015% open; on the M30 demo every opening up to 0.3% diverged and 1%
//! took 2 681 sweeps. Now the node's own equation is solved on the bracket.
//!
//! Newton is the reference here: both fidelities solve one fixed point, and the
//! game solver must land on Newton's flow. Newton itself did not solve one of
//! these cases until M49 (ledger A21, docs/DESIGN.md §54).

use refinery_core::components::{Composition, Slate};
use refinery_core::error::SimError;
use refinery_core::graph::{EdgeId, LeakRole, Node, NodeKind, Pipe, PlantGraph};
use refinery_core::traits::{FlowSolver, HydraulicSolution};
use refinery_core::units::*;
use refinery_solvers::{NewtonFlowSolver, SimpleFlowSolver};

fn node(name: &str, kind: NodeKind) -> Node {
    Node {
        name: name.into(),
        kind,
        heat_input: Watt(0.0),
    }
}

/// `length_m` of 100 mm line, level.
fn pipe(name: &str, length_m: f64) -> Pipe {
    Pipe {
        name: name.into(),
        length: Meter(length_m),
        diameter: Meter(0.1),
        friction_factor: 0.02,
        elevation_change: Meter(0.0),
        leak: LeakRole::None,
        ambient_ua: WattPerKelvin::ZERO,
        stream: refinery_core::stream::Stream::stagnant(1, T_AMBIENT, P_ATM),
    }
}

/// The disc's coefficient at full lift, SI; the valve's is a quarter of it.
const DISC_CV: f64 = 200.0 / 3600.0 / 10.0;

/// 5 bar header → 30 m → disc (`band_pa` from shut to full lift) → 1 m → valve
/// at `opening` → 20 m → 1 bar sink: the M30 demo's discharge, cut to its parts.
fn cracked(opening: f64, band_pa: f64) -> PlantGraph {
    let mut g = PlantGraph::new();
    let header = g.add_node(node(
        "header",
        NodeKind::Source {
            pressure: Pascal(5.0e5),
            temperature: T_AMBIENT,
            composition: Composition::pure(1, 0),
        },
    ));
    let disc = g.add_node(node(
        "disc",
        NodeKind::CheckValve {
            cv_max: DISC_CV,
            full_open: Pascal(band_pa),
            x_t: None,
        },
    ));
    let valve = g.add_node(node(
        "valve",
        NodeKind::Valve {
            cv_max: DISC_CV / 4.0,
            opening,
            x_t: None,
        },
    ));
    let out = g.add_node(node(
        "out",
        NodeKind::Sink {
            pressure: Pascal(1.0e5),
            temperature: T_AMBIENT,
            composition: Composition::pure(1, 0),
        },
    ));
    g.add_pipe(header, disc, pipe("to_disc", 30.0));
    g.add_pipe(disc, valve, pipe("disc_out", 1.0));
    g.add_pipe(valve, out, pipe("valve_out", 20.0));
    g
}

fn solve(solver: &mut dyn FlowSolver, g: &PlantGraph) -> Result<HydraulicSolution, SimError> {
    solver.solve(g, &Slate::water_only(), &Default::default(), Seconds(1.0))
}

/// One flow through the chain, read off its last pipe.
fn chain_flow(solution: &HydraulicSolution) -> f64 {
    *solution
        .edge_mass_flow
        .values()
        .last()
        .expect("the chain has pipes")
}

/// **The game solver lands on Newton's answer, in a handful of sweeps, at every
/// opening from cracked to a tenth** — three disc bands: the M30 demo's 0.015
/// bar, ten times it and a tenth of it. The flow climbs four decades over the
/// openings; the sweep count stays under ten, and Newton's under its cap.
#[test]
fn a_cracked_valve_behind_a_disc_solves_on_both_fidelities() {
    for band in [1.5e2, 1.5e3, 1.5e4] {
        for opening in [1e-5, 1.5e-4, 1e-3, 1e-2, 0.1] {
            let g = cracked(opening, band);
            let label = format!("opening {opening}, band {band} Pa");
            let game = solve(&mut SimpleFlowSolver::default(), &g)
                .unwrap_or_else(|e| panic!("{label}: the game solver must solve: {e}"));
            assert!(
                game.diagnostics.iterations < 10,
                "{label}: {} sweeps",
                game.diagnostics.iterations
            );
            let reference = solve(&mut NewtonFlowSolver::default(), &g)
                .unwrap_or_else(|e| panic!("{label}: Newton must solve: {e}"));
            assert!(
                reference.diagnostics.iterations < 50,
                "{label}: {} Newton iterations",
                reference.diagnostics.iterations
            );
            let (a, b) = (chain_flow(&game), chain_flow(&reference));
            assert!(
                (a - b).abs() <= 1e-6 * b.abs().max(1e-3),
                "{label}: the game solver's {a} kg/s against Newton's {b}"
            );
        }
    }
}

/// **Newton answers the valve 1% open behind the demo's narrow band** (ledger
/// A21, closed by M49). Its second step used to carry the disc from wide open to
/// shut in one move — both nodes above the header, the disc's slope gone from the
/// Jacobian — and Armijo accepted it, because a shut disc hides the reverse flow
/// that makes the mirror step bad everywhere else. From there the cracked valve's
/// slope alone set the step, 1/256 of it still threw the disc wide open, and the
/// line search gave up at about 51 kg/s. The game solver's answer is 8.695 kg/s.
#[test]
fn newton_answers_a_valve_1_percent_open_behind_a_narrow_disc() {
    let g = cracked(1e-2, 1.5e3);
    let newton = solve(&mut NewtonFlowSolver::default(), &g)
        .unwrap_or_else(|e| panic!("Newton must answer A21's case: {e}"));
    let game = solve(&mut SimpleFlowSolver::default(), &g).expect("the game solver answers it");
    let (a, b) = (chain_flow(&game), chain_flow(&newton));
    assert!((b - 8.695).abs() < 1e-3, "Newton's {b} kg/s");
    assert!(
        (a - b).abs() <= 1e-6 * b,
        "the game solver's {a} kg/s against Newton's {b}"
    );
}

/// A separator's letdown: 150 bar header → valve (Kv 12) at `opening` → disc
/// (Kv 100, 0.1 bar to full lift) → a receiver at 10 bar, the joined plant's
/// product line (M91.6, docs/DESIGN.md §88.6). `charge` is the opening of a
/// valve on a second line beside it, 194 bar into 150 bar.
fn letdown(opening: f64, charge: f64) -> PlantGraph {
    let fixed = |pressure: f64, source: bool| {
        let (pressure, temperature) = (Pascal(pressure), T_AMBIENT);
        let composition = Composition::pure(1, 0);
        if source {
            NodeKind::Source {
                pressure,
                temperature,
                composition,
            }
        } else {
            NodeKind::Sink {
                pressure,
                temperature,
                composition,
            }
        }
    };
    let valve = |kv: f64, opening: f64| NodeKind::Valve {
        cv_max: kv / 3600.0 / 1e5_f64.sqrt() * 1e3_f64.sqrt(),
        opening,
        x_t: None,
    };
    let mut g = PlantGraph::new();
    let separator = g.add_node(node("separator", fixed(150e5, true)));
    let letdown = g.add_node(node("letdown", valve(12.0, opening)));
    let disc = g.add_node(node(
        "product_check",
        NodeKind::CheckValve {
            cv_max: 100.0 / 3600.0 / 1e5_f64.sqrt() * 1e3_f64.sqrt(),
            full_open: Pascal(1.0e4),
            x_t: None,
        },
    ));
    let product = g.add_node(node("product", fixed(10e5, false)));
    g.add_pipe(separator, letdown, pipe("liquid_line", 10.0));
    g.add_pipe(letdown, disc, pipe("letdown_line", 10.0));
    g.add_pipe(disc, product, pipe("product_line", 10.0));
    let pump = g.add_node(node("pump", fixed(194e5, true)));
    let charge_valve = g.add_node(node("charge", valve(30.0, charge)));
    let mix = g.add_node(node("mix", fixed(150e5, false)));
    g.add_pipe(pump, charge_valve, pipe("charge_discharge", 10.0));
    g.add_pipe(charge_valve, mix, pipe("charge_inlet", 10.0));
    g
}

/// The letdown opening from shut, at every opening from 1e-6 to 1, after a tick
/// with it shut: the disc stands shut at the warm start and the linear model
/// raises its inlet by the separator's whole pressure. The reactor screen's
/// joined plant met it four ticks after its charge was restarted, and Newton
/// stopped the plant (M91.6, docs/DESIGN.md §88.6). A scan, because which
/// openings failed depended on where the line had been left.
#[test]
fn newton_opens_a_letdown_behind_a_shut_disc_at_every_opening() {
    let slate = Slate::water_only();
    let mut refused = Vec::new();
    for charge in [0.0, 0.0184, 0.3] {
        for before in [1e-4, 3e-3, 0.3] {
            for step in 0..=300 {
                let opening = 1e-6 * 10f64.powf(f64::from(step) / 50.0);
                let mut solver = NewtonFlowSolver::default();
                let mut solve =
                    |g: &PlantGraph| solver.solve(g, &slate, &Default::default(), Seconds(0.5));
                solve(&letdown(before, 0.7 * charge)).expect("the line flowing");
                solve(&letdown(0.0, 0.7 * charge)).expect("the letdown shut");
                match solve(&letdown(opening, charge)) {
                    Ok(solution) => {
                        let flow = |edge| solution.edge_mass_flow[&EdgeId(edge)];
                        // Pipes 0, 1 and 2 are the letdown's, in series.
                        assert!(flow(0) > 0.0, "opening {opening:e}: product leaves");
                        assert!(
                            (flow(0) - flow(2)).abs() <= 1e-6 + 1e-6 * flow(0),
                            "opening {opening:e}: {} kg/s in, {} out",
                            flow(0),
                            flow(2)
                        );
                    }
                    Err(e) => refused.push(format!("{opening:.2e} from {before}: {e}")),
                }
            }
        }
    }
    assert!(
        refused.is_empty(),
        "{} of 2709 refused, the first {}",
        refused.len(),
        refused[0]
    );
}
