//! M100 (docs/DESIGN.md §100): `m99_1/range.rs` with a group of its own (`ONLY=short`):
//! the gas oil pump stopped and the crude column's pressure raised, then both put back.
//!
//! A crate of its own (`refinery-godot-ext`, `serde_json`), release; its argument
//! the scenario file; `ONLY`, `RUNS`, `SEEDS`, `THREADS`, `CAP_MINUTES`, `MATCH`.

use refinery_godot_ext::bridge::Session;
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

const COLUMN: usize = 3;
const DRUM: usize = 17;
const PUMP: usize = 18;
const CHARGE_VALVE: usize = 19;
const FEED_FURNACE: usize = 23;
const BED: usize = 24;
const COOLER: usize = 25;
const SEPARATOR: usize = 26;
const COMPRESSOR: usize = 28;
const VENT: usize = 33;
const CRUDE_FURNACE: usize = 2;
/// The drum's vent, and its loop.
const DRUM_VENT: &str = "drum_vent";
const VENT_LOOP: usize = 9;
const CHARGE: f64 = 103.5692;

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(default)
}

fn mode(id: usize, auto: bool) -> String {
    let mode = if auto { "auto" } else { "manual" };
    format!(r#"{{"cmd":"set_controller_mode","loop_id":{id},"mode":"{mode}"}}"#)
}
fn target(id: usize, variable: &str, field: &str, value: f64) -> String {
    format!(r#"{{"cmd":"set_setpoint","loop_id":{id},"value":{{"variable":"{variable}","{field}":{value:?}}}}}"#)
}
fn outlet(id: usize, c: f64) -> String {
    target(id, "temperature", "k", c + 273.15)
}
fn feed(share: f64) -> String {
    target(1, "flow", "kg_per_s", share * CHARGE)
}
fn bar(value: f64) -> String {
    target(6, "pressure", "pa", value * 1e5)
}
fn vent_bar(value: f64) -> String {
    target(VENT_LOOP, "pressure", "pa", value * 1e5)
}
fn level(id: usize, m: f64) -> String {
    target(id, "level", "m", m)
}
fn valve(node: usize, opening: f64) -> String {
    format!(r#"{{"cmd":"set_valve_opening","node":{node},"opening":{opening:?}}}"#)
}
fn fire(node: usize, mw: f64) -> String {
    format!(r#"{{"cmd":"set_furnace_duty","node":{node},"duty":{:?}}}"#, mw * 1e6)
}
fn water(node: usize, kg_s: f64) -> String {
    format!(r#"{{"cmd":"set_cooling_water_flow","node":{node},"flow":{kg_s:?}}}"#)
}
fn water_c(c: f64) -> String {
    format!(r#"{{"cmd":"set_cooling_water_inlet","node":{COLUMN},"temperature":{:?}}}"#, c + 273.15)
}
/// The crude with this much of its mass light gas [%], its cuts in proportion.
fn gas(percent: f64) -> String {
    let x = percent / 100.0;
    let mut f: Vec<f64> = [0.08, 0.14, 0.16, 0.20, 0.14, 0.28].iter().map(|c| c * (1.0 - x)).collect();
    f.extend([x, 0.0, 0.0]);
    format!(r#"{{"cmd":"set_source_composition","node":0,"composition":{{"mass_fractions":{f:?}}}}}"#)
}
fn cooling(on: bool) -> String {
    format!(r#"{{"cmd":"set_condenser_cooling","node":{COLUMN},"on":{on}}}"#)
}
fn total_reflux(on: bool) -> String {
    format!(r#"{{"cmd":"set_total_reflux","node":{COLUMN},"on":{on}}}"#)
}
fn drain(open: bool) -> String {
    format!(r#"{{"cmd":"set_slop_drain","node":{COLUMN},"open":{open}}}"#)
}
fn compressor(on: bool) -> String {
    format!(r#"{{"cmd":"set_compressor_on","node":{COMPRESSOR},"on":{on}}}"#)
}
fn pump(on: bool) -> String {
    format!(r#"{{"cmd":"set_pump_on","node":{PUMP},"on":{on}}}"#)
}
fn press(id: usize) -> String {
    format!(r#"{{"cmd":"manual_trip","trip_id":{id}}}"#)
}
fn reset(id: usize) -> String {
    format!(r#"{{"cmd":"reset_trip","trip_id":{id}}}"#)
}

/// What a run read, sampled every fourth tick.
struct Seen {
    bed: (f64, f64),
    pressure: (f64, f64),
    separator: (f64, f64),
    drum: (f64, f64),
    diverted: f64,
    coils: (f64, f64),
    /// The separator's relief valve: its most flow [kg/s], its first lift [tick],
    /// what it sent to the flare [kg].
    relief: (f64, Option<i64>, f64),
    top: f64,
    crude_drum: f64,
    /// The column's make-up gas (M94): the most held [kg], the most of the
    /// tubes it covered [-], and what is held at the last reading [kg].
    nitrogen: (f64, f64, f64),
    /// The vent: its most opening, off-gas [kg/s] and drum pressure [bar], and
    /// both relief valves' flare flow from the column [kg/s].
    vent: (f64, f64, f64, f64),
    /// All the oil it let go [kg].
    flared: f64,
    trips: [Option<i64>; 2],
    cracked: (f64, f64),
    /// The feed drum's gas [bar], and the least of its charge pump's head left [-].
    gas: (f64, f64),
    head: f64,
    /// In the order seen: "tubes burst (feed furnace)", …
    events: Vec<String>,
}

impl Seen {
    fn new() -> Self {
        let none = (f64::MAX, f64::MIN);
        Seen {
            bed: none,
            pressure: none,
            separator: none,
            drum: none,
            diverted: 0.0,
            coils: (0.0, 0.0),
            relief: (0.0, None, 0.0),
            top: 0.0,
            crude_drum: f64::MAX,
            nitrogen: (0.0, 0.0, 0.0),
            vent: (0.0, 0.0, 0.0, 0.0),
            flared: 0.0,
            trips: [None; 2],
            cracked: none,
            gas: none,
            head: 1.0,
            events: Vec::new(),
        }
    }

    fn event(&mut self, tick: i64, what: &str) {
        if !self.events.iter().any(|e| e.starts_with(what)) {
            self.events.push(format!("{what} at {tick}"));
        }
    }

    fn read(&mut self, s: &Value, tick: i64) {
        let node = |i: usize| &s["nodes"][i];
        let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        let wide = |r: &mut (f64, f64), v: f64| *r = (r.0.min(v), r.1.max(v));
        wide(&mut self.bed, f(&node(BED)["kind"]["bed"]["temperature"]) - 273.15);
        wide(&mut self.pressure, f(&node(SEPARATOR)["pressure_pa"]) / 1e5);
        wide(&mut self.separator, f(&node(SEPARATOR)["separator_level_m"]));
        wide(&mut self.gas, f(&node(DRUM)["kind"]["blanket"]) / 1e5);
        let head = f(&node(PUMP)["pump_suction"]["head_fraction"]);
        if head.is_finite() {
            self.head = self.head.min(head);
        }
        let level = &s["controls"][3]["measurement"]["m"];
        wide(&mut self.drum, f(level));
        wide(&mut self.cracked, f(&node(BED)["reaction_heat_w"]) / 1e6);
        self.diverted = self.diverted.max(f(&s["edges"][29]["stream"]["mass_flow"]));
        if let Some(e) = s["edges"].as_array().unwrap().iter().find(|e| e["name"] == "psv_flare_line") {
            let q = f(&e["stream"]["mass_flow"]);
            self.relief.0 = self.relief.0.max(q);
            // Sampled every fourth tick of 0.5 s.
            self.relief.2 += q * 2.0;
            if q > 1e-6 && self.relief.1.is_none() {
                self.relief.1 = Some(tick);
            }
        }
        let coil = |i: usize| f(&node(i)["kind"]["coil"]["temperature"]) - 273.15;
        self.coils = (self.coils.0.max(coil(CRUDE_FURNACE)), self.coils.1.max(coil(FEED_FURNACE)));
        for (i, name) in [(CRUDE_FURNACE, "CRUDE TUBES BURST"), (FEED_FURNACE, "FEED FURNACE TUBES BURST")] {
            if node(i)["kind"]["tubes"]["state"]["status"] != "intact" {
                self.event(tick, name);
            }
        }
        if node(BED)["kind"]["wall"]["state"]["status"] != "intact" {
            self.event(tick, "REACTOR WALL FAILED");
        }
        let liquid = &node(COMPRESSOR)["kind"]["liquid"]["state"]["status"];
        if liquid != "clear" {
            self.event(tick, &format!("COMPRESSOR {}", liquid.as_str().unwrap_or("?")));
        }
        for i in 0..2 {
            if self.trips[i].is_none() && s["trips"][i]["state"]["status"] == "tripped" {
                self.trips[i] = Some(tick);
            }
        }
        let c = &node(COLUMN)["column_operation"]["holdup"]["condenser"];
        self.top = self.top.max(f(&c["pressure_pa"]) / 1e5);
        self.crude_drum = self.crude_drum.min(f(&c["overhead"]["drum_pressure_pa"]) / 1e5);
        let gas = &c["make_up_gas"];
        if !gas.is_null() {
            let held = f(&gas["held_kg"]);
            self.nitrogen = (self.nitrogen.0.max(held), self.nitrogen.1.max(f(&gas["covered_share"])), held);
        }
        let off = &c["off_gas"];
        if !off.is_null() {
            self.vent.0 = self.vent.0.max(f(&off["opening"]));
            self.vent.1 = self.vent.1.max(f(&off["oil_kg_s"]));
            self.flared += f(&off["oil_kg_s"]) * 2.0;
        }
        self.vent.2 = self.vent.2.max(f(&c["overhead"]["drum_pressure_pa"]) / 1e5);
        self.vent.3 = self.vent.3.max(f(&node(COLUMN)["column_operation"]["relief"]["flow_kg_s"]));
        if c["at_ceiling"] == true {
            self.event(tick, "TOP AT CEILING");
        }
    }

    fn line(&self) -> String {
        let trip = |t: Option<i64>| t.map_or("-".into(), |t| t.to_string());
        format!(
            "gas {:.2}..{:.2} bar head {:.2}, bed {:.1}..{:.1} C heat {:.2}..{:.2} MW, sep {:.1}..{:.1} bar {:.2}..{:.2} m, drum {:.2}..{:.2} m divert {:.1}, coils {:.0}/{:.0} C, psv {:.2} kg/s {:.0} kg from {}, top {:.2} ovhd {:.3} bar, N2 {:.1} kg {:.2} of the tubes, {:.2} kg left, vent {:.2} open {:.1} kg/s {:.0} kg, drum to {:.2} bar, column psv {:.1} kg/s, trips {}/{} {}",
            self.gas.0, self.gas.1, self.head, self.bed.0, self.bed.1, self.cracked.0, self.cracked.1, self.pressure.0, self.pressure.1,
            self.separator.0, self.separator.1, self.drum.0, self.drum.1, self.diverted, self.coils.0,
            self.coils.1, self.relief.0, self.relief.2, trip(self.relief.1), self.top, self.crude_drum, self.nitrogen.0, self.nitrogen.1, self.nitrogen.2, self.vent.0, self.vent.1, self.flared, self.vent.2, self.vent.3, trip(self.trips[0]), trip(self.trips[1]),
            self.events.join(", ")
        )
    }
}

struct Case {
    name: String,
    /// (tick, commands): a refused command is printed, not fatal.
    script: Vec<(i64, Vec<String>)>,
    ticks: i64,
}

fn short(text: &str) -> String {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let m = v["message"].as_str().unwrap_or(text);
    m.chars().take(150).collect()
}

fn run(src: &str, case: &Case) -> String {
    let started = std::time::Instant::now();
    let mut s = Session::default();
    assert_eq!(s.load_scenario(src), "null");
    let mut seen = Seen::new();
    let mut refused = Vec::new();
    let mut outcome = "ran".to_string();
    let mut last = Value::Null;
    for t in 0..case.ticks {
        for (at, commands) in &case.script {
            if *at == t {
                for c in commands {
                    let r = s.apply_command_json(c);
                    if r != "null" {
                        refused.push(format!("t{t}: {}", short(&r)));
                    }
                }
            }
        }
        let r = s.tick();
        if r != "null" {
            outcome = format!("STOPPED at {t}: {}", short(&r));
            break;
        }
        if t % 4 == 3 || t + 1 == case.ticks {
            last = serde_json::from_str(&s.snapshot_json()).unwrap();
            seen.read(&last, s.tick_index());
        }
    }
    let end = if last.is_null() {
        String::new()
    } else {
        let mut at_end = Seen::new();
        at_end.read(&last, 0);
        format!("; ends bed {:.1} C, {:.1} bar", at_end.bed.0, at_end.pressure.0)
    };
    format!(
        "{} | {} | {}{end} | refused {:?} [{:.0} s]",
        case.name,
        outcome,
        seen.line(),
        refused,
        started.elapsed().as_secs_f64()
    )
}

const ON: i64 = 240;
const BACK: i64 = 2040;
const END: i64 = 3840;

fn case(name: impl Into<String>, on: Vec<String>, back: Vec<String>) -> Case {
    Case { name: name.into(), script: vec![(ON, on), (BACK, back)], ticks: END }
}

/// The restart by hand of the screen's story, from tick `t`: the bed's trip
/// reset, the vent shut and the makeup back; 10 min later the rest.
fn restart(t: i64) -> Vec<(i64, Vec<String>)> {
    vec![
        (t, vec![reset(0), valve(VENT, 0.0), mode(6, true)]),
        (t + 1200, vec![reset(0), reset(1)]),
        (t + 1202, vec![mode(4, true), mode(8, true)]),
    ]
}

fn keys() -> Vec<Case> {
    let mut v = Vec::new();
    for c in [340.0, 360.0, 370.0, 390.0, 395.0, 400.0, 405.0, 410.0, 415.0, 420.0, 440.0] {
        v.push(case(format!("KEY furnace target {c}"), vec![outlet(8, c)], vec![outlet(8, 384.8)]));
    }
    for mw in [0.0, 5.0, 10.0, 14.0, 16.0, 20.0] {
        v.push(case(format!("KEY firing by hand {mw} MW"), vec![mode(8, false), fire(FEED_FURNACE, mw)], vec![mode(8, true)]));
    }
    v.push(case("KEY compressor off", vec![compressor(false)], vec![compressor(true)]));
    v.push(case("KEY vent opened by hand", vec![valve(VENT, 1.0)], vec![valve(VENT, 0.0), mode(6, true)]));
    v.push(case("KEY compressor off, vent opened", vec![compressor(false), valve(VENT, 1.0)], vec![valve(VENT, 0.0), compressor(true), mode(6, true)]));
    for w in [0.0, 50.0, 100.0, 200.0, 500.0, 1000.0] {
        v.push(case(format!("KEY cooler water {w} kg/s"), vec![water(COOLER, w)], vec![water(COOLER, 300.0)]));
    }
    for o in [0.0, 0.1, 0.2, 0.5, 1.0] {
        v.push(case(format!("KEY charge valve by hand {o}"), vec![mode(4, false), valve(CHARGE_VALVE, o)], vec![mode(4, true)]));
    }
    v.push(case("KEY charge valve shut, 12 MW by hand", vec![mode(4, false), valve(CHARGE_VALVE, 0.0), mode(8, false), fire(FEED_FURNACE, 12.0)], vec![mode(4, true), mode(8, true)]));
    v.push(case("KEY charge pump off (the map's)", vec![pump(false)], vec![pump(true)]));
    v.push(case("KEY charge pump off, 12 MW by hand", vec![pump(false), mode(8, false), fire(FEED_FURNACE, 12.0)], vec![pump(true), mode(8, true)]));
    for p in [80.0, 95.0, 105.0, 120.0, 135.0, 165.0, 170.0, 185.0] {
        v.push(case(format!("KEY pressure target {p} bar"), vec![bar(p)], vec![bar(150.0)]));
    }
    v.push(case("KEY pressure loop MANUAL", vec![mode(6, false)], vec![mode(6, true)]));
    for m in [0.0, 0.5, 1.0, 3.5, 4.5, 5.0] {
        v.push(case(format!("KEY separator level target {m} m"), vec![level(7, m)], vec![level(7, 2.0)]));
    }
    v.push(case("KEY separator level MANUAL", vec![mode(7, false)], vec![mode(7, true)]));
    for m in [0.0, 0.5, 1.0, 4.0, 5.0, 6.0] {
        v.push(case(format!("KEY feed drum target {m} m"), vec![level(3, m)], vec![level(3, 2.5)]));
    }
    for m in [0.0, 1.0, 6.0] {
        v.push(case(format!("KEY divert target {m} m"), vec![level(5, m)], vec![level(5, 4.5)]));
    }
    v.push(case("KEY drum level MANUAL, divert MANUAL", vec![mode(3, false), mode(5, false)], vec![mode(3, true), mode(5, true)]));
    for (name, wait) in [("at once", 20), ("after 5 min", 600), ("after 15 min", 1800), ("after 30 min", 3600)] {
        let mut script = vec![(ON, vec![press(0), press(1)])];
        script.extend(restart(ON + wait));
        v.push(Case { name: format!("KEY emergency stop, restarted {name}"), script, ticks: ON + wait + 1200 + 2400 });
    }
    v
}

fn crude() -> Vec<Case> {
    let mut v = Vec::new();
    for (sea, on) in [("5 C", water_c(5.0)), ("65 C", water_c(65.0)), ("stopped", water(COLUMN, 0.0))] {
        for share in [0.5, 1.0] {
            for f in ["auto330", "auto380", "manual0", "manual40"] {
                let mut on = vec![on.clone(), feed(share)];
                on.extend(match f {
                    "auto330" => vec![outlet(2, 330.0)],
                    "auto380" => vec![outlet(2, 380.0)],
                    "manual0" => vec![mode(2, false), fire(CRUDE_FURNACE, 0.0)],
                    _ => vec![mode(2, false), fire(CRUDE_FURNACE, 40.0)],
                });
                v.push(case(format!("CRUDE water {sea} feed {share} furnace {f}"), on, vec![water_c(35.0), water(COLUMN, 1000.0), mode(2, true)]));
            }
        }
    }
    v
}

/// The crude column's pressure loop taken to MANUAL on cold water (C38): held
/// 15 min, then put back all at once, or the feed alone first.
fn vacuum() -> Vec<Case> {
    let mut v = Vec::new();
    for sea in [5.0, 15.0, 25.0] {
        for fired in [true, false] {
            for (name, back) in [
                ("feed", vec![feed(1.0)]),
                ("water", vec![water_c(35.0)]),
                ("auto", vec![mode(0, true)]),
                ("all", vec![water_c(35.0), mode(0, true), feed(1.0), mode(2, true)]),
            ] {
                let mut on = vec![mode(0, false), water_c(sea), feed(0.5)];
                if !fired {
                    on.extend([mode(2, false), fire(CRUDE_FURNACE, 0.0)]);
                }
                v.push(case(format!("VACUUM water {sea} fired {fired} back {name}"), on, back));
            }
        }
    }
    v
}

/// How fast the crude may turn: the gas in by steps of `step` [%] every `every`
/// ticks up to `to`, then six minutes; at rest, and with the feed at half.
fn turned() -> Vec<Case> {
    let mut v = Vec::new();
    for (to, step, every) in [
        (2.0, 2.0, 1), (2.5, 2.5, 1), (3.0, 3.0, 1), (3.0, 0.5, 1), (3.0, 0.5, 2), (3.0, 0.5, 4),
        (3.0, 0.5, 10), (3.0, 0.1, 1), (3.0, 0.1, 2), (3.0, 0.05, 1),
    ] {
        for share in [1.0, 0.5] {
            let mut script = vec![(ON, vec![feed(share)])];
            let start = ON + if share < 1.0 { 1200 } else { 1 };
            let steps = (to / step as f64).round() as i64;
            for i in 1..=steps {
                script.push((start + (i - 1) * every, vec![gas(step * i as f64)]));
            }
            v.push(Case {
                name: format!("TURN to {to} % by {step} every {every}, feed {share}"),
                script,
                ticks: start + steps * every + 240,
            });
        }
    }
    v
}

/// The light gas moved from `from` to `to` [%] as the screen's key moves it, 0.5
/// a press, one a tick: 2.5 and more at once stops the plant (`turned`).
fn presses(at: i64, from: f64, to: f64) -> Vec<(i64, Vec<String>)> {
    let n = ((to - from).abs() / 0.5).round() as i64;
    (1..=n).map(|i| (at + i - 1, vec![gas(from + (to - from) * i as f64 / n as f64)])).collect()
}

/// The crude lighter by the key, and with it each of the column's upsets.
fn light() -> Vec<Case> {
    let mut v = Vec::new();
    for g in [1.5, 3.0] {
        let upsets: [(&str, Vec<String>, Vec<String>); 11] = [
            ("alone", vec![], vec![]),
            ("water 5 C", vec![water_c(5.0)], vec![water_c(35.0)]),
            ("water 65 C", vec![water_c(65.0)], vec![water_c(35.0)]),
            ("water stopped", vec![water(COLUMN, 0.0)], vec![water(COLUMN, 1000.0)]),
            ("water a quarter", vec![water(COLUMN, 250.0)], vec![water(COLUMN, 1000.0)]),
            ("cooling cut", vec![cooling(false)], vec![cooling(true)]),
            ("total reflux", vec![total_reflux(true)], vec![total_reflux(false)]),
            ("drain shut, total reflux", vec![drain(false), total_reflux(true)], vec![drain(true), total_reflux(false)]),
            ("half the feed", vec![feed(0.5)], vec![feed(1.0)]),
            ("vacuum", vec![mode(0, false), water_c(5.0), feed(0.5)], vec![water_c(35.0), mode(0, true), feed(1.0)]),
            ("furnace out", vec![mode(2, false), fire(CRUDE_FURNACE, 0.0)], vec![mode(2, true)]),
        ];
        for (name, on, back) in upsets {
            for clears in [true, false] {
                // The gas stays when the upset goes only where that is another story.
                if !clears && !["water stopped", "vacuum", "furnace out"].contains(&name) {
                    continue;
                }
                let back = if clears { [vec![gas(0.0)], back.clone()].concat() } else { back.clone() };
                let mut script = presses(ON, 0.0, g);
                script.push((ON, on.clone()));
                script.push((BACK, back));
                v.push(Case { name: format!("LIGHT {g} % {name}{}", if clears { "" } else { ", gas stays" }), script, ticks: END });
            }
        }
    }
    v
}

/// The vent's loop worked: its target up with the crude light and an upset on
/// top, its hand, and a target under the condenser's own, past the screen's key.
fn vent(valve_node: usize) -> Vec<Case> {
    let mut v = Vec::new();
    let mut add = |name: String, on: Vec<String>, back: Vec<String>, g: f64| {
        let mut script = presses(ON, 0.0, g);
        script.push((ON, on));
        script.push((BACK, back));
        v.push(Case { name, script, ticks: END });
    };
    for t in [1.40, 1.60] {
        for g in [1.5, 3.0] {
            for (name, on, back) in [
                ("alone", vec![], vec![]),
                ("water stopped", vec![water(COLUMN, 0.0)], vec![water(COLUMN, 1000.0)]),
                ("water 65 C", vec![water_c(65.0)], vec![water_c(35.0)]),
                ("half the feed", vec![feed(0.5)], vec![feed(1.0)]),
            ] {
                add(format!("VENT target {t} light {g} % {name}"), [vec![vent_bar(t)], on].concat(), [vec![vent_bar(1.25)], back].concat(), g);
            }
        }
    }
    for g in [0.0, 3.0] {
        for t in [1.10, 1.20] {
            add(format!("VENT target {t}, under the condenser's, light {g} %"), vec![vent_bar(t)], vec![vent_bar(1.25)], g);
        }
        for o in [0.0, 1.0] {
            add(format!("VENT by hand {o}, light {g} %"), vec![mode(VENT_LOOP, false), valve(valve_node, o)], vec![mode(VENT_LOOP, true)], g);
        }
    }
    v
}

/// The drum run dry under the charge pump. Half an hour of ticks each: the
/// cooling cut at `ON`, the second fault once the drum is empty, all put back.
fn dry() -> Vec<Case> {
    let mut v = Vec::new();
    for opening in [0.5, 0.9] {
        for (name, fault, back) in [
            ("alone", vec![], vec![]),
            ("cooler's water off", vec![water(COOLER, 0.0)], vec![water(COOLER, 300.0)]),
            ("compressor off", vec![compressor(false)], vec![compressor(true)]),
            ("reactor vented", vec![mode(6, false), valve(VENT, 1.0)], vec![valve(VENT, 0.0), mode(6, true)]),
            ("pump stopped", vec![pump(false)], vec![pump(true)]),
        ] {
            v.push(Case {
                name: format!("DRY valve {opening}, {name}"),
                script: vec![
                    (ON, vec![mode(4, false), valve(CHARGE_VALVE, opening), cooling(false), feed(0.5)]),
                    (1500, fault),
                    (2300, [vec![cooling(true), feed(1.0)], back].concat()),
                    (2700, vec![mode(4, true)]),
                ],
                ticks: 3200,
            });
        }
    }
    v
}

fn pairs() -> Vec<Case> {
    let mut v = Vec::new();
    for share in [0.5, 1.0] {
        for c in [370.0, 400.0] {
            for on in [true, false] {
                for w in [100.0, 500.0] {
                    v.push(case(
                        format!("PAIR feed {share} target {c} compressor {on} cooler {w}"),
                        vec![feed(share), outlet(8, c), compressor(on), water(COOLER, w)],
                        vec![feed(1.0), outlet(8, 384.8), compressor(true), water(COOLER, 300.0)],
                    ));
                }
            }
        }
    }
    v
}

/// The nitrogen main both units take, and the feed drum's two gas valves (M99).
const MAIN: usize = 38;
const GAS_IN: usize = 43;
const GAS_OUT: usize = 44;
const DRAW_PUMP: usize = 41;

fn main_bar(bar: f64) -> String {
    format!(r#"{{"cmd":"set_reservoir_pressure","node":{MAIN},"pressure":{:?}}}"#, bar * 1e5)
}
fn draw(on: bool) -> String {
    format!(r#"{{"cmd":"set_pump_on","node":{DRAW_PUMP},"on":{on}}}"#)
}
fn drum_bar(id: usize, x: f64) -> String {
    target(id, "pressure", "pa", x * 1e5)
}

/// The main lost, in part and whole, with each thing that makes the feed drum
/// breathe and each that pulls the column down; then its valves by hand (M99).
fn blanket() -> Vec<Case> {
    let mut v = Vec::new();
    let seconds: [(&str, Vec<String>, Vec<String>); 12] = [
        ("alone", vec![], vec![]),
        ("charge pump off", vec![pump(false)], vec![pump(true)]),
        ("draw pump off", vec![draw(false)], vec![draw(true)]),
        ("drum drained", vec![level(3, 0.5)], vec![level(3, 2.5)]),
        ("drum filled", vec![level(3, 5.5)], vec![level(3, 2.5)]),
        ("half the crude", vec![feed(0.5)], vec![feed(1.0)]),
        ("vacuum", vec![mode(0, false), water_c(5.0), feed(0.5)], vec![water_c(35.0), mode(0, true), feed(1.0)]),
        ("compressor off", vec![compressor(false)], vec![compressor(true)]),
        ("crude furnace out", vec![mode(2, false), fire(CRUDE_FURNACE, 0.0)], vec![mode(2, true)]),
        ("vent stuck open", vec![mode(11, false), valve(GAS_OUT, 1.0)], vec![mode(11, true)]),
        ("vent stuck shut, charge pump off", vec![mode(11, false), valve(GAS_OUT, 0.0), pump(false)], vec![mode(11, true), pump(true)]),
        ("vent open, charge valve wide", vec![mode(11, false), valve(GAS_OUT, 1.0), mode(4, false), valve(CHARGE_VALVE, 0.9)], vec![mode(11, true), mode(4, true)]),
    ];
    for bar in [8.0, 1.01325, 0.1] {
        for (name, on, back) in &seconds {
            v.push(case(format!("MAIN {bar} {name}"), [vec![main_bar(bar)], on.clone()].concat(), [vec![main_bar(8.0)], back.clone()].concat()));
        }
    }
    for bar in [2.0, 3.0, 20.0] {
        v.push(case(format!("MAIN {bar} alone"), vec![main_bar(bar)], vec![main_bar(8.0)]));
        v.push(case(format!("MAIN {bar} supply wide open by hand"), vec![main_bar(bar), mode(10, false), valve(GAS_IN, 1.0)], vec![main_bar(8.0), mode(10, true)]));
    }
    v.push(case("GAS both valves wide open", vec![mode(10, false), valve(GAS_IN, 1.0), mode(11, false), valve(GAS_OUT, 1.0)], vec![mode(10, true), mode(11, true)]));
    v.push(case("GAS supply wide open, vent shut", vec![mode(10, false), valve(GAS_IN, 1.0), mode(11, false), valve(GAS_OUT, 0.0)], vec![mode(10, true), mode(11, true)]));
    v.push(case("GAS targets crossed", vec![drum_bar(10, 3.6), drum_bar(11, 3.4)], vec![drum_bar(10, 3.5), drum_bar(11, 3.7)]));
    v.push(case("GAS targets at 2", vec![drum_bar(10, 2.0), drum_bar(11, 2.2)], vec![drum_bar(10, 3.5), drum_bar(11, 3.7)]));
    v.push(case("GAS targets at 6", vec![drum_bar(10, 6.0), drum_bar(11, 6.2)], vec![drum_bar(10, 3.5), drum_bar(11, 3.7)]));
    v
}

/// The gas oil pump stopped and the column's pressure raised, either first, a
/// minute apart, then both put back (M100, ledger B87).
fn short_line() -> Vec<Case> {
    let mut v = Vec::new();
    let raises: [(&str, Vec<String>, Vec<String>); 5] = [
        ("cooling cut", vec![cooling(false)], vec![cooling(true)]),
        ("water stopped", vec![water(COLUMN, 0.0)], vec![water(COLUMN, 1000.0)]),
        ("water a quarter", vec![water(COLUMN, 250.0)], vec![water(COLUMN, 1000.0)]),
        ("water 65 C", vec![water_c(65.0)], vec![water_c(35.0)]),
        ("total reflux", vec![total_reflux(true)], vec![total_reflux(false)]),
    ];
    for (name, on, back) in raises {
        for pump_first in [true, false] {
            let (first, second) = if pump_first { (vec![draw(false)], on.clone()) } else { (on.clone(), vec![draw(false)]) };
            v.push(Case {
                name: format!("SHORT {name}, pump {}", if pump_first { "first" } else { "second" }),
                script: vec![(20, first), (140, second), (1000, back.clone()), (1100, vec![draw(true)])],
                ticks: 1800,
            });
        }
    }
    v
}

fn walk(seed: u64) -> Case {
    let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) + 1);
    let mut rand = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 8) % n
    };
    let mut script = Vec::new();
    let mut log = Vec::new();
    let mut toggles = [true; 10];
    // The reflux moves as the screen's key moves it, 0.5 a press, one a tick:
    // jumped by 6 and more at once it stops the plant on that tick (§88.7).
    // `REFLUX=jump` is that.
    let mut reflux = 4.0;
    let mut light = 0.0;
    let jump = std::env::var("REFLUX").is_ok_and(|v| v == "jump");
    for minute in 0..30 {
        let steps = |r: u64, lo: f64, step: f64| lo + step * r as f64;
        let mut flip = |i: usize| {
            toggles[i] = !toggles[i];
            toggles[i]
        };
        let (what, commands) = match rand(if seed < 100 { 22 } else if seed < 200 { 24 } else if seed < 300 { 27 } else if seed < 400 { 29 } else { 36 }) {
            0 => { let x = steps(rand(11), 330.0, 5.0); (format!("O{x}"), vec![outlet(2, x)]) }
            1 => { let x = steps(rand(9), 0.0, 5.0); (format!("F{x}"), vec![fire(CRUDE_FURNACE, x)]) }
            2 => { let a = flip(0); (format!("H{}", a as u8), vec![mode(2, a)]) }
            3 | 4 => { let x = steps(rand(6), 0.5, 0.1); (format!("A{x:.1}"), vec![feed(x)]) }
            5 => { let x = steps(rand(13), 5.0, 5.0); (format!("W{x}"), vec![water_c(x)]) }
            6 => { let x = steps(rand(5), 0.0, 0.25); (format!("Q{x}"), vec![water(COLUMN, x * 1000.0)]) }
            7 => { let a = flip(1); (format!("M{}", a as u8), vec![mode(0, a)]) }
            8 => {
                let x = steps(rand(30), 0.5, 0.5);
                let ratio = |r: f64| format!(r#"{{"cmd":"set_reflux_ratio","node":{COLUMN},"reflux_ratio":{r:?}}}"#);
                let presses = if jump { 1 } else { ((x - reflux).abs() / 0.5).round() as i64 };
                for press in 1..=presses {
                    let at = reflux + (x - reflux) * press as f64 / presses as f64;
                    script.push((ON + minute * 120 + press - 1, vec![ratio(at)]));
                }
                reflux = x;
                (format!("R{x}"), vec![])
            }
            9 => { let x = steps(rand(31), 60.0, 2.5); (format!("B{x}"), vec![format!(r#"{{"cmd":"set_reboiler_duty","node":{COLUMN},"duty":{:?}}}"#, x * 1e6)]) }
            10 | 11 => { let x = steps(rand(15), 360.0, 5.0); (format!("t{x}"), vec![outlet(8, x)]) }
            12 => { let a = flip(2); (format!("a{}", a as u8), vec![mode(8, a)]) }
            13 => { let x = steps(rand(9), 0.0, 2.5); (format!("f{x}"), vec![fire(FEED_FURNACE, x)]) }
            14 => { let a = flip(3); (format!("c{}", a as u8), vec![compressor(a)]) }
            15 => { let a = flip(4); (format!("v{}", !a as u8), vec![valve(VENT, if a { 0.0 } else { 1.0 }), mode(6, a)]) }
            16 => { let x = steps(rand(11), 0.0, 50.0); (format!("w{x}"), vec![water(COOLER, x)]) }
            17 => { let x = steps(rand(15), 100.0, 5.0); (format!("p{x}"), vec![bar(x)]) }
            18 => { let x = steps(rand(8), 0.5, 0.5); (format!("l{x}"), vec![level(7, x)]) }
            19 => { let x = steps(rand(8), 0.5, 0.5); (format!("d{x}"), vec![level(3, x)]) }
            20 => { let a = flip(5); let x = steps(rand(11), 0.0, 0.1); (format!("g{}:{x:.1}", a as u8), vec![mode(4, a), valve(CHARGE_VALVE, x)]) }
            // The column's pumparound loops, on the walks from seed 100.
            22 => {
                let x = steps(rand(9), 0.0, 0.25);
                let flow = |(i, f): (usize, f64)| format!(r#"{{"cmd":"set_loop_flow","node":{COLUMN},"pumparound_loop":{i},"flow":{:?}}}"#, f * x);
                (format!("L{x}"), [85.0, 95.0, 65.0].into_iter().enumerate().map(flow).collect())
            }
            23 => {
                let x = steps(rand(7), -60.0, 20.0);
                let back = |(i, c): (usize, f64)| format!(r#"{{"cmd":"set_loop_return_temperature","node":{COLUMN},"pumparound_loop":{i},"temperature":{:?}}}"#, c + 273.15 + x);
                (format!("T{x:+}"), [150.0, 215.0, 270.0].into_iter().enumerate().map(back).collect())
            }
            24 | 25 => { let x = steps(rand(7), 0.0, 0.5); script.extend(presses(ON + minute * 120, light, x)); light = x; (format!("N{x}"), vec![]) }
            27 | 28 => { let x = steps(rand(8), 1.25, 0.05); (format!("V{x:.2}"), vec![vent_bar(x)]) }
            // The nitrogen main and the feed drum's gas, from seed 400.
            29 | 30 => { let x = [0.1, 1.01325, 3.0, 8.0, 8.0][rand(5) as usize]; (format!("n{x}"), vec![main_bar(x)]) }
            31 | 32 => { let a = flip(7); let x = steps(rand(5), 0.0, 0.25); (format!("o{}:{x}", a as u8), vec![mode(11, a), valve(GAS_OUT, x)]) }
            33 => { let a = flip(8); let x = steps(rand(5), 0.0, 0.25); (format!("i{}:{x}", a as u8), vec![mode(10, a), valve(GAS_IN, x)]) }
            34 => { let a = flip(9); (format!("G{}", a as u8), vec![draw(a)]) }
            35 => { let a = flip(3); (format!("P{}", a as u8), vec![pump(a)]) }
            26 => { let a = flip(6); (format!("C{}", a as u8), vec![cooling(a)]) }
            _ => ("reset".into(), vec![reset(0), reset(1), mode(6, true), mode(4, true), mode(8, true)]),
        };
        log.push(what);
        script.push((ON + minute * 120, commands));
    }
    Case { name: format!("WALK {seed} {}", log.join(" ")), script, ticks: ON + 3600 }
}

fn main() {
    let path = std::env::args().nth(1).expect("the scenario's path");
    let src = std::fs::read_to_string(path).unwrap();
    let only = std::env::var("ONLY").unwrap_or_default();
    let wants = |k: &str| only.is_empty() || only.split(',').any(|o| o == k);
    let mut cases = Vec::new();
    if wants("water") {
        let both = |w: f64| vec![water(COLUMN, w * 1000.0), water(COOLER, w * 300.0)];
        for share in [0.0, 0.5] {
            cases.push(case(format!("WATER both units at {share}"), both(share), both(1.0)));
        }
        cases.push(Case {
            name: "WATER both units stopped 5 min".into(),
            script: vec![(ON, both(0.0)), (840, both(1.0))],
            ticks: 2400,
        });
        cases.push(case("WATER both stopped, furnaces by hand", [both(0.0), vec![mode(2, false), mode(8, false)]].concat(), [both(1.0), vec![mode(2, true), mode(8, true)]].concat()));
    }
    if wants("keys") {
        cases.extend(keys());
    }
    if wants("crude") {
        cases.extend(crude());
    }
    if wants("vacuum") {
        cases.extend(vacuum());
    }
    if wants("turned") {
        cases.extend(turned());
    }
    if wants("light") {
        cases.extend(light());
    }
    if wants("vent") {
        let mut s = Session::default();
        assert_eq!(s.load_scenario(&src), "null");
        cases.extend(vent(s.node_id(DRUM_VENT) as usize));
    }
    if wants("blanket") {
        let mut s = Session::default();
        assert_eq!(s.load_scenario(&src), "null");
        for (name, node) in [("nitrogen_main", MAIN), ("blanket_supply", GAS_IN), ("blanket_vent", GAS_OUT), ("gas_oil_pump", DRAW_PUMP)] {
            assert_eq!(s.node_id(name), node as i64, "{name}");
        }
        cases.extend(blanket());
    }
    if wants("short") {
        cases.extend(short_line());
    }
    if wants("dry") {
        cases.extend(dry());
    }
    if wants("pairs") {
        cases.extend(pairs());
    }
    if wants("walks") {
        match std::env::var("SEEDS") {
            Ok(list) => cases.extend(list.split(',').flat_map(|s| {
                let (a, b) = s.trim().split_once('-').unwrap_or((s.trim(), s.trim()));
                (a.parse::<u64>().unwrap()..=b.parse().unwrap()).map(walk)
            })),
            Err(_) => cases.extend((0..env("RUNS", 48)).map(walk)),
        }
    }
    if let Ok(m) = std::env::var("MATCH") {
        cases.retain(|c| m.split('|').any(|m| c.name.contains(m)));
    }
    let begun = std::time::Instant::now();
    let cap = std::time::Duration::from_secs(env("CAP_MINUTES", 45) * 60);
    let next = AtomicUsize::new(0);
    println!("{} cases", cases.len());
    std::thread::scope(|scope| {
        for _ in 0..env("THREADS", 3) {
            scope.spawn(|| loop {
                let Some(case) = cases.get(next.fetch_add(1, Ordering::SeqCst)) else {
                    break;
                };
                if begun.elapsed() > cap {
                    println!("SKIPPED {}", case.name);
                    continue;
                }
                let line = run(&src, case);
                println!("[{:5.1} min] {line}", begun.elapsed().as_secs_f64() / 60.0);
            });
        }
    });
    println!("done in {:.1} min", begun.elapsed().as_secs_f64() / 60.0);
}
