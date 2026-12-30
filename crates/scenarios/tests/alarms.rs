//! M101: what is wrong with the plant right now, as one list
//! (`Snapshot::alarms`, docs/DESIGN.md §101).
//!
//! 1. the shipped plants raise what their own stories are about, and one with
//!    nothing wrong writes no key at all;
//! 2. every other kind, read off the field that says it, and clear one step short;
//! 3. `since_tick` is the first snapshot that showed it: it does not depend on who
//!    looks, a command counts from where the plant stood, a return counts anew;
//! 4. the list drives nothing and is in the order a fault spread.

use crate::hydrocracker_mixed_plant::{node, plant, run, MINUTE};
use refinery_core::alarms::{standing, Alarm, AlarmKind, AlarmPoint, Severity};
use refinery_core::graph::{
    ControlAction, ControlMode, LeakRole, LiquidGuard, LiquidStop, NodeKind,
};
use refinery_core::snapshot::{
    self, Command, HoldupOperation, NodeSnapshot, PumpTwoPhaseSnapshot, Snapshot,
};
use refinery_core::traits::LevelLimit;
use refinery_core::units::{CubicMeter, KgPerSec, Pascal, SquareMeter, Watt};
use refinery_core::Engine;

macro_rules! scenario {
    ($name:literal) => {
        include_str!(concat!("../../../scenarios/", $name, ".toml"))
    };
}

const JOINED: &str = scenario!("crude_unit_hydrocracker_nitrogen_main");

/// What an alarm is about, by its name in the snapshot.
fn name(s: &Snapshot, at: AlarmPoint) -> String {
    match at {
        AlarmPoint::Node(id) => s.nodes[id.0 as usize].name.clone(),
        AlarmPoint::Pipe(id) => s.edges[id.0 as usize].name.clone(),
        AlarmPoint::Loop(id) => s.controls[id.0 as usize].name.clone(),
        AlarmPoint::Trip(id) => s.trips[id.0 as usize].name.clone(),
    }
}

/// The list as (kind, name, since).
fn listed(s: &Snapshot) -> Vec<(AlarmKind, String, u64)> {
    let mut all = Vec::new();
    for alarm in &s.alarms {
        assert_eq!(alarm.severity, alarm.kind.severity());
        all.push((alarm.kind, name(s, alarm.at), alarm.since_tick));
    }
    all
}

fn expect(src: &str, ticks: u32, wanted: &[(AlarmKind, &str, u64)]) {
    for solver in ["newton", "simple"] {
        let s = run(&mut plant(src, solver), ticks);
        let found = listed(&s);
        let found: Vec<_> = found.iter().map(|(k, n, t)| (*k, n.as_str(), *t)).collect();
        assert_eq!(found, wanted, "{solver}");
    }
}

#[test]
fn a_plant_with_nothing_wrong_writes_no_key() {
    let mut engine = plant(scenario!("tank_pump_valve"), "newton");
    for s in [engine.snapshot(), run(&mut engine, 50)] {
        assert!(s.alarms.is_empty());
        let json = serde_json::to_value(&s).unwrap();
        assert!(json.get("alarms").is_none());
        let back: Snapshot = serde_json::from_value(strip_nan(json)).unwrap();
        assert!(back.alarms.is_empty());
    }
}

/// JSON has no NaN: an unsolved pressure is written `null`, which no `f64` reads.
fn strip_nan(mut json: serde_json::Value) -> serde_json::Value {
    for (list, keys) in [
        ("nodes", &["pressure_pa", "temperature_k"][..]),
        ("edges", &["dissipation_w"][..]),
    ] {
        for item in json[list].as_array_mut().unwrap() {
            for key in keys {
                if item[*key].is_null() {
                    item[*key] = 0.0.into();
                }
            }
        }
    }
    json
}

