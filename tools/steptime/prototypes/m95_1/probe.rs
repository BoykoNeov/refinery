//! M95.1 (docs/DESIGN.md §94): the joined plant's drum letting vapour go. The
//! crude turned lighter while it runs, as M95.0's probe had it, and the drum's
//! other upsets.
//!
//! A crate of its own (`refinery-godot-ext`, `serde_json`), release; arguments:
//! the scenario file, then the minutes a case runs (default 40), then `only` a
//! case whose name holds this. At 1 min the crude takes the light gas in over 5
//! min; at 20 min, where a case says so, the cooling water changes.

use refinery_godot_ext::bridge::Session;
use serde_json::Value;

const CRUDE: [f64; 6] = [0.08, 0.14, 0.16, 0.20, 0.14, 0.28];
const NAMES: [&str; 9] = ["l_naphtha", "h_naphtha", "kero", "diesel", "gasoil", "residue", "light", "h2", "n2"];

struct Case { name: &'static str, gas: f64, water: Option<(f64, f64)>, back: bool }

fn run(toml: &str, case: &Case, minutes: i64) -> String {
    let mut plant = Session::new();
    let mut out = format!("{}\n", case.name);
    let said = plant.load_scenario(toml);
    if said.contains("rror") { return out + &said + "\n"; }
    let crude = |plant: &mut Session, x: f64| {
        let mut f: Vec<f64> = CRUDE.iter().map(|c| c * (1.0 - x)).collect();
        f.extend([x, 0.0, 0.0]);
        plant.apply_command_json(&format!(
            r#"{{"cmd":"set_source_composition","node":0,"composition":{{"mass_fractions":{f:?}}}}}"#))
    };
    let water = |plant: &mut Session, c: f64, flow: f64| {
        plant.apply_command_json(&format!(r#"{{"cmd":"set_cooling_water_inlet","node":3,"temperature":{:?}}}"#, c + 273.15));
        plant.apply_command_json(&format!(r#"{{"cmd":"set_cooling_water_flow","node":3,"flow":{flow:?}}}"#));
    };
    let (mut last, mut swing, mut most) = (f64::NAN, 0.0_f64, 0.0_f64);
    let mut before = f64::NAN;
    let started = std::time::Instant::now();
    for tick in 1..=(minutes * 120) {
        if (120..=720).contains(&tick) && tick % 20 == 0 && case.gas > 0.0 {
            crude(&mut plant, case.gas * (tick - 120) as f64 / 600.0);
        }
        if let (2400, Some((c, flow))) = (tick, case.water) { water(&mut plant, c, flow); }
        if case.back && tick == 3600 { crude(&mut plant, 0.0); water(&mut plant, 35.0, 1000.0); }
        let said = plant.tick();
        if said.contains("rror") || said.contains("\"ok\":false") {
            return out + &format!("  STOPPED at {:.1} min: {said}\n", tick as f64 / 120.0);
        }
        if tick % 480 != 0 && tick % 4 > 2 { continue; }
        let snap: Value = serde_json::from_str(&plant.snapshot_json()).unwrap();
        let n = &snap["nodes"][3];
        let (o, st) = (&n["column_operation"], &n["kind"]["cascade"]["holdup"]["state"]);
        let c = &o["holdup"]["condenser"];
        let g = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        let drum = g(&st["drum_pressure"]) / 1e5;
        most = most.max(drum);
        // Tick-to-tick reversals of the drum's pressure: ringing.
        let step = drum - last;
        if step * before < 0.0 { swing = swing.max(step.abs().min(before.abs())); }
        before = step; last = drum;
        if tick % 480 == 0 {
            let vent = snap["edges"].as_array().unwrap().iter().find(|e| e["name"] == "drum_vent_flare_line").unwrap();
            let parts: Vec<String> = vent["stream"]["composition"]["mass_fractions"].as_array().unwrap().iter().zip(NAMES)
                .filter(|(w, _)| g(w) > 0.002).map(|(w, n)| format!("{n} {:.2}", g(w))).collect();
            out += &format!(
                "  {:5.1} min drum {:.3} bar {:5.1} C top {:.3}; vent {:.2} kg/s open {:.2} [{}]; light in drum {:.4}; duty {:.1}/{:.1} MW free {:.2} psv {:.2} N2 {:.2} kg flood {:.2} naphtha level {:.2}\n",
                tick as f64 / 120.0, drum, g(&st["drum_temperature"]) - 273.15, g(&st["column_pressure"]) / 1e5,
                g(&c["off_gas"]["oil_kg_s"]), g(&c["off_gas"]["opening"]), parts.join(" "),
                g(&st["drum_composition"]["mass_fractions"][6]),
                g(&n["column_duty"]["condenser_w"]) / 1e6, g(&c["capacity_w"]) / 1e6,
                g(&n["kind"]["cascade"]["holdup"]["condenser"]["free_share"]), g(&o["relief"]["flow_kg_s"]),
                g(&c["make_up_gas"]["held_kg"]), g(&o["trays"][0]["flood_fraction"]), g(&o["holdup"]["drum_level"]));
        }
    }
    out + &format!("  most {most:.3} bar, worst tick-to-tick reversal {:.1} Pa, {:.0} s\n", swing * 1e5, started.elapsed().as_secs_f64())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let toml = std::fs::read_to_string(&args[1]).unwrap();
    let minutes = args.get(2).map_or(40, |s| s.parse().unwrap());
    let only = args.get(3).cloned().unwrap_or_default();
    let c = |name, gas, water, back| Case { name, gas, water, back };
    let cases: Vec<Case> = vec![
        c("light 2 %", 0.02, None, false), c("light 1 %", 0.01, None, false), c("light 0.5 %", 0.005, None, false),
        c("light 1 %, half the water at 20", 0.01, Some((35.0, 500.0)), false),
        c("light 2 %, water 35 to 25 C at 20", 0.02, Some((25.0, 1000.0)), false),
        c("ordinary crude, 100 kg/s of water at 20, back at 30", 0.0, Some((35.0, 100.0)), true),
        c("light 2 % and 45 C water at 20, both back at 30", 0.02, Some((45.0, 1000.0)), true),
        c("light 3 %", 0.03, None, false),
    ].into_iter().filter(|c| c.name.contains(&only)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| for _ in 0..4 { s.spawn(|| while let Some(case) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) {
        println!("{}", run(&toml, case, minutes));
    }); });
}
