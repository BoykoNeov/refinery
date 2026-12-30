// drying-tick scan: many initial levels; reports the supply left on the tick that stops
use refinery_godot_ext::bridge::Session; use std::sync::atomic::{AtomicUsize,Ordering::SeqCst}; use std::time::Instant;
fn main(){let a:Vec<String>=std::env::args().collect();let base=std::fs::read_to_string(&a[1]).unwrap().replace("flow = \"newton\"",&format!("flow = \"{}\"",a[2]));
let n:usize=a[3].parse().unwrap();let next=AtomicUsize::new(0);let bad=AtomicUsize::new(0);let ran=AtomicUsize::new(0);let t0=Instant::now();
std::thread::scope(|sc|{for _ in 0..2{sc.spawn(||loop{let i=next.fetch_add(1,SeqCst);if i>=n||t0.elapsed().as_secs()>45{return}
let l=0.0100+0.0020*(i as f64*0.618034).fract();let src=base.replace("initial_level_m = 2.5\n",&format!("initial_level_m = {l}\n"));
let mut p=Session::new();assert_eq!(p.load_scenario(&src),"null");let g=p.node_id("gas_oil_pump");let d=p.node_id("feed_drum") as usize;let mut last=f64::NAN;
let mass=|p:&Session|{let v:serde_json::Value=serde_json::from_str(&p.snapshot_json()).unwrap();v["nodes"][d]["kind"]["mass"].as_f64().unwrap()};
ran.fetch_add(1,SeqCst);
for t in 1..=14{if t==2{p.apply_command_json(&format!(r#"{{"cmd":"set_pump_on","node":{g},"on":false}}"#));}
let m=mass(&p);let r=p.tick();if r!="null"{bad.fetch_add(1,SeqCst);println!("level {l:.5} tick {t}: supply {:.5} kg/s (before {:.4}) {}",m/0.5,last,&r[..r.len().min(130)]);break}last=m;}
});}});println!("{} ran, {} stopped, {:.0} s",ran.load(SeqCst),bad.load(SeqCst),t0.elapsed().as_secs_f64());}
