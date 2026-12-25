//! M92.4f: the second standalone hydrocracker with its hydrogen IN its oil,
//! `scenarios/hydrocracker_mixed_hot_gas.toml` (docs/DESIGN.md §89.13): the first
//! one's reactor and loop, the gas and the oil each heated alone.
//!
//! 1. the same calm day as "mix, then heat", for the same heat, and the purge shut;
//! 2. the first plant's two losses, the quenches and the makeup;
//! 3. the compressor stopped: the gas heater's tubes saved by the trip, burst
//!    without it;
//! 4. a hole in the oil line that takes more than the charge.

use crate::hydrocracker_mixed_plant::{
    bed_c, drum_bar, edge, flow, node, plant, purity, run, shut, the_makeup_lost,
    the_quenches_lost, tripped, uncracked, MINUTE, PLANT as MIX_THEN_HEAT,
};
use refinery_core::graph::{ControlMode, NodeKind, TubeState};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::SquareMeter;
use refinery_core::Engine;

const PLANT: &str = include_str!("../../../scenarios/hydrocracker_mixed_hot_gas.toml");
const KELVIN: f64 = 273.15;

/// A furnace's tubes: their metal [°C], and whether they hold.
fn tubes(s: &Snapshot, name: &str) -> (f64, bool) {
    match &node(s, name).kind {
        NodeKind::Furnace { coil, tubes, .. } => (
            coil.temperature.value() - KELVIN,
            matches!(tubes.state, TubeState::Intact),
        ),
        other => panic!("{name} is {other:?}"),
    }
}

/// What a furnace's coil took up of its duty [W], settled.
fn absorbed(s: &Snapshot, name: &str) -> f64 {
    let n = node(s, name);
    match &n.kind {
        NodeKind::Furnace { duty, .. } => duty.value() - n.flue_loss_w.unwrap(),
        other => panic!("{name} is {other:?}"),
    }
}

fn temperature_c(s: &Snapshot, pipe: &str) -> f64 {
    edge(s, pipe).stream.temperature.value() - KELVIN
}

/// Both layouts on the same oil, thirty minutes of each, and this one with its
/// purge shut. Which path the heat took in does not show past the first bed's inlet,
/// and the heat is the same but for what the recycle, a little larger here, takes.
#[test]
fn slow_heat_then_mix_runs_the_beds_as_mix_then_heat_does() {
    let warm = "temperature_c = 380.0";
    assert_eq!(MIX_THEN_HEAT.matches(warm).count(), 1);
    let other = MIX_THEN_HEAT.replace(warm, "temperature_c = 340.0");
    let settle = |src: &str, purge: bool| {
        let mut engine = plant(src, "newton");
        if !purge {
            shut(&mut engine, "purge_valve", None);
        }
        run(&mut engine, 30 * MINUTE)
    };
    let (here, there, closed) = std::thread::scope(|scope| {
        let here = scope.spawn(|| settle(PLANT, true));
        let there = scope.spawn(|| settle(&other, true));
        let closed = settle(PLANT, false);
        (here.join().unwrap(), there.join().unwrap(), closed)
    });
    for s in [&here, &there, &closed] {
        println!(
            "in {:.2}, beds {:.2} {:.2} {:.2}, uncracked {:.4}, {:.2} mol% hydrogen, makeup {:.3}",
            temperature_c(s, "reactor_inlet"),
            bed_c(s, "bed1"),
            bed_c(s, "bed2"),
            bed_c(s, "bed3"),
            uncracked(s),
            purity(s),
            flow(s, "makeup_line")
        );
        assert!((drum_bar(s) - 150.0).abs() < 0.1);
    }
    assert!((temperature_c(&here, "hot_gas_line") - 410.0).abs() < 0.5);
    assert!((temperature_c(&here, "oil_line") - 372.0).abs() < 0.1);
    let inlet = |s: &Snapshot| temperature_c(s, "reactor_inlet");
    assert!((inlet(&here) - inlet(&there)).abs() < 0.3);
    for bed in ["bed1", "bed2", "bed3"] {
        assert!(
            (bed_c(&here, bed) - bed_c(&there, bed)).abs() < 0.5,
            "{bed}"
        );
    }
    assert!((uncracked(&here) - uncracked(&there)).abs() < 0.005);
    assert!((purity(&here) - purity(&there)).abs() < 0.2);

    // The first law round both feeds: the oil from 340 °C and the gas from the
    // compressor to one inlet. The recycles differ by a percent or two, and the
    // difference is heated from the discharge to the inlet.
    let gas = |s: &Snapshot, pipe: &str| {
        let y = edge(s, pipe).stream.composition.fractions();
        let cp = 14_300.0 * y[4] + 2_230.0 * y[5];
        flow(s, pipe) * cp * (inlet(s) - temperature_c(s, "loop_line"))
    };
    let fired = absorbed(&here, "gas_heater") + absorbed(&here, "oil_furnace");
    let extra = fired - absorbed(&there, "furnace");
    let by_hand = gas(&here, "heater_inlet") - gas(&there, "recycle_line");
    println!("absorbed {fired:.4e} W, {extra:.3e} more; by hand {by_hand:.3e}");
    assert!((extra - by_hand).abs() < 5.0e4);

    assert!((purity(&here) - purity(&closed) - 3.3).abs() < 0.5);
    let saved = flow(&here, "makeup_line") - flow(&closed, "makeup_line");
    assert!((saved - 0.6).abs() < 0.05);
    assert!((0.002..0.02).contains(&(uncracked(&closed) - uncracked(&here))));
}

