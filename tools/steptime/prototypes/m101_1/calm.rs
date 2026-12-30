// probe <ticks> <max seconds per plant> <plants...>: each plant untouched; every alarm's
// first tick, ticks standing, times raised. Then ms/tick and ms per snapshot().
use refinery_core::alarms::AlarmPoint;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let ticks: u64 = a[1].parse().unwrap();
    let cap: f64 = a[2].parse().unwrap();
    let q = Arc::new(Mutex::new(a[3..].to_vec()));
    let hs: Vec<_> = (0..4).map(|_| { let q = q.clone(); std::thread::spawn(move || loop {
        let Some(p) = q.lock().unwrap().pop() else { break };
        run(&p, ticks, cap);
    })}).collect();
    for h in hs { h.join().unwrap(); }
}
fn run(p: &str, ticks: u64, cap: f64) {
    let src = std::fs::read_to_string(p).unwrap();
    let mut e = refinery_scenarios::build_engine(&refinery_scenarios::load_str(&src).unwrap()).unwrap();
    let mut seen: BTreeMap<String, (u64, u64, u64, u64)> = BTreeMap::new();
    let (mut tick_s, mut snap_s, mut n) = (0.0, 0.0, 0);
    let t0 = Instant::now();
    while n < ticks && t0.elapsed().as_secs_f64() < cap {
        let t = Instant::now(); e.tick().unwrap(); tick_s += t.elapsed().as_secs_f64();
        let t = Instant::now(); let s = e.snapshot(); snap_s += t.elapsed().as_secs_f64();
        n += 1;
        for al in &s.alarms {
            let name = match al.at {
                AlarmPoint::Node(id) => s.nodes.iter().find(|x| x.id == id).unwrap().name.clone(),
                AlarmPoint::Pipe(id) => s.edges.iter().find(|x| x.id == id).unwrap().name.clone(),
                AlarmPoint::Loop(id) => s.controls.iter().find(|x| x.id == id).unwrap().name.clone(),
                AlarmPoint::Trip(id) => s.trips.iter().find(|x| x.id == id).unwrap().name.clone(),
            };
            let r = seen.entry(format!("{:?} {:?} {name}", al.severity, al.kind)).or_insert((n, 0, 0, 0));
            r.1 += 1; r.3 = n; if al.since_tick == n { r.2 += 1; }
        }
    }
    let mut o = format!("{} n={n} tick={:.3}ms snap={:.3}ms\n", p.rsplit('/').next().unwrap(), tick_s*1e3/n as f64, snap_s*1e3/n as f64);
    for (k, v) in seen { o += &format!("    {k}: first {} last {} on {} raised {}\n", v.0, v.3, v.1, v.2); }
    print!("{o}");
}
