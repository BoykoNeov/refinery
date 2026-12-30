// strip <newton|simple> <baseline.json> <jobs> [stems...]: every plant 6000 ticks, fingerprinted as the corpus
// does but with `alarms` emptied; must equal the baseline. Also which plants raised anything.
use std::sync::{Arc, Mutex};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let base: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[2]).unwrap()).unwrap();
    let rows = base.as_array().or(base["rows"].as_array()).unwrap().clone();
    let q = Arc::new(Mutex::new(rows)); let solver = a[1].clone(); let only = a[4..].to_vec();
    let bad = Arc::new(Mutex::new(0)); 
    let hs: Vec<_> = (0..a[3].parse::<usize>().unwrap()).map(|_| { let (q, solver, only, bad) = (q.clone(), solver.clone(), only.clone(), bad.clone()); std::thread::spawn(move || loop {
        let Some(r) = q.lock().unwrap().pop() else { break };
        let name = r["name"].as_str().unwrap().to_string();
        if !only.is_empty() && !only.contains(&name) { continue }
        let src = std::fs::read_to_string(format!("scenarios/{name}.toml")).unwrap();
        let mut f = refinery_scenarios::load_str(&src).unwrap(); f.fidelity.flow = solver.clone().into();
        let mut e = refinery_scenarios::build_engine(&f).unwrap();
        let (mut h, mut raised) = (0xcbf29ce484222325u64, 0);
        for _ in 0..6000 { e.tick().unwrap(); let mut s = e.snapshot(); if !s.alarms.is_empty() { raised += 1; s.alarms.clear(); }
            let mut b = serde_json::to_vec(&s).unwrap(); b.push(b'\n');
            for x in b { h ^= u64::from(x); h = h.wrapping_mul(0x100000001b3); } }
        let same = format!("{h:016x}") == r["fingerprint"].as_str().unwrap();
        if !same { *bad.lock().unwrap() += 1; }
        println!("{} {name} ticks with an alarm: {raised}", if same { "same" } else { "DIFFERS" });
    })}).collect();
    for h in hs { h.join().unwrap(); }
    println!("differ: {}", bad.lock().unwrap());
}
