// passed <minutes>: the joined plant's crude column loses its cooling water for one minute and gets it
// back; its whole journal after <minutes>, and what the alarm list says then. Run from the repository root.
use refinery_core::journal::Happened;
use refinery_core::snapshot::Command;
fn main() {
    let min: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let src = std::fs::read_to_string("scenarios/crude_unit_hydrocracker_nitrogen_main.toml").unwrap();
    let mut e = refinery_scenarios::build_engine(&refinery_scenarios::load_str(&src).unwrap()).unwrap();
    let node = e.graph.find_node("column").unwrap();
    for t in 0..120 * (min + 1) {
        if t == 120 { e.apply(Command::SetCondenserCooling { node, on: false }).unwrap(); }
        if t == 240 { e.apply(Command::SetCondenserCooling { node, on: true }).unwrap(); }
        e.tick().unwrap();
    }
    let m = |t: u64| (t as f64 - 120.0) / 120.0;
    for x in e.journal() {
        let until = x.until_tick.map_or("-".into(), |t| format!("{:.1}", m(t)));
        match &x.what {
            Happened::Alarm { at, kind, .. } => println!("{:5.1} {until:>5}  {kind:?} {at:?}", m(x.since_tick)),
            Happened::Command(c) => println!("{:5.1}        {c:?}", m(x.since_tick)),
        }
    }
    println!("standing at the end: {:?}", e.snapshot().alarms.iter().map(|a| a.kind).collect::<Vec<_>>());
}