#[test]
fn the_shipped_plants_raise_their_own_stories() {
    use AlarmKind::*;
    expect(
        scenario!("tank_overflow"),
        2900,
        &[(TankOverflowing, "receiving_tank", 2859)],
    );
    expect(
        scenario!("tank_overfill_trip"),
        1300,
        &[(TripFired, "receiving_high_level", 1236)],
    );
    expect(
        scenario!("tank_runs_dry"),
        1300,
        &[(TankDry, "buffer_tank", 1227)],
    );
    expect(
        scenario!("relief_twin_vessels"),
        1000,
        &[(ReliefLifting, "psv1", 158), (ReliefLifting, "psv2", 853)],
    );
    // One cause, two things to see: the tubes stay burst when the hole is patched.
    expect(
        scenario!("furnace_dry_fired"),
        1800,
        &[
            (TubesBurst, "heater", 1766),
            (PipeLeaking, "heated_line", 1766),
        ],
    );
    expect(
        scenario!("hydrocracker_wall_failure"),
        2800,
        &[
            (WallFailed, "bed", 2750),
            (PipeLeaking, "product_line", 2750),
        ],
    );
    // The coil's trip let go at 321 and did not hand its furnace back.
    expect(
        scenario!("furnace_restart_permissive"),
        400,
        &[
            (TripFired, "hold_tank_high_level", 266),
            (NotRestarted, "heater", 321),
        ],
    );
    // A pump that declares the head it needs, and one that does not. The first
    // reads its suction from the second tick, and says nothing before.
    expect(scenario!("pump_cavitation_flow_limit"), 1, &[]);
    expect(
        scenario!("pump_cavitation_flow_limit"),
        20,
        &[(PumpSuctionShort, "feed_pump", 2)],
    );
    expect(
        scenario!("cavitating_pump"),
        20,
        &[(PumpCavitating, "suction", 1)],
    );
}

fn empty_column() -> (Engine, Snapshot) {
    let mut engine = plant(scenario!("crude_unit_empty"), "newton");
    let s = run(&mut engine, 5);
    (engine, s)
}

#[test]
fn an_empty_column_says_what_it_lacks() {
    use AlarmKind::*;
    let (_, s) = empty_column();
    let kinds: Vec<_> = s.alarms.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [DrawCutBack, TraysWeeping, DrumDry, BaseDry]);
}

/// `s` with its node `at` changed, and the alarms it then has on that node.
fn raised(
    engine: &Engine,
    s: &Snapshot,
    at: &str,
    change: impl Fn(&mut NodeSnapshot),
) -> Vec<AlarmKind> {
    let mut s = s.clone();
    let changed = s.nodes.iter_mut().find(|n| n.name == at).unwrap();
    change(changed);
    let id = changed.id;
    standing(&engine.graph, &s, &[])
        .iter()
        .filter(|a| a.at == AlarmPoint::Node(id))
        .map(|a| a.kind)
        .collect()
}

