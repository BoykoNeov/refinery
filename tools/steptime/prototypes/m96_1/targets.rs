//! M96.1 (docs/DESIGN.md §95): what the vent lets go at each target, the crude
//! turned to the light gas over 1-6 min, read at 40 min. Release.
use refinery_godot_ext::bridge::Session;
use serde_json::Value;
fn run(toml: &str, gas: f64, bar: f64) -> String {
    let mut p = Session::new();
    assert_eq!(p.load_scenario(toml), "null");
    p.apply_command_json(&format!(r#"{{"cmd":"set_setpoint","loop_id":9,"value":{{"variable":"pressure","pa":{:?}}}}}"#, bar * 1e5));
    for tick in 1..=4800 {
        if (120..=720).contains(&tick) && tick % 20 == 0 {
            let x = gas * (tick - 120) as f64 / 600.0;
            let mut f: Vec<f64> = [0.08, 0.14, 0.16, 0.20, 0.14, 0.28].iter().map(|c| c * (1.0 - x)).collect();
            f.extend([x, 0.0, 0.0]);
            p.apply_command_json(&format!(r#"{{"cmd":"set_source_composition","node":0,"composition":{{"mass_fractions":{f:?}}}}}"#));
        }
        let said = p.tick();
        if said != "null" { return format!("light {:.1} % target {bar}: STOPPED at {tick}: {said}", gas * 100.0); }
    }
    let s: Value = serde_json::from_str(&p.snapshot_json()).unwrap();
    let c = &s["nodes"][3]["column_operation"]["holdup"]["condenser"];
    let e = |n: &str| s["edges"].as_array().unwrap().iter().find(|e| e["name"] == n).unwrap().clone();
    let g = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let (v, n) = (e("drum_vent_flare_line"), e("naphtha_draw"));
    format!("light {:.1} % target {bar:.2}: drum {:.4} bar {:.1} C, top {:.3}, vent {:.3} open, off-gas {:.3} kg/s, light gas {:.0} % of it; naphtha {:.2} kg/s",
        gas * 100.0, g(&c["overhead"]["drum_pressure_pa"]) / 1e5, g(&c["off_gas"]["temperature_k"]) - 273.15, g(&c["pressure_pa"]) / 1e5,
        g(&c["off_gas"]["opening"]), g(&c["off_gas"]["oil_kg_s"]), g(&v["stream"]["composition"]["mass_fractions"][6]) * 100.0, g(&n["stream"]["mass_flow"]))
}
fn main() {
    let toml = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let cases: Vec<(f64, f64)> = [0.01, 0.02, 0.03].iter().flat_map(|g| [1.25, 1.30, 1.40, 1.60].map(|b| (*g, b))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| for _ in 0..2 { s.spawn(|| while let Some((g, b)) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) { println!("{}", run(&toml, *g, *b)); }); });
}