#[test]
fn slow_the_quenches_lost_trip_the_third_bed_with_the_gas_heated_alone_newton() {
    the_quenches_lost(PLANT, "newton");
}

#[test]
fn slow_the_quenches_lost_trip_the_third_bed_with_the_gas_heated_alone_simple() {
    the_quenches_lost(PLANT, "simple");
}

#[test]
fn slow_the_makeup_lost_cools_the_beds_with_the_gas_heated_alone_newton() {
    the_makeup_lost(PLANT, "newton", 5 * MINUTE);
}

#[test]
fn slow_the_makeup_lost_cools_the_beds_with_the_gas_heated_alone_simple() {
    the_makeup_lost(PLANT, "simple", MINUTE);
}

/// The compressor stopped with the gas heater fired by hand, so that no loop
/// takes its fire away for it.
fn compressor_stopped(src: &str, solver: &str) -> Engine {
    compressor_stopped_after(src, solver, 10)
}

fn compressor_stopped_after(src: &str, solver: &str, ticks: u32) -> Engine {
    let mut engine = plant(src, solver);
    let s = run(&mut engine, ticks);
    let loop_id = s
        .controls
        .iter()
        .find(|c| c.name == "gas_heater_outlet")
        .unwrap()
        .id;
    engine
        .apply(Command::SetControllerMode {
            loop_id,
            mode: ControlMode::Manual,
        })
        .unwrap();
    engine
        .apply(Command::SetCompressorOn {
            node: node(&s, "compressor").id,
            on: false,
        })
        .unwrap();
    engine
}

/// The trip on the recycle's flow: a second after the machine stops, both fires
/// and the charge are out, and the plant stands still, hot and at its pressure.
/// The oil furnace's coil is then a dead leg of liquid behind a shut valve, beside
/// a line of gas and oil at rest.
fn the_trip_saves_the_tubes(src: &str, solver: &str, ticks: u32) {
    let mut engine = compressor_stopped(src, solver);
    let s = run(&mut engine, 2);
    assert!(tripped(&s, "recycle_flow_low"));
    let (at, _) = tubes(&s, "gas_heater");
    let oil_at = tubes(&s, "oil_furnace").0;
    let beds = ["bed1", "bed2", "bed3"];
    let hot = beds.map(|bed| bed_c(&s, bed));
    let s = run(&mut engine, ticks);
    let (now, intact) = tubes(&s, "gas_heater");
    println!(
        "{solver}: tubes {at:.2} then {now:.2} °C, drum {:.2} bar",
        drum_bar(&s)
    );
    assert!(intact && at < 460.0);
    // No fire and no flow: the metal keeps what it has.
    assert!((now - at).abs() < 1e-6);
    assert!((tubes(&s, "oil_furnace").0 - oil_at).abs() < 1e-6);
    for pipe in ["charge_line", "feed_line", "oil_line", "hot_gas_line"] {
        assert!(flow(&s, pipe).abs() < 1e-4, "{pipe}: {}", flow(&s, pipe));
    }
    for (bed, hot) in beds.iter().zip(hot) {
        assert!((bed_c(&s, bed) - hot).abs() < 0.01, "{bed}");
    }
    assert!((drum_bar(&s) - 150.0).abs() < 2.0);
}

#[test]
fn slow_the_compressor_stopped_trips_the_fires_newton() {
    the_trip_saves_the_tubes(PLANT, "newton", 5 * MINUTE);
}

