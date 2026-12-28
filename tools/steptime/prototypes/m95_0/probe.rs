//! M95.0 (plan Level 2.0, docs/DESIGN.md §93): the joined plant as built, its
//! crude turned lighter while it runs. No engine change: the light gas is the
//! slate's own `light_ends` cut (-10 °C), a liquid like the rest.
//!
//! A crate of its own (`refinery-godot-ext`, `serde_json`), release; argument:
//! crude_unit_hydrocracker_nitrogen.toml. At 1 min the crude takes the light
//! gas in over 5 min; at 20 min, where a case says so, the cooling water changes.

use refinery_godot_ext::bridge::Session;
use serde_json::Value;

const CRUDE: [f64; 6] = [0.08, 0.14, 0.16, 0.20, 0.14, 0.28];

fn run(toml: &str, gas: f64, water: Option<(f64, f64)>) -> String {
    let mut plant = Session::new();
    let mut out = format!("light gas {:.1} %, water {water:?}\n", gas * 100.0);
    out += &format!("  load {}\n", plant.load_scenario(toml));
    for tick in 1..=(40 * 120) {
        if tick >= 120 && tick <= 720 && tick % 20 == 0 {
            let x = gas * (tick - 120) as f64 / 600.0;
            let mut f: Vec<f64> = CRUDE.iter().map(|c| c * (1.0 - x)).collect();
            f.extend([x, 0.0, 0.0]);
            let said = plant.apply_command_json(&format!(
                r#"{{"cmd":"set_source_composition","node":0,"composition":{{"mass_fractions":{f:?}}}}}"#
            ));
            if tick == 720 || said.contains("rror") {
                out += &format!("  composition: {said}\n");
            }
        }
        if let (2400, Some((c, flow))) = (tick, water) {
            let a = plant.apply_command_json(&format!(
                r#"{{"cmd":"set_cooling_water_inlet","node":3,"temperature":{:?}}}"#, c + 273.15
            ));
            let b = plant.apply_command_json(&format!(
                r#"{{"cmd":"set_cooling_water_flow","node":3,"flow":{flow:?}}}"#
            ));
            out += &format!("  water: {a} {b}\n");
        }
        let said = plant.tick();
        if said.contains("rror") || said.contains("\"ok\":false") {
            return out + &format!("  STOPPED at {:.1} min: {said}\n", tick as f64 / 120.0);
        }
        if tick % 480 == 0 || (tick > 120 && tick < 1200 && tick % 240 == 0) {
            let snap: Value = serde_json::from_str(&plant.snapshot_json()).unwrap();
            let n = &snap["nodes"][3];
            let (o, st) = (&n["column_operation"], &n["kind"]["cascade"]["holdup"]["state"]);
            let c = &o["holdup"]["condenser"];
            let g = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
            out += &format!(
                "  {:5.1} min drum {:.3} bar {:6.1} C, top {:.3} bar, gas in drum {:.4}, duty {:.1} of {:.1} MW, free {:.3}, psv {:.2} kg/s, N2 {:.2} kg, flood {:.3}, distillate {:.2}, level {:.2}\n",
                tick as f64 / 120.0, g(&st["drum_pressure"]) / 1e5, g(&st["drum_temperature"]) - 273.15,
                g(&st["column_pressure"]) / 1e5, g(&st["drum_composition"]["mass_fractions"][6]),
                g(&n["column_duty"]["condenser_w"]) / 1e6, g(&c["capacity_w"]) / 1e6,
                g(&n["kind"]["cascade"]["holdup"]["condenser"]["free_share"]), g(&o["relief"]["flow_kg_s"]),
                g(&c["make_up_gas"]["held_kg"]), g(&o["trays"][0]["flood_fraction"]),
                g(&st["settled_distillate"]), g(&o["holdup"]["drum_level"]),
            );
        }
    }
    out
}

fn main() {
    let toml = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let cases = [(0.005, None), (0.01, None), (0.02, None), (0.0, Some((35.0, 500.0))), (0.01, Some((35.0, 500.0))), (0.02, Some((25.0, 1000.0)))];
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| while let Some(&(gas, water)) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) {
                print!("{}", run(&toml, gas, water));
            });
        }
    });
}