#[test]
fn a_column_with_each_limit_passed() {
    use AlarmKind::*;
    let mut engine = plant(JOINED, "newton");
    let s = run(&mut engine, 3);
    assert_eq!(listed(&s), []);
    let holdup = |change: &dyn Fn(&mut HoldupOperation)| {
        raised(&engine, &s, "column", |n| {
            let ran = n.column_operation.as_mut().unwrap();
            change(ran.holdup.as_mut().unwrap());
        })
    };
    assert_eq!(holdup(&|_| {}), []);
    for (limit, drum, base) in [
        (LevelLimit::Dry, DrumDry, BaseDry),
        (LevelLimit::Full, DrumFull, BaseFull),
        (LevelLimit::BackedUp, DrumBackedUp, BaseFull),
    ] {
        assert_eq!(holdup(&|h| h.drum_limit = limit), [drum]);
        assert_eq!(holdup(&|h| h.base_limit = limit), [base]);
    }
    assert_eq!(holdup(&|h| h.drum_loop_at_max = true), [DrumLoopAtMax]);
    assert_eq!(holdup(&|h| h.base_loop_at_max = true), [BaseLoopAtMax]);
    // One pressure, one alarm: the worst it has come to. A hair over its target
    // is its loop at work, until the loop has all of the condenser.
    let pressure = |capacity, design, ceiling| {
        holdup(&|h| {
            let condenser = h.condenser.as_mut().unwrap();
            condenser.at_capacity = capacity;
            condenser.at_design = design;
            condenser.at_ceiling = ceiling;
        })
    };
    assert_eq!(pressure(true, false, false), []);
    let over = |mode, output| {
        let mut s = s.clone();
        let ran = s.nodes.iter_mut().find_map(|n| n.column_operation.as_mut());
        let condenser = ran.unwrap().holdup.as_mut().unwrap().condenser.as_mut();
        condenser.unwrap().at_capacity = true;
        let held = &mut s.controls[0];
        (held.mode, held.output) = (mode, output);
        held.measurement = Some(held.setpoint.with_magnitude(1.24e5));
        standing(&engine.graph, &s, &[])
            .iter()
            .map(|a| a.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(over(ControlMode::Auto, 0.9), []);
    // One entry, the column's, and not its loop's beside it.
    assert_eq!(over(ControlMode::Auto, 1.0), [ColumnPressureHigh]);
    assert_eq!(over(ControlMode::Manual, 0.9), [ColumnPressureHigh]);
    assert_eq!(pressure(true, true, false), [ColumnAtDesignPressure]);
    assert_eq!(pressure(true, true, true), [ColumnReliefOverwhelmed]);
    let boiling = holdup(&|h| {
        let condenser = h.condenser.as_mut().unwrap();
        condenser.water.as_mut().unwrap().boiling = true;
    });
    assert_eq!(boiling, [CoolingWaterBoiling]);

    let column = |change: &dyn Fn(&mut NodeSnapshot)| raised(&engine, &s, "column", change);
    let trays = |n: &mut NodeSnapshot| n.column_operation.as_mut().unwrap().trays_flooding.push(3);
    assert_eq!(column(&trays), [TraysFlooding]);
    let loops = |n: &mut NodeSnapshot| {
        let ran = n.column_operation.as_mut().unwrap();
        ran.loops[1].at_capacity = true;
        ran.loops[2].short_kg_s = 0.5;
    };
    assert_eq!(
        column(&loops),
        [PumparoundCoolerAtCapacity, PumparoundShort]
    );
    assert_eq!(
        column(&|n| n.column_flooded = Some("water".into())),
        [ColumnWaterFlooded]
    );
    assert_eq!(
        column(&|n| {
            n.column_reboiler_declined = Some(snapshot::ReboilerDeclined {
                asked_w: 1e7,
                reason: "too much".into(),
            });
        }),
        [AlarmKind::ReboilerDeclined]
    );
    assert_eq!(
        column(&|n| {
            n.column_draws_cut_back = vec![snapshot::DrawCutBack {
                draw: 1,
                of_declared: 0.4,
            }];
        }),
        [AlarmKind::DrawCutBack]
    );
}

#[test]
fn a_machine_with_each_limit_passed() {
    use AlarmKind::*;
    let mut engine = plant(JOINED, "newton");
    let s = run(&mut engine, 3);
    let vapour = PumpTwoPhaseSnapshot {
        void_fraction: 0.05,
        head_multiplier: 0.2,
        pressure_rise_pa: 1e5,
    };
    let pump = |running: bool, locked: bool, gassy: bool, npsh: f64| {
        raised(&engine, &s, "charge_pump", |n| {
            let NodeKind::Pump { on, gas_locked, .. } = &mut n.kind else {
                panic!("a pump")
            };
            (*on, *gas_locked) = (running, locked);
            n.pump_two_phase = gassy.then_some(vapour);
            n.pump_suction.as_mut().unwrap().npsh_available_m = npsh;
        })
    };
    let NodeKind::Pump {
        suction: Some(needs),
        ..
    } = &node(&s, "charge_pump").kind
    else {
        panic!("a pump that declares its suction")
    };
    let needs = needs.npsh_required.value();
    // At what it requires it is served; the worst cause is the one named.
    assert_eq!(pump(true, false, false, needs), []);
    assert_eq!(pump(true, false, false, needs - 0.01), [PumpSuctionShort]);
    assert_eq!(pump(true, false, true, 0.0), [PumpDrawingVapour]);
    assert_eq!(pump(true, true, true, 0.0), [PumpGasLocked]);
    assert_eq!(pump(false, false, true, 0.0), []);

    let compressor = |share: f64, state: LiquidStop| {
        raised(&engine, &s, "compressor", |n| {
            let NodeKind::Compressor { liquid, .. } = &mut n.kind else {
                panic!("a compressor")
            };
            *liquid = Some(LiquidGuard {
                share,
                state,
                ..LiquidGuard::new(true, 0.005, CubicMeter(0.5))
            });
        })
    };
    let at_tick = 4;
    assert_eq!(compressor(0.004, LiquidStop::Clear), []);
    assert_eq!(
        compressor(0.005, LiquidStop::Clear),
        [CompressorDrawingLiquid]
    );
    assert_eq!(
        compressor(0.0, LiquidStop::Tripped { at_tick }),
        [CompressorLiquidTrip]
    );
    assert_eq!(
        compressor(0.0, LiquidStop::Wrecked { at_tick }),
        [CompressorWrecked]
    );

    // The loops: at the top of the range, in AUTO, and still asking.
    let on_loop = |change: &dyn Fn(&mut snapshot::ControlSnapshot)| {
        let mut s = s.clone();
        change(&mut s.controls[1]);
        standing(&engine.graph, &s, &[])
            .iter()
            .map(|a| (a.at, a.kind))
            .collect::<Vec<_>>()
    };
    let measured = s.controls[1].setpoint;
    let asking = |by: f64, output: f64| {
        on_loop(&|c| {
            // Reverse: under the target it asks for more.
            assert_eq!(c.action, ControlAction::Reverse);
            c.output = output;
            c.measurement = Some(measured.with_magnitude(measured.magnitude() + by));
        })
    };
    let at = AlarmPoint::Loop(s.controls[1].id);
    assert_eq!(asking(-1.0, 1.0), [(at, LoopAtMax)]);
    // Stepping off its stop and back (C50) is one alarm, not many.
    assert_eq!(asking(-1.0, 0.997), [(at, LoopAtMax)]);
    assert_eq!(asking(-1.0, 0.98), []);
    assert_eq!(asking(1.0, 1.0), []);
    let by_hand = on_loop(&|c| {
        c.mode = ControlMode::Manual;
        c.output = 1.0;
        c.measurement = Some(measured.with_magnitude(0.0));
    });
    assert_eq!(by_hand, []);
}

/// A spring vent on a gas space is built to open: not the alarm a relief is.
#[test]
fn a_vent_is_not_a_relief() {
    let mut engine = plant(scenario!("crude_unit_hydrocracker_offgas"), "newton");
    let s = run(&mut engine, 2);
    for (valve, kind) in [
        ("drum_vent", AlarmKind::VentLifting),
        ("column_psv", AlarmKind::ReliefLifting),
    ] {
        let id = node(&s, valve).id;
        let on_valve = |kg_s: f64| {
            let mut s = s.clone();
            let out = s.edges.iter_mut().find(|e| e.from == id).unwrap();
            out.stream.mass_flow = KgPerSec(kg_s);
            standing(&engine.graph, &s, &[])
                .iter()
                .filter(|a| a.at == AlarmPoint::Node(id))
                .map(|a| a.kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(on_valve(0.0), []);
        assert_eq!(on_valve(0.1), [kind]);
    }
}

#[test]
fn cooling_lost_is_said_at_once() {
    let mut engine = plant(JOINED, "newton");
    let node = node(&run(&mut engine, 2), "column").id;
    send(
        &mut engine,
        Command::SetCondenserCooling { node, on: false },
    );
    let lost = (AlarmKind::CoolingLost, "column".to_string(), 2);
    assert_eq!(listed(&engine.snapshot()), [lost]);
    send(&mut engine, Command::SetCondenserCooling { node, on: true });
    assert_eq!(listed(&engine.snapshot()), []);
}

fn send(engine: &mut Engine, cmd: Command) {
    engine.apply(cmd).unwrap();
}

/// A fire and a hole made between ticks count from the tick the plant stood at,
/// go when they are put right, and count anew when they come back.
#[test]
fn a_command_counts_from_where_the_plant_stood() {
    let mut engine = plant(scenario!("leaking_line"), "newton");
    let s = run(&mut engine, 10);
    assert_eq!(listed(&s), []);
    let pump = s.nodes.iter().find(|n| n.name == "receiving_tank").unwrap();
    let heat = |engine: &mut Engine, watts: f64| {
        let watts = Watt(watts);
        send(
            engine,
            Command::SetHeatInput {
                node: pump.id,
                power: watts,
            },
        );
    };
    heat(&mut engine, 1e5);
    let fire = |since| (AlarmKind::Fire, "receiving_tank".to_string(), since);
    assert_eq!(listed(&engine.snapshot()), [fire(10)]);
    let line = s
        .edges
        .iter()
        .find(|e| matches!(engine.graph.pipe(e.id).leak, LeakRole::Punctureable { .. }))
        .unwrap();
    send(
        &mut engine,
        Command::PuncturePipe {
            edge: line.id,
            area: SquareMeter(1e-4),
        },
    );
    // Nothing has flowed out of it until the next solve.
    assert_eq!(listed(&engine.snapshot()), [fire(10)]);
    let leak = (AlarmKind::PipeLeaking, line.name.clone(), 11);
    assert_eq!(listed(&run(&mut engine, 5)), [fire(10), leak.clone()]);
    heat(&mut engine, 0.0);
    assert_eq!(listed(&engine.snapshot()), std::slice::from_ref(&leak));
    run(&mut engine, 5);
    heat(&mut engine, 1e5);
    // Back, and younger than the leak now.
    assert_eq!(listed(&run(&mut engine, 5)), [leak, fire(20)]);
}

/// The nitrogen main lost with the feed drum's vent stuck open (§99): no trip sees
/// it, and the list tells it in the order it spread, each link raised once.
fn a_fault_that_spreads(solver: &str) {
    let mut engine = plant(JOINED, solver);
    assert_eq!(listed(&run(&mut engine, 120)), []);
    let at = |engine: &Engine, name: &str| engine.graph.find_node(name).unwrap();
    let vent = at(&engine, "blanket_vent");
    let main = at(&engine, "nitrogen_main");
    let by_hand = r#"{"cmd":"set_controller_mode","loop_id":11,"mode":"manual"}"#;
    send(&mut engine, serde_json::from_str(by_hand).unwrap());
    let (opening, pressure) = (1.0, Pascal(101_325.0));
    send(
        &mut engine,
        Command::SetValveOpening {
            node: vent,
            opening,
        },
    );
    send(
        &mut engine,
        Command::SetReservoirPressure {
            node: main,
            pressure,
        },
    );
    let s = run(&mut engine, 20 * MINUTE);
    let kinds: Vec<_> = listed(&s).into_iter().map(|(k, n, _)| (k, n)).collect();
    let wanted = [
        (AlarmKind::LoopAtMax, "blanket_supply_pressure"),
        (AlarmKind::PumpSuctionShort, "charge_pump"),
        (AlarmKind::LoopAtMax, "charge_oil_flow"),
    ];
    assert_eq!(kinds, wanted.map(|(k, n)| (k, n.to_string())));
    let minutes = |i: usize| (s.alarms[i].since_tick as f64 - 120.0) / f64::from(MINUTE);
    assert!((0.3..2.0).contains(&minutes(0)), "{}", minutes(0));
    assert!((6.0..10.0).contains(&minutes(1)), "{}", minutes(1));
    assert!((11.0..16.0).contains(&minutes(2)), "{}", minutes(2));
}

#[test]
fn slow_a_fault_that_spreads_reads_downwards_newton() {
    a_fault_that_spreads("newton");
}

#[test]
fn slow_a_fault_that_spreads_reads_downwards_simple() {
    a_fault_that_spreads("simple");
}

/// What the plant was loaded with stands from tick 0.
#[test]
fn a_fire_from_load_counts_from_zero() {
    let mut engine = plant(scenario!("tank_pump_valve"), "newton");
    let tank = engine.graph.node_ids().next().unwrap();
    engine.graph.node_mut(tank).heat_input = Watt(1e5);
    assert_eq!(engine.snapshot().alarms[0].since_tick, 0);
    assert_eq!(run(&mut engine, 3).alarms[0].since_tick, 0);
}

/// Two runs, one looked at every tick and one only at the end, say the same.
#[test]
fn who_looks_changes_nothing() {
    let src = scenario!("relief_pop_cycle");
    let (mut watched, mut alone) = (plant(src, "newton"), plant(src, "newton"));
    let mut lifts: Vec<Alarm> = Vec::new();
    for _ in 0..500 {
        let s = run(&mut watched, 1);
        for alarm in s.alarms {
            if lifts.last() != Some(&alarm) {
                lifts.push(alarm);
            }
        }
    }
    // A pop valve chatters: each lift is its own.
    assert!(lifts.len() > 3, "{}", lifts.len());
    assert!(lifts.windows(2).all(|w| w[0].since_tick < w[1].since_tick));
    let (a, b) = (watched.snapshot(), run(&mut alone, 500));
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap()
    );
}

#[test]
fn an_alarm_on_the_wire() {
    let s = run(&mut plant(scenario!("relief_twin_vessels"), "newton"), 200);
    let json = serde_json::to_value(&s.alarms).unwrap();
    let psv = node(&s, "psv1").id.0;
    let wanted = serde_json::json!([{
        "at": { "node": psv },
        "kind": "relief_lifting",
        "severity": "alarm",
        "since_tick": 158,
    }]);
    assert_eq!(json, wanted);
    assert!(Severity::Notice < Severity::Warning && Severity::Warning < Severity::Alarm);
}
