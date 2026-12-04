//! M89.3 — the spare-capacity trial (DESIGN §86.3): the plant before its
//! feed loops (M89.1's fixture with M89.2's water, `controlled(m, 8, 30)`),
//! water faults from rest for five minutes at margins 0.05–0.25. Not
//! compiled: to run, add it to `crates/scenarios/tests/suite.rs` as a module
//! and run `cargo test -p refinery-scenarios --test suite m89_3_trial:: -- --nocapture`
//! at below-normal priority. The table it printed is §86.3's.

use refinery_core::engine::Engine;
use refinery_core::snapshot::Command;
use refinery_core::units::{Kelvin, KgPerSec};

use crate::column_empty::{engine_of, reading, run};
use crate::column_pressure_control::controlled;
use crate::column_relief::SET;

const T_IN: f64 = 308.15;
const WATER: f64 = 1000.0;

fn plant(margin: f64, flow_solver: &str) -> String {
    let src = controlled(margin, 8.0, 30.0, "auto");
    let old = "coolant_c = 35.0,";
    assert!(src.contains(old));
    let src = src.replace(
        old,
        &format!("coolant_c = 35.0, water_flow_kg_per_s = {WATER},"),
    );
    let src = src.replace("flow = \"newton\"", &format!("flow = \"{flow_solver}\""));
    assert!(src.contains(&format!("flow = \"{flow_solver}\"")));
    src
}

fn pressure(engine: &Engine) -> f64 {
    reading(&engine.snapshot()).condenser.unwrap().pressure_pa
}

fn output(engine: &Engine) -> f64 {
    engine.snapshot().controls[0].output
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    Warmer(f64),
    Flow(f64),
}

fn apply(engine: &mut Engine, fault: Fault) {
    let node = engine.graph.find_node("column").unwrap();
    let cmd = match fault {
        Fault::Warmer(k) => Command::SetCoolingWaterInlet {
            node,
            temperature: Kelvin(T_IN + k),
        },
        Fault::Flow(share) => Command::SetCoolingWaterFlow {
            node,
            flow: KgPerSec(WATER * share),
        },
    };
    engine.apply(cmd).unwrap();
}

fn sweep(margin: f64, solver: &str, faults: &[Fault]) {
    for &fault in faults {
        let mut engine = engine_of(&plant(margin, solver)).unwrap();
        run(&mut engine, 100);
        apply(&mut engine, fault);
        let mut peak = SET;
        let mut p60 = 0.0;
        let mut pinned_at = None;
        for tick in 1..=3000 {
            run(&mut engine, 1);
            let p = pressure(&engine);
            peak = peak.max(p);
            if tick == 600 {
                p60 = p;
            }
            if pinned_at.is_none() && output(&engine) >= 0.9999 {
                pinned_at = Some(tick);
            }
        }
        let p = pressure(&engine);
        let u = output(&engine);
        let label = if p >= 3.52e5 {
            "RELIEF"
        } else if u < 0.9999 && (p - SET).abs() < 100.0 {
            "held"
        } else if u >= 0.9999 {
            "beaten"
        } else {
            "trimming"
        };
        println!(
            "TRIAL {solver} margin {margin:.2} {fault:?}: {label} | peak {:.4} bar, 60s {:.4}, 5min {:.4} bar, output {u:.4}, pinned at {:?} s",
            peak / 1e5,
            p60 / 1e5,
            p / 1e5,
            pinned_at.map(|t| t as f64 / 10.0)
        );
    }
}

const FAULTS: [Fault; 10] = [
    Fault::Warmer(5.0),
    Fault::Warmer(10.0),
    Fault::Warmer(15.0),
    Fault::Warmer(20.0),
    Fault::Warmer(30.0),
    Fault::Flow(0.75),
    Fault::Flow(0.5),
    Fault::Flow(0.25),
    Fault::Flow(0.10),
    Fault::Flow(0.05),
];

#[test]
fn trial_m05() {
    sweep(0.05, "newton", &FAULTS);
}
#[test]
fn trial_m10() {
    sweep(0.10, "newton", &FAULTS);
}
#[test]
fn trial_m15() {
    sweep(0.15, "newton", &FAULTS);
}
#[test]
fn trial_m20() {
    sweep(0.20, "newton", &FAULTS);
}
#[test]
fn trial_m25() {
    sweep(0.25, "newton", &FAULTS);
}

#[test]
fn trial_simple_m15() {
    sweep(0.15, "simple", &FAULTS);
}
#[test]
fn trial_simple_m20() {
    sweep(0.20, "simple", &FAULTS);
}
