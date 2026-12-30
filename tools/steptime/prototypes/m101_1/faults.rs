// faults <minutes>: one fault each at tick 120 on the joined plant; every alarm raised (+) and cleared (-).
use refinery_core::alarms::*;
use refinery_core::snapshot::Snapshot;
use std::sync::{Arc, Mutex};
fn name(s: &Snapshot, at: AlarmPoint) -> String { match at {
    AlarmPoint::Node(i) => s.nodes.iter().find(|x| x.id == i).unwrap().name.clone(),
    AlarmPoint::Pipe(i) => s.edges.iter().find(|x| x.id == i).unwrap().name.clone(),
    AlarmPoint::Loop(i) => s.controls.iter().find(|x| x.id == i).unwrap().name.clone(),
    AlarmPoint::Trip(i) => s.trips.iter().find(|x| x.id == i).unwrap().name.clone(),
}}
fn main() {
    let min: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let c = |s: &str| s.to_string();
    let faults: Vec<(&str, Vec<String>)> = vec![
        ("main lost", vec![c("{'cmd':'set_reservoir_pressure','node':@nitrogen_main,'pressure':101325.0}")]),
        ("main lost, vent open", vec![c("{'cmd':'set_controller_mode','loop_id':11,'mode':'manual'}"), c("{'cmd':'set_valve_opening','node':@blanket_vent,'opening':1.0}"), c("{'cmd':'set_reservoir_pressure','node':@nitrogen_main,'pressure':101325.0}")]),
        ("gas oil pump stopped", vec![c("{'cmd':'set_pump_on','node':@gas_oil_pump,'on':false}")]),
        ("cooling lost", vec![c("{'cmd':'set_condenser_cooling','node':@column,'on':false}")]),
        ("charge pump stopped", vec![c("{'cmd':'set_pump_on','node':@charge_pump,'on':false}")]),
        ("crude halved", vec![c("{'cmd':'set_setpoint','loop_id':1,'value':{'variable':'flow','kg_per_s':51.8}}")]),
        ("compressor stopped", vec![c("{'cmd':'set_pump_on','node':@compressor,'on':false}")]),
    ];
    let q = Arc::new(Mutex::new(faults.into_iter().rev().map(|(a, b)| (a.to_string(), b)).collect::<Vec<_>>()));
    let hs: Vec<_> = (0..4).map(|_| { let q = q.clone(); std::thread::spawn(move || loop {
        let Some((f, cmds)) = q.lock().unwrap().pop() else { break };
        let src = std::fs::read_to_string("scenarios/crude_unit_hydrocracker_nitrogen_main.toml").unwrap();
        let mut e = refinery_scenarios::build_engine(&refinery_scenarios::load_str(&src).unwrap()).unwrap();
        let mut o = format!("== {f}\n");
        let mut was: Vec<(AlarmPoint, AlarmKind)> = vec![];
        for t in 1..=(120 + min * 120) {
            if t == 121 { for cmd in &cmds {
                let mut j = cmd.replace('\'', "\"");
                while let Some(i) = j.find('@') { let end = i + 1 + j[i+1..].find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap();
                    let Some(id) = e.graph.find_node(&j[i+1..end]) else { panic!("{}: {:?}", &j[i..end], e.snapshot().nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>()) };
                    j = format!("{}{}{}", &j[..i], serde_json::to_string(&id).unwrap(), &j[end..]); }
                e.apply(serde_json::from_str(&j).unwrap()).unwrap_or_else(|x| panic!("{j}: {x}"));
            } }
            if let Err(x) = e.tick() { o += &format!("  STOPPED {t}: {x}\n"); break; }
            let s = e.snapshot();
            let now: Vec<_> = s.alarms.iter().map(|a| (a.at, a.kind)).collect();
            let m = (t as f64 - 120.0) / 120.0;
            for a in &s.alarms { if !was.contains(&(a.at, a.kind)) { o += &format!("  {m:6.2} min + {:?} {:?} {}\n", a.severity, a.kind, name(&s, a.at)); } }
            for (at, k) in &was { if !now.contains(&(*at, *k)) { o += &format!("  {m:6.2} min - {k:?} {}\n", name(&s, *at)); } }
            was = now;
        }
        print!("{o}");
    })}).collect();
    for h in hs { let _ = h.join(); }
}
