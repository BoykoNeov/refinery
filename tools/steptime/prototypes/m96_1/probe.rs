//! M96.1 (docs/DESIGN.md §95): the vent's pressure loop tuned. Each file given
//! runs one story: 2 % of light gas in over 1-6 min, a hot day (45 °C water) at
//! 11, back at 15, ordinary crude again at 18, a tenth of the water at 22, back
//! at 25, to 30 min. Release; four files at a time.
use refinery_godot_ext::bridge::Session;
use serde_json::Value;
const CRUDE: [f64; 6] = [0.08, 0.14, 0.16, 0.20, 0.14, 0.28];
fn run(file: &str) -> String {
    let mut plant = Session::new();
    let mut out = format!("{file}\n");
    let said = plant.load_scenario(&std::fs::read_to_string(file).unwrap());
    if said.contains("rror") { return out + &said + "\n"; }
    let crude = |p: &mut Session, x: f64| {
        let mut f: Vec<f64> = CRUDE.iter().map(|c| c * (1.0 - x)).collect();
        f.extend([x, 0.0, 0.0]);
        p.apply_command_json(&format!(r#"{{"cmd":"set_source_composition","node":0,"composition":{{"mass_fractions":{f:?}}}}}"#));
    };
    let water = |p: &mut Session, c: f64, flow: f64| {
        p.apply_command_json(&format!(r#"{{"cmd":"set_cooling_water_inlet","node":3,"temperature":{:?}}}"#, c + 273.15));
        p.apply_command_json(&format!(r#"{{"cmd":"set_cooling_water_flow","node":3,"flow":{flow:?}}}"#));
    };
    let g = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let (mut lo, mut hi, mut rev, mut last, mut before) = (9.0_f64, 0.0_f64, 0.0_f64, f64::NAN, f64::NAN);
    let (mut oil, mut olo, mut ohi) = (0.0, 9.0_f64, 0.0_f64);
    for tick in 1..=3600 {
        if (120..=720).contains(&tick) && tick % 20 == 0 { crude(&mut plant, 0.02 * (tick - 120) as f64 / 600.0); }
        match tick { 1320 => water(&mut plant, 45.0, 1000.0), 1800 => water(&mut plant, 35.0, 1000.0), 2160 => crude(&mut plant, 0.0),
            2640 => water(&mut plant, 35.0, 100.0), 3000 => water(&mut plant, 35.0, 1000.0), _ => {} }
        let said = plant.tick();
        if said.contains("rror") { return out + &format!("  STOPPED at {:.1} min: {said}\n", tick as f64 / 120.0); }
        let snap: Value = serde_json::from_str(&plant.snapshot_json()).unwrap();
        let c = &snap["nodes"][3]["column_operation"]["holdup"]["condenser"];
        let (d, o) = (g(&c["overhead"]["drum_pressure_pa"]) / 1e5, g(&c["off_gas"]["opening"]));
        lo = lo.min(d); hi = hi.max(d); olo = olo.min(o); ohi = ohi.max(o);
        oil += g(&c["off_gas"]["oil_kg_s"]) * 0.5;
        let step = d - last;
        if step * before < 0.0 { rev = rev.max(step.abs().min(before.abs())); }
        before = step; last = d;
        if tick % 240 == 0 {
            out += &format!("  {:4.0} min drum {d:.4} ({lo:.4}-{hi:.4}) vent {o:.3} ({olo:.3}-{ohi:.3}) {:.2} kg/s, {oil:.0} kg so far; free {:.2} psv {:.1}; reversal {:.0} Pa\n",
                tick as f64 / 120.0, g(&c["off_gas"]["oil_kg_s"]), g(&snap["nodes"][3]["kind"]["cascade"]["holdup"]["condenser"]["free_share"]), g(&snap["nodes"][3]["column_operation"]["relief"]["flow_kg_s"]), rev * 1e5);
            lo = 9.0; hi = 0.0; olo = 9.0; ohi = 0.0; rev = 0.0;
        }
    }
    out
}
fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| for _ in 0..4 { s.spawn(|| while let Some(f) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) { println!("{}", run(f)); }); });
}
