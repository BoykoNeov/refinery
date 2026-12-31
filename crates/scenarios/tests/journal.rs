//! M102: what has happened to the plant (`Engine::journal`, docs/DESIGN.md
//! §102), and the one alarm it added, a column fallen into a vacuum.
//!
//! 1. every stretch an alarm stood is there once, with the ticks the snapshots
//!    first showed it and first did not;
//! 2. every command taken is there, before the alarms it raised; one refused is not;
//! 3. it drives nothing and no snapshot carries it.

use crate::hydrocracker_mixed_plant::{node, plant, run, MINUTE};
use refinery_core::alarms::{standing, AlarmKind, AlarmPoint};
use refinery_core::graph::{ControlMode, ControlledValue};
use refinery_core::journal::{Entry, Happened};
use refinery_core::snapshot::{Command, CondenserOperation, Snapshot};
use refinery_core::units::{Kelvin, KgPerSec, Watt, P_ATM};
use refinery_core::Engine;

macro_rules! scenario {
    ($name:literal) => {
        include_str!(concat!("../../../scenarios/", $name, ".toml"))
    };
}

type Stretch = (AlarmPoint, AlarmKind, u64, Option<u64>);

fn stretches(journal: &[Entry]) -> Vec<Stretch> {
    let mut found = Vec::new();
    for entry in journal {
        if let Happened::Alarm { at, kind, severity } = entry.what {
            assert_eq!(severity, kind.severity());
            found.push((at, kind, entry.since_tick, entry.until_tick));
        }
    }
    found
}

/// What someone reading every snapshot's alarms would have written down.
fn watched(engine: &mut Engine, ticks: u32) -> Vec<Stretch> {
    let mut seen: Vec<Stretch> = Vec::new();
    for _ in 0..ticks {
        let s = run(engine, 1);
        for old in seen.iter_mut().filter(|old| old.3.is_none()) {
            if !s.alarms.iter().any(|a| (a.at, a.kind) == (old.0, old.1)) {
                old.3 = Some(s.tick);
            }
        }
        for a in &s.alarms {
            let stretch = (a.at, a.kind, a.since_tick, None);
            if !seen.contains(&stretch) {
                seen.push(stretch);
            }
        }
    }
    seen
}

/// A pop valve lifts and reseats; a furnace trips, is reset and trips again.
#[test]
fn every_stretch_is_kept_with_both_its_ends() {
    for (src, ticks) in [
        (scenario!("relief_pop_cycle"), 500),
        (scenario!("furnace_coil_trip_autoreset"), 2_000),
    ] {
        for solver in ["newton", "simple"] {
            let mut engine = plant(src, solver);
            let seen = watched(&mut engine, ticks);
            assert_eq!(stretches(engine.journal()), seen, "{solver}");
            let over = seen.iter().filter(|s| s.3.is_some()).count();
            assert!(over > 3, "{solver}: {seen:?}");
            // Read only at the end, it is the same.
            let mut alone = plant(src, solver);
            run(&mut alone, ticks);
            assert_eq!(stretches(alone.journal()), seen, "{solver}");
        }
    }
}

/// The journal as words, for order: an alarm by its kind, a command by its name.
fn told(engine: &Engine) -> Vec<(u64, String)> {
    let json = serde_json::to_value(engine.journal()).unwrap();
    let entries = json.as_array().unwrap().iter();
    entries
        .map(|e| {
            let what = e["alarm"]["kind"].as_str().or(e["command"]["cmd"].as_str());
            (e["since_tick"].as_u64().unwrap(), what.unwrap().to_string())
        })
        .collect()
}

#[test]
fn what_a_person_did_stands_before_what_it_raised() {
    let mut engine = plant(scenario!("tank_pump_valve"), "newton");
    let tank = engine.graph.node_ids().next().unwrap();
    // On fire from load: there before anyone touched the plant.
    engine.graph.node_mut(tank).heat_input = Watt(1e5);
    let pump = node(&engine.snapshot(), "transfer_pump").id;
    let stop = Command::SetPumpOn {
        node: pump,
        on: false,
    };
    engine.apply(stop.clone()).unwrap();
    // The tank is no pump: refused, and nothing was done.
    let refused = Command::SetPumpOn {
        node: tank,
        on: false,
    };
    assert!(engine.apply(refused).is_err());
    run(&mut engine, 5);
    let fire = |watts| Command::SetHeatInput {
        node: tank,
        power: Watt(watts),
    };
    engine.apply(fire(0.0)).unwrap();
    engine.apply(fire(2e5)).unwrap();
    let wanted = [
        (0, "fire"),
        (0, "set_pump_on"),
        (5, "set_heat_input"),
        (5, "set_heat_input"),
        (5, "fire"),
    ];
    assert_eq!(told(&engine), wanted.map(|(t, w)| (t, w.to_string())));

    let json = serde_json::to_value(engine.journal()).unwrap();
    let wanted = serde_json::json!({
        "since_tick": 0,
        "until_tick": 5,
        "alarm": { "at": { "node": tank.0 }, "kind": "fire", "severity": "alarm" },
    });
    assert_eq!(json[0], wanted);
    let wanted = serde_json::json!({
        "since_tick": 0,
        "command": serde_json::to_value(&stop).unwrap(),
    });
    assert_eq!(json[1], wanted);
    assert!(json[4].get("until_tick").is_none());
    let back: Vec<Entry> = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&back).unwrap(), json);
    // It is not on the snapshot.
    let s = serde_json::to_value(engine.snapshot()).unwrap();
    assert!(s.get("journal").is_none());
}