#[test]
fn slow_the_compressor_stopped_trips_the_fires_simple() {
    the_trip_saves_the_tubes(PLANT, "simple", 5);
}

/// The machine stopped at other moments. On each of these the game solver swung the
/// short pipes round the compressor's discharge for 5 000 sweeps and gave up.
fn the_trip_fires_whenever_it_stops(ticks: u32) {
    let mut engine = compressor_stopped_after(PLANT, "simple", ticks);
    let s = run(&mut engine, 3);
    assert!(tripped(&s, "recycle_flow_low"));
    assert!(tubes(&s, "gas_heater").1);
    assert!(flow(&s, "hot_gas_line").abs() < 1e-4);
}

#[test]
fn slow_the_compressor_stopped_after_40_ticks_simple() {
    the_trip_fires_whenever_it_stops(40);
}

#[test]
fn slow_the_compressor_stopped_after_200_ticks_simple() {
    the_trip_fires_whenever_it_stops(200);
}

/// The same with an open valve for the oil line's check valve. A line at rest then
/// carries the solver's rounding, of either sign, into the furnace's coil.
#[test]
fn slow_the_compressor_stopped_with_no_check_valve_on_the_oil_simple() {
    let check = "[nodes.oil_check]\ntype = \"check_valve\"\nkv = 600.0\nfull_open_bar = 0.1\n";
    assert_eq!(PLANT.matches(check).count(), 1);
    let open = "[nodes.oil_check]\ntype = \"valve\"\nkv = 600.0\nopening = 1.0\n";
    the_trip_saves_the_tubes(&PLANT.replace(check, open), "simple", 5);
}

/// The same without the trip: no gas takes the fire's heat away, and the tubes
/// climb to their limit in about half a minute. The check valve keeps the oil from
/// running back through the heater meanwhile; once they burst, the reactor feeds
/// the fire through the line that is left.
fn the_tubes_burst_without_the_trip(solver: &str) {
    let trip = "[[trips]]\nname = \"recycle_flow_low\"";
    let bare = PLANT.split(trip).next().unwrap();
    assert!(bare.len() < PLANT.len());
    let mut engine = compressor_stopped(bare, solver);
    let mut ticks = 0;
    loop {
        let s = run(&mut engine, 1);
        ticks += 1;
        let (at, intact) = tubes(&s, "gas_heater");
        if !intact {
            let s = run(&mut engine, 5);
            let (now, _) = tubes(&s, "gas_heater");
            let back = -flow(&s, "hot_gas_line__downstream");
            println!("{solver}: burst after {ticks} ticks at {at:.1} °C, then {now:.1}, {back:.2} kg/s to the fire");
            assert!(back > 0.5 && now > at + 10.0);
            break;
        }
        assert!(flow(&s, "hot_gas_line").abs() < 1e-4);
        assert!(ticks < 2 * MINUTE, "{at:.1} °C");
    }
    assert!((60..80).contains(&ticks), "{ticks}");
}

#[test]
fn slow_the_tubes_burst_without_the_trip_newton() {
    the_tubes_burst_without_the_trip("newton");
}

#[test]
fn slow_the_tubes_burst_without_the_trip_simple() {
    the_tubes_burst_without_the_trip("simple");
}

/// A 10 cm² hole in the oil line, more than the charge can feed: all of it goes out,
/// and the check valve ahead of the first bed keeps the reactor's gas and oil in.
fn a_hole_takes_the_charge_alone(solver: &str) {
    let mut engine = plant(PLANT, solver);
    let s = run(&mut engine, 10);
    engine
        .apply(Command::PuncturePipe {
            edge: edge(&s, "oil_line").id,
            area: SquareMeter(1.0e-3),
        })
        .unwrap();
    let s = run(&mut engine, 10);
    let [out, ahead] = ["oil_line__leak", "oil_line__downstream"].map(|pipe| flow(&s, pipe));
    println!("{solver}: {out:.2} kg/s out, {ahead:.1e} on to the bed");
    assert!(out > 60.0 && (out - flow(&s, "oil_line")).abs() < 1e-3);
    assert!(ahead.abs() < 1e-4);
}

#[test]
fn slow_a_hole_in_the_oil_line_takes_the_charge_alone_newton() {
    a_hole_takes_the_charge_alone("newton");
}

#[test]
fn slow_a_hole_in_the_oil_line_takes_the_charge_alone_simple() {
    a_hole_takes_the_charge_alone("simple");
}
