//! M96.1 — a reflux drum's vent on a pressure controller (docs/DESIGN.md §95):
//! `column_off_gas.rs`'s fixture, its spring vent made a control valve with a
//! loop of its own, declared inline.
//!
//! 1. refusals, each by name;
//! 2. at rest it stands shut and the plant is the spring vent's;
//! 3. most of the cooling water lost, the drum settles on the loop's target,
//!    which the spring vent stands over: every tick the valve's position by the
//!    controller's own law, its flow by hand, the books closed; a new target is
//!    met; a hand on the valve holds it; the water back, it shuts by itself.

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlMode, ControlledValue, NodeKind};
use refinery_core::snapshot::Command;
use refinery_core::units::Pascal;

use crate::column_empty::{refused, run, state, Books, FLARE_PIPE};
use crate::column_make_up_gas::{drum, pipe};
use crate::column_off_gas::{
    books, engine, off_gas, off_gas_alone, over_the_drum, valve_by_hand, water, with_off_gas,
    OFF_GAS, SMALL, VENT, VENT_SET,
};

/// The spring's own lines, and the loop's numbers.
const SPRING: &str = "set_pressure_bar = 1.25\naccumulation_bar = 0.10\n";
const GAIN_PER_BAR: f64 = 16.0;
const INTEGRAL_S: f64 = 30.0;
const DT: f64 = 0.1;
const LOOP: &str = "
[[controls]]
name = \"drum_vent_pressure\"
measurement = { node = \"column\", variable = \"pressure\" }
actuator = \"drum_vent\"
algorithm = \"pi\"
mode = \"auto\"
setpoint_bar = 1.25
gain_per_bar = 16.0
integral_time_s = 30.0
initial_output = 0.0
";

/// `src` with its spring vent a control valve on a loop.
fn controlled(src: &str) -> String {
    let small = SMALL.replace("100.0", "1500.0");
    assert_eq!(src.matches(&small).count(), 1);
    let vent = src.find("[nodes.drum_vent]").unwrap();
    let at = vent + src[vent..].find(SPRING).unwrap();
    let mut out = src.to_string();
    out.replace_range(at..at + SPRING.len(), "opening = 0.0\n");
    out.replace(&small, &small.replace("relief_valve", "valve")) + LOOP
}

/// **Refused where nothing holds the pressure with it**, each by name.
#[test]
fn a_control_valve_vent_is_refused_without_its_loop() {
    let src = controlled(&off_gas_alone());
    let says = |src: &str, from: &str, to: &str, words: &[&str]| {
        assert!(src.contains(from), "{from}");
        let e = refused(&src.replace(from, to));
        for word in words {
            assert!(e.contains(word), "{word}: {e}");
        }
    };
    says(&src, LOOP, "", &["no loop drives", "off_gas.vent"]);
    let of_the_column = "node = \"column\", variable = \"pressure\" }\nactuator = \"drum_vent\"";
    says(
        &src,
        of_the_column,
        "node = \"flare\", variable = \"pressure\" }\nactuator = \"drum_vent\"",
        &["does not measure 'column''s pressure"],
    );
    says(
        &src,
        "setpoint_bar = 1.25",
        "setpoint_bar = 1.23",
        &["is not above the 1.23000 bar"],
    );
    says(
        &src,
        "initial_output = 0.0\n",
        "initial_output = 0.2\n",
        &["starts open", "initial_output = 0.2"],
    );
    says(
        &src,
        "opening = 0.0\nx_t",
        "opening = 0.1\nx_t",
        &["starts open", "opening = 0.1"],
    );
    // Nitrogen alone through a control valve: no such vent.
    let both = controlled(&with_off_gas());
    says(
        &both,
        &format!(", {OFF_GAS}"),
        "",
        &["make_up_gas.vent", "declare off_gas"],
    );
}

/// **At rest it is shut**, every stream the spring vent's plant's. Not to the bit:
/// a controller standing on its stop answers a RISING pressure before the target
/// is reached (its memory is what gives the stop at the error it stands at), so
/// the first ticks' settling, 2.5 Pa, puffs a few grams out.
#[test]
fn at_rest_the_controlled_vent_is_shut_and_nothing_moves() {
    let mut with = engine(&controlled(&with_off_gas()), "newton");
    let mut spring = engine(&with_off_gas(), "newton");
    let mut let_go = 0.0;
    for _ in 0..100 {
        let_go += off_gas(&run(&mut with, 1)).vent_kg_s * DT;
    }
    let (a, b) = (with.snapshot(), run(&mut spring, 100));
    assert_eq!((off_gas(&a).opening, off_gas(&a).vent_kg_s), (0.0, 0.0));
    let mut worst = 0.0_f64;
    for e in &b.edges {
        let other = pipe(&a, &e.name).mass_flow.value();
        worst = worst.max((e.stream.mass_flow.value() - other).abs());
    }
    println!("M96.1 at rest: {let_go:.1e} kg let go, then to {worst:.1e} kg/s");
    assert!(let_go < 1e-3 && worst < 1e-5, "{let_go} {worst}");
    assert!((drum(&a) - drum(&b)).abs() < 1e-2);
}

/// Where the vent's valve stands.
fn stands(engine: &Engine) -> f64 {
    let valve = engine.graph.find_node("drum_vent").unwrap();
    match engine.graph.node(valve).kind {
        NodeKind::Valve { opening, .. } => opening,
        _ => panic!("the vent is a valve"),
    }
}

fn held_on_little_water(solver: &str) {
    let mut engine = engine(&controlled(&with_off_gas()), solver);
    run(&mut engine, 20);
    let of = Books::of(&engine);
    water(&mut engine, 200.0);
    // The controller by hand: `u = K·e + b`, `b` moved by `K/T_i·e·dt` while
    // `u` is on neither stop, and to what gives the stop while it is.
    let mut memory = f64::NAN;
    let (mut worst_u, mut worst_flow, mut most) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut worst_mass, mut worst_heat) = (0.0_f64, 0.0_f64);
    for tick in 0..3000 {
        let before = state(&engine);
        let stood = stands(&engine);
        let error = (before.drum_pressure.unwrap().value() - VENT_SET) / 1e5;
        let s = run(&mut engine, 1);
        if tick == 0 {
            // Shut at rest: its memory is what gives the stop.
            memory = -GAIN_PER_BAR * error;
        } else {
            let asked = GAIN_PER_BAR * error + memory;
            worst_u = worst_u.max((stands(&engine) - asked.clamp(0.0, 1.0)).abs());
            memory = if (0.0..=1.0).contains(&asked) {
                memory + GAIN_PER_BAR / INTEGRAL_S * error * DT
            } else {
                asked.clamp(0.0, 1.0) - GAIN_PER_BAR * error
            };
        }
        // A tick's stream is the drum's and the valve's as the last one left them.
        let (y, _) = over_the_drum(&engine, &before);
        let by_hand = valve_by_hand(
            &engine,
            &y,
            before.drum_pressure.unwrap().value(),
            before.drum_temperature.value(),
            if stood < 1e-6 { 0.0 } else { stood },
        );
        let g = off_gas(&s);
        assert_eq!(pipe(&s, VENT).mass_flow.value(), g.vent_kg_s);
        assert_eq!(g.opening, if stood < 1e-6 { 0.0 } else { stood });
        worst_flow = worst_flow.max((by_hand - g.vent_kg_s).abs());
        let (mass, heat) = books(&of, &engine, &s, &before);
        worst_mass = worst_mass.max(mass.abs());
        worst_heat = worst_heat.max(heat.abs());
        most = most.max(drum(&s));
    }
    let s = engine.snapshot();
    let vented = off_gas(&s).vent_kg_s;
    println!(
        "M96.1 {solver}: drum at most {most:.0} Pa, at the end {:.1}; vent {vented:.3} kg/s at \
         {:.3}; by hand: position to {worst_u:.1e}, flow {worst_flow:.1e}; books \
         {worst_mass:.1e} kg/s {worst_heat:.1} W",
        drum(&s),
        off_gas(&s).opening
    );
    assert!(
        worst_u < 1e-9 && worst_flow < 1e-6,
        "{worst_u} {worst_flow}"
    );
    assert!(
        worst_mass < 1e-8 && worst_heat < 20.0,
        "{worst_mass} {worst_heat}"
    );
    // The vapour it must pass is still falling after five minutes, and a PI loop
    // trails a ramp: 0.003 bar.
    assert!((drum(&s) - VENT_SET).abs() < 400.0, "{}", drum(&s));
    assert!(most < 1.29e5 && vented > 0.5, "{most} {vented}");
    assert_eq!(pipe(&s, FLARE_PIPE).mass_flow.value(), 0.0, "no relief");

    // A higher target is met, and lets less go.
    let named = |c: &&refinery_core::snapshot::ControlSnapshot| c.name == "drum_vent_pressure";
    let id = s.controls.iter().find(named).unwrap().id;
    engine
        .apply(Command::SetSetpoint {
            loop_id: id,
            value: ControlledValue::Pressure { pa: Pascal(1.30e5) },
        })
        .unwrap();
    let s = run(&mut engine, 3000);
    println!(
        "M96.1 {solver}: at 1.30 bar {:.1} Pa, {:.3} kg/s",
        drum(&s),
        off_gas(&s).vent_kg_s
    );
    assert!((drum(&s) - 1.30e5).abs() < 400.0, "{}", drum(&s));
    assert!(off_gas(&s).vent_kg_s < vented);

    // A hand on it: refused while the loop has it, then where it is put.
    let valve = engine.graph.find_node("drum_vent").unwrap();
    let shut = Command::SetValveOpening {
        node: valve,
        opening: 0.0,
    };
    let mode = |mode| Command::SetControllerMode { loop_id: id, mode };
    assert!(engine.apply(shut.clone()).is_err());
    engine.apply(mode(ControlMode::Manual)).unwrap();
    engine.apply(shut).unwrap();
    let s = run(&mut engine, 300);
    assert_eq!(off_gas(&s).vent_kg_s, 0.0);
    println!("M96.1 {solver}: shut by hand, {:.0} Pa", drum(&s));
    assert!(drum(&s) > 1.305e5, "it climbs: {}", drum(&s));
    engine.apply(mode(ControlMode::Auto)).unwrap();

    water(&mut engine, 1000.0);
    let s = run(&mut engine, 4000);
    println!("M96.1 {solver}: the water back, drum {:.0} Pa", drum(&s));
    assert_eq!(off_gas(&s).vent_kg_s, 0.0, "shut by itself");
    assert!((drum(&s) - 1.23e5).abs() < 0.01e5, "{}", drum(&s));
}

#[test]
fn slow_the_vents_loop_holds_the_drum_on_its_target_newton() {
    held_on_little_water("newton");
}

#[test]
fn slow_the_vents_loop_holds_the_drum_on_its_target_simple() {
    held_on_little_water("simple");
}