/// Two tanks on fire, the first put out: the end is written on its own entry.
#[test]
fn an_end_is_written_on_what_ended() {
    let mut engine = plant(scenario!("tank_pump_valve"), "newton");
    let s = run(&mut engine, 1);
    let tanks = ["supply_tank", "receiving_tank"].map(|name| node(&s, name).id);
    let fire = |node, watts| Command::SetHeatInput {
        node,
        power: Watt(watts),
    };
    engine.apply(fire(tanks[0], 1e5)).unwrap();
    engine.apply(fire(tanks[1], 1e5)).unwrap();
    run(&mut engine, 4);
    engine.apply(fire(tanks[0], 0.0)).unwrap();
    let [out, burning] = tanks.map(AlarmPoint::Node);
    let wanted = [
        (out, AlarmKind::Fire, 1, Some(5)),
        (burning, AlarmKind::Fire, 1, None),
    ];
    assert_eq!(stretches(engine.journal()), wanted);
}

fn condenser(s: &mut Snapshot) -> &mut CondenserOperation {
    let ran = s.nodes.iter_mut().find_map(|n| n.column_operation.as_mut());
    let holdup = ran.unwrap().holdup.as_mut().unwrap();
    holdup.condenser.as_mut().unwrap()
}

/// The drum's pressure is the lowest; a column built for a vacuum is not in one.
#[test]
fn a_vacuum_is_under_the_atmosphere_and_not_meant() {
    let mut engine = plant(scenario!("crude_unit_overhead"), "newton");
    let calm = run(&mut engine, 3);
    let raised = |change: &dyn Fn(&mut CondenserOperation)| {
        let mut s = calm.clone();
        change(condenser(&mut s));
        let kinds = standing(&engine.graph, &s, &[]);
        kinds.iter().any(|a| a.kind == AlarmKind::ColumnInVacuum)
    };
    let air = P_ATM.value();
    let drum = |c: &mut CondenserOperation, pa| c.overhead.as_mut().unwrap().drum_pressure_pa = pa;
    assert!(!raised(&|_| {}));
    assert!(!raised(&|c| drum(c, air)));
    assert!(raised(&|c| drum(c, air - 1.0)));
    assert!(!raised(&|c| {
        drum(c, air - 1.0);
        c.set_pressure_pa = air - 1.0;
    }));
    assert!(!raised(&|c| {
        c.overhead = None;
        c.pressure_pa = air;
    }));
    assert!(raised(&|c| {
        c.overhead = None;
        c.pressure_pa = air - 1.0;
    }));
}

/// The pressure loop in MANUAL, winter water, half the feed (§86.3): the
/// column goes into a vacuum, and the history says who did what before it.
fn into_a_vacuum(solver: &str) {
    let mut engine = plant(scenario!("crude_unit_overhead"), solver);
    let s = run(&mut engine, 20);
    let by_name = |name: &str| s.controls.iter().find(|c| c.name == name).unwrap();
    let column = node(&s, "column").id;
    let feed = by_name("charge_flow");
    let kg_per_s = KgPerSec(feed.setpoint.magnitude() / 2.0);
    for command in [
        Command::SetControllerMode {
            loop_id: by_name("column_pressure").id,
            mode: ControlMode::Manual,
        },
        Command::SetCoolingWaterInlet {
            node: column,
            temperature: Kelvin(278.15),
        },
        Command::SetSetpoint {
            loop_id: feed.id,
            value: ControlledValue::Flow { kg_per_s },
        },
    ] {
        engine.apply(command).unwrap();
    }
    let mut s = run(&mut engine, 1);
    for _ in 0..15 * MINUTE {
        if s.alarms.iter().any(|a| a.kind == AlarmKind::ColumnInVacuum) {
            break;
        }
        s = run(&mut engine, 1);
    }
    let vacuum = s
        .alarms
        .iter()
        .find(|a| a.kind == AlarmKind::ColumnInVacuum);
    assert_eq!(vacuum.expect("in a vacuum").since_tick, s.tick);
    let lowest = condenser(&mut s).overhead.unwrap().drum_pressure_pa;
    assert!((0.95e5..P_ATM.value()).contains(&lowest), "{lowest}");
    let told = told(&engine);
    let what: Vec<_> = told.iter().map(|(_, w)| w.as_str()).collect();
    let by_hand: Vec<_> = what.iter().filter(|w| w.starts_with("set_")).collect();
    let wanted = [
        "set_controller_mode",
        "set_cooling_water_inlet",
        "set_setpoint",
    ];
    assert_eq!(by_hand, wanted.iter().collect::<Vec<_>>());
    assert_eq!(what.last(), Some(&"column_in_vacuum"), "{what:?}");
}

#[test]
fn slow_a_column_goes_into_a_vacuum_newton() {
    into_a_vacuum("newton");
}

#[test]
fn slow_a_column_goes_into_a_vacuum_simple() {
    into_a_vacuum("simple");
}
