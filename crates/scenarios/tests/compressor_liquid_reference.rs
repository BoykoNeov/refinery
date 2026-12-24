//! A compressor on a plant that carries gas and liquid in one stream (M92.4b,
//! docs/DESIGN.md §89.8): its head on a wet suction by hand, its trip on
//! liquid, the protection bypassed, the damage and its repair, and a separator
//! overfilled into it.

use refinery_core::engine::Engine;
use refinery_core::graph::{LiquidGuard, LiquidStop, NodeId, NodeKind};
use refinery_core::snapshot::{Command, Snapshot};

const DT: f64 = 0.5;
const R: f64 = 8.314462618;
const HEAD: f64 = 120.0e3;
const CURVE: f64 = 100.0e3;
const EFFICIENCY: f64 = 0.75;

/// Hydrogen at 100 bar meeting oil through a valve (shut at load) ahead of a
/// compressor that lifts it into a 101 bar header. `keys` go on the compressor.
fn plant(solver: &str, keys: &str) -> String {
    let base = crate::separator_reference::plant(solver, 2.0);
    let slate = &base[..base.find("[nodes.oil]").unwrap()];
    format!(
        r#"{slate}
[nodes.oil]
type = "source"
pressure_bar = 110.0
temperature_c = 50.0
composition = {{ gas_oil = 1.0 }}

[nodes.hydrogen]
type = "source"
pressure_bar = 100.0
temperature_c = 50.0
composition = {{ hydrogen = 1.0 }}

[nodes.oil_valve]
type = "valve"
kv = 10.0
opening = 0.0

[nodes.mix]
type = "junction"

[nodes.recycle]
type = "compressor"
head_kj_per_kg = 120.0
head_curve_kj_per_kg_s2_per_m6 = 100.0
polytropic_efficiency = 0.75
{keys}

[nodes.header]
type = "sink"
pressure_bar = 101.0
temperature_c = 50.0
composition = {{ hydrogen = 1.0 }}

[[pipes]]
name = "oil_line"
from = "oil"
to = "oil_valve"
length_m = 10.0
diameter_m = 0.1

[[pipes]]
name = "oil_inlet"
from = "oil_valve"
to = "mix"
length_m = 10.0
diameter_m = 0.1

[[pipes]]
name = "gas_line"
from = "hydrogen"
to = "mix"
length_m = 10.0
diameter_m = 0.2

[[pipes]]
name = "suction_line"
from = "mix"
to = "recycle"
length_m = 10.0
diameter_m = 0.2

[[pipes]]
name = "discharge_line"
from = "recycle"
to = "header"
length_m = 10.0
diameter_m = 0.2
"#
    )
}

fn build(src: &str) -> Engine {
    refinery_scenarios::build_engine(&refinery_scenarios::load_str(src).unwrap()).unwrap()
}

fn id(engine: &Engine, name: &str) -> NodeId {
    let s = engine.snapshot();
    s.nodes.iter().find(|n| n.name == name).unwrap().id
}

fn machine(s: &Snapshot) -> (bool, LiquidGuard) {
    let kind = &s.nodes.iter().find(|n| n.name == "recycle").unwrap().kind;
    match kind {
        NodeKind::Compressor {
            on,
            liquid: Some(guard),
            ..
        } => (*on, *guard),
        other => panic!("no guarded compressor: {other:?}"),
    }
}

fn pressure(s: &Snapshot, name: &str) -> f64 {
    let node = s.nodes.iter().find(|n| n.name == name).unwrap();
    node.pressure_pa
}

fn flow(s: &Snapshot, name: &str) -> f64 {
    s.edges
        .iter()
        .find(|e| e.name == name)
        .unwrap()
        .stream
        .mass_flow
        .value()
}

fn tick(engine: &mut Engine) -> Snapshot {
    engine.tick().unwrap();
    engine.snapshot()
}

fn oil(engine: &mut Engine, opening: f64) {
    let node = id(engine, "oil_valve");
    engine
        .apply(Command::SetValveOpening { node, opening })
        .unwrap();
}

fn command(engine: &mut Engine, make: impl Fn(NodeId) -> Command) -> Result<(), String> {
    let node = id(engine, "recycle");
    engine.apply(make(node)).map_err(|e| e.to_string())
}

fn start(node: NodeId) -> Command {
    Command::SetCompressorOn { node, on: true }
}

fn stop(node: NodeId) -> Command {
    Command::SetCompressorOn { node, on: false }
}

fn protect(on: bool) -> impl Fn(NodeId) -> Command {
    move |node| Command::SetLiquidProtection { node, on }
}

fn repair(node: NodeId) -> Command {
    Command::RepairCompressor { node }
}

/// The machine's branch by hand: hydrogen's ideal-gas density at the suction,
/// oil at its own 900 kg/m³ (nothing of it evaporates at 50 °C to matter, and
/// the little hydrogen it dissolves is the tolerance), the head on the gas
/// alone with its polytropic correction, the droop on the mixture, `sound` of
/// the head, and the discharge pipe's Darcy drop. Answers the rise less friction
/// at the solved flow [Pa], and the liquid's share of the volume.
fn by_hand(s: &Snapshot, sound: f64) -> (f64, f64) {
    let (gas, liquid) = (flow(s, "gas_line"), flow(s, "oil_inlet"));
    let suction = pressure(s, "recycle");
    let molar = 0.002016;
    let kelvin = s
        .nodes
        .iter()
        .find(|n| n.name == "recycle")
        .unwrap()
        .temperature_k;
    let gas_density = suction * molar / (R * kelvin);
    let (gas_volume, liquid_volume) = (gas / gas_density, liquid / 900.0);
    let volume = gas_volume + liquid_volume;
    let density = (gas + liquid) / volume;
    // cp/cv of the slate's hydrogen, and σ = (γ−1)/(γ·η).
    let cp = 14300.0;
    let gamma = cp / (cp - R / molar);
    let sigma = (gamma - 1.0) / (gamma * EFFICIENCY);
    let x = sigma * HEAD * gas_density / suction;
    let correction = sigma * ((1.0 + x).powf(1.0 / sigma) - 1.0) / x;
    let push = correction * HEAD * gas / volume;
    let droop = correction * CURVE * density * volume * volume;
    let area = std::f64::consts::PI * 0.2 * 0.2 / 4.0;
    let friction = 0.02 * (10.0 / 0.2) * density / 2.0 * (volume / area).powi(2);
    (sound * push - droop - friction, liquid_volume / volume)
}

fn check_by_hand(s: &Snapshot, sound: f64, what: &str) {
    let (rise, share) = by_hand(s, sound);
    let found = pressure(s, "header") - pressure(s, "recycle");
    assert!(
        (found - rise).abs() < 0.01 * found.abs(),
        "{what}: rise {found:.0} Pa, by hand {rise:.0}"
    );
    let read = machine(s).1.share;
    assert!(
        (read - share).abs() < 0.02 * share.max(0.001),
        "{what}: liquid share {read:.6}, by hand {share:.6}"
    );
}

/// Dry it is the machine every hydrogen plant has; wet its head lifts the gas
/// alone; worn it makes that much less of its head.
fn the_head(solver: &str) -> [f64; 2] {
    let keys = "on_liquid = \"damage\"\nliquid_to_failure_m3 = 0.02";
    let mut engine = build(&plant(solver, keys));
    let mut s = tick(&mut engine);
    for _ in 0..5 {
        s = tick(&mut engine);
    }
    check_by_hand(&s, 1.0, "dry");
    let dry = flow(&s, "discharge_line");
    assert_eq!(machine(&s).1.damage, 0.0);
    oil(&mut engine, 0.6);
    let mut before = machine(&s).1.damage;
    for k in 0..4 {
        s = tick(&mut engine);
        // The tick ran on the wear it started with.
        check_by_hand(&s, 1.0 - before, &format!("wet, tick {k}"));
        let (on, guard) = machine(&s);
        assert!(on, "tick {k}: {guard:?}");
        assert!(guard.share > 0.005, "tick {k}: {guard:?}");
        let swallowed = flow(&s, "oil_inlet") / 900.0 * DT / 0.02;
        assert!(
            (guard.damage - before - swallowed).abs() < 0.02 * swallowed,
            "tick {k}: {before} to {} for {swallowed}",
            guard.damage
        );
        before = guard.damage;
    }
    [dry, before]
}

#[test]
fn the_head_lifts_the_gas_alone_and_the_solvers_agree() {
    let (newton, simple) = (the_head("newton"), the_head("simple"));
    for (n, s) in newton.iter().zip(simple) {
        assert!((n - s).abs() < 1e-4 * n.abs(), "{n} against {s}");
    }
}

/// Liquid trips it, by default, after the one tick that drew it in, unharmed;
/// started again it trips again while the oil still comes, and runs once it
/// does not.
#[test]
fn liquid_trips_it() {
    for solver in ["newton", "simple"] {
        let mut engine = build(&plant(solver, ""));
        for _ in 0..4 {
            let s = tick(&mut engine);
            assert_eq!(machine(&s).1.state, LiquidStop::Clear);
        }
        oil(&mut engine, 0.6);
        let s = tick(&mut engine);
        let (on, guard) = machine(&s);
        assert!(!on);
        assert_eq!(guard.state, LiquidStop::Tripped { at_tick: 6 });
        assert!(guard.share >= 0.005 && guard.damage == 0.0, "{guard:?}");
        // Stopped, it draws nothing: the header stands above the supplies.
        let s = tick(&mut engine);
        assert!(flow(&s, "discharge_line") < 0.0);
        assert_eq!(machine(&s).1.share, 0.0);
        assert_eq!(machine(&s).1.state, LiquidStop::Tripped { at_tick: 6 });
        // Started into the oil it trips again.
        command(&mut engine, start).unwrap();
        assert_eq!(machine(&engine.snapshot()).1.state, LiquidStop::Clear);
        let mut stopped = false;
        for _ in 0..3 {
            stopped |= !machine(&tick(&mut engine)).0;
        }
        assert!(stopped, "{solver}: it ran on in the oil");
        oil(&mut engine, 0.0);
        for _ in 0..3 {
            tick(&mut engine);
        }
        command(&mut engine, start).unwrap();
        let mut s = tick(&mut engine);
        for _ in 0..5 {
            s = tick(&mut engine);
        }
        assert!(machine(&s).0 && flow(&s, "discharge_line") > 0.0);
        assert_eq!(machine(&s).1.damage, 0.0);
    }
}

/// It reads what its suction line offers, not what last passed through it:
/// stopped, a header of oil runs back through it, and started again on clean
/// hydrogen it lifts at once. Read at itself it would hold oil, make no head
/// and stay dead.
#[test]
fn flooded_from_behind_it_starts_on_clean_gas() {
    for solver in ["newton", "simple"] {
        let src = plant(solver, "");
        let (nodes, _) = src.split_once("[[pipes]]").unwrap();
        let (head, rest) = nodes.split_once("[nodes.oil]").unwrap();
        let (_, hydrogen) = rest.split_once("[nodes.hydrogen]").unwrap();
        let (hydrogen, rest) = hydrogen.split_once("[nodes.oil_valve]").unwrap();
        let (_, machine_on) = rest.split_once("[nodes.recycle]").unwrap();
        let machine_on = machine_on.replace("{ hydrogen = 1.0 }", "{ gas_oil = 1.0 }");
        let line = |name: &str, from: &str, to: &str| {
            format!(
                "[[pipes]]\nname = \"{name}\"\nfrom = \"{from}\"\nto = \"{to}\"\n\
                 length_m = 10.0\ndiameter_m = 0.2\n\n"
            )
        };
        let src = format!(
            "{head}[nodes.hydrogen]{hydrogen}[nodes.recycle]{machine_on}{}{}",
            line("gas_line", "hydrogen", "recycle"),
            line("discharge_line", "recycle", "header"),
        );
        let mut engine = build(&src);
        assert!(flow(&tick(&mut engine), "discharge_line") > 0.0);
        command(&mut engine, stop).unwrap();
        for _ in 0..3 {
            assert!(flow(&tick(&mut engine), "discharge_line") < 0.0);
        }
        command(&mut engine, start).unwrap();
        for k in 0..4 {
            let s = tick(&mut engine);
            assert!(flow(&s, "discharge_line") > 0.0, "{solver} tick {k}");
            assert!(machine(&s).0 && machine(&s).1.share == 0.0, "{solver}");
        }
    }
}

/// Behind a check valve it starts from rest: its lines hold gas at load, where
/// lines full of oil would give it no head and the valve would never open.
#[test]
fn it_starts_from_rest_behind_a_check_valve() {
    for solver in ["newton", "simple"] {
        let src = plant(solver, "")
            .replace(
                "from = \"recycle\"\nto = \"header\"",
                "from = \"disc\"\nto = \"header\"",
            )
            .replace("pressure_bar = 101.0", "pressure_bar = 103.0")
            + "\n[nodes.disc]\ntype = \"check_valve\"\nkv = 300.0\nfull_open_bar = 0.1\n\
               x_t = 0.7\n\n[[pipes]]\nname = \"to_disc\"\nfrom = \"recycle\"\n\
               to = \"disc\"\nlength_m = 5.0\ndiameter_m = 0.2\n";
        let mut engine = build(&src);
        for k in 0..4 {
            let s = tick(&mut engine);
            assert!(flow(&s, "to_disc") > 1.0, "{solver} tick {k}");
        }
    }
}

/// Bypassed while it runs, it takes the oil and wears until it is wrecked;
/// put back on, the protection trips it at once with the wear it has.
#[test]
fn the_protection_is_a_switch() {
    // Into a header below its supplies, so a worn machine still draws.
    let src = plant("newton", "liquid_to_failure_m3 = 0.02")
        .replace("pressure_bar = 101.0", "pressure_bar = 99.5");
    let mut engine = build(&src);
    tick(&mut engine);
    command(&mut engine, protect(false)).unwrap();
    oil(&mut engine, 0.6);
    let mut s = tick(&mut engine);
    s = if machine(&s).0 { tick(&mut engine) } else { s };
    let worn = machine(&s).1.damage;
    assert!(machine(&s).0 && worn > 0.0 && worn < 1.0, "{worn}");
    command(&mut engine, protect(true)).unwrap();
    let s = tick(&mut engine);
    assert!(!machine(&s).0);
    assert!(matches!(machine(&s).1.state, LiquidStop::Tripped { .. }));
    assert_eq!(machine(&s).1.damage, worn, "the trip spares it");

    // A trip is not a wreck: it starts, worn; bypassed again it is wrecked.
    command(&mut engine, protect(false)).unwrap();
    command(&mut engine, start).unwrap();
    let mut ticks = 0;
    while machine(&tick(&mut engine)).0 {
        ticks += 1;
        assert!(ticks < 200, "never wrecked");
    }
    let (_, guard) = machine(&engine.snapshot());
    assert_eq!(guard.damage, 1.0);
    assert!(matches!(guard.state, LiquidStop::Wrecked { .. }));
    let refused = command(&mut engine, start).unwrap_err();
    assert!(refused.contains("wrecked"), "{refused}");
    oil(&mut engine, 0.0);
    command(&mut engine, repair).unwrap();
    assert!(!machine(&engine.snapshot()).0, "a repair starts nothing");
    for _ in 0..3 {
        tick(&mut engine);
    }
    command(&mut engine, start).unwrap();
    let mut s = tick(&mut engine);
    for _ in 0..5 {
        s = tick(&mut engine);
    }
    assert!(machine(&s).0);
    check_by_hand(&s, 1.0, "repaired");
}

#[test]
fn its_commands_refuse_by_name() {
    let mut engine = build(&plant("newton", "on_liquid = \"damage\""));
    tick(&mut engine);
    let refused = command(&mut engine, repair).unwrap_err();
    assert!(refused.contains("not damaged"), "{refused}");
    oil(&mut engine, 0.6);
    tick(&mut engine);
    let refused = command(&mut engine, repair).unwrap_err();
    assert!(refused.contains("stop it first"), "{refused}");
    command(&mut engine, stop).unwrap();
    command(&mut engine, repair).unwrap();
    let mix = id(&engine, "mix");
    for wrong in [start(mix), protect(true)(mix), repair(mix)] {
        let refused = engine.apply(wrong).unwrap_err().to_string();
        assert!(refused.contains("'mix' is not a compressor"), "{refused}");
    }

    // On a plant no liquid can reach it on: it starts and stops, and has no
    // protection to move, and its file's keys are refused.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/");
    let src = std::fs::read_to_string(format!("{path}hydrocracker_makeup.toml")).unwrap();
    let mut dry = build(&src);
    let node = id(&dry, "compressor");
    dry.apply(stop(node)).unwrap();
    dry.apply(start(node)).unwrap();
    let refused = dry.apply(protect(false)(node)).unwrap_err().to_string();
    assert!(refused.contains("no liquid protection"), "{refused}");
    for key in [
        "on_liquid = \"trip\"",
        "liquid_limit_pct = 1.0",
        "liquid_to_failure_m3 = 1.0",
    ] {
        let keyed = src.replace(
            "type = \"compressor\"\n",
            &format!("type = \"compressor\"\n{key}\n"),
        );
        let refused = load_error(&keyed);
        let name = key.split(' ').next().unwrap();
        assert!(refused.contains(&format!("declares {name}")), "{refused}");
    }
    for (key, why) in [
        ("on_liquid = \"stop\"", "valid: \"trip\", \"damage\""),
        ("liquid_limit_pct = 0.0", "above 0 and below 100"),
        ("liquid_limit_pct = 100.0", "above 0 and below 100"),
        ("liquid_to_failure_m3 = 0.0", "finite and > 0"),
    ] {
        let refused = load_error(&plant("newton", key));
        assert!(refused.contains(why), "{refused}");
    }
}

fn load_error(src: &str) -> String {
    match refinery_scenarios::build_engine(&refinery_scenarios::load_str(src).unwrap()) {
        Ok(_) => panic!("it loaded"),
        Err(e) => e.to_string(),
    }
}

/// The separator plant with the recycle machine in place of its gas valve, a
/// check valve on its discharge into a 123 bar header, and its bottom shut: the
/// drum fills and its liquid rides out with the gas.
fn overfilled(solver: &str, level: f64, keys: &str) -> String {
    let src = crate::separator_reference::plant(solver, level);
    let swap = |src: String, from: &str, to: &str| {
        assert_eq!(src.matches(from).count(), 1, "{from}");
        src.replace(from, to)
    };
    let src = swap(
        src,
        "[nodes.gas_valve]\ntype = \"valve\"\nkv = 100.0\nopening = 0.5\nx_t = 0.7",
        &format!(
            "[nodes.machine]\ntype = \"compressor\"\nhead_kj_per_kg = 120.0\n\
             head_curve_kj_per_kg_s2_per_m6 = 2000.0\npolytropic_efficiency = 0.75\n{keys}\n\n\
             [nodes.disc]\ntype = \"check_valve\"\nkv = 300.0\nfull_open_bar = 0.1\nx_t = 0.7"
        ),
    );
    let src = swap(
        src,
        "[nodes.recycle]\ntype = \"sink\"\npressure_bar = 110.0",
        "[nodes.header]\ntype = \"sink\"\npressure_bar = 123.0",
    );
    let src = swap(src, "[nodes.machine]", "[nodes.recycle]");
    let src = swap(src, "to = \"gas_valve\"", "to = \"recycle\"");
    let src = swap(
        src,
        "from = \"gas_valve\"\nto = \"recycle\"",
        "from = \"disc\"\nto = \"header\"",
    );
    let src = swap(src, "mode = \"auto\"", "mode = \"manual\"");
    let src = swap(src, "kv = 30.0\nopening = 0.5", "kv = 30.0\nopening = 0.0");
    src + "\n[[pipes]]\nname = \"discharge\"\nfrom = \"recycle\"\nto = \"disc\"\n\
           length_m = 5.0\ndiameter_m = 0.10\n"
}

fn level(s: &Snapshot) -> f64 {
    let drum = s.nodes.iter().find(|n| n.name == "drum").unwrap();
    drum.separator_level_m.unwrap()
}

fn a_full_drum_trips_it(solver: &str) -> [f64; 2] {
    let mut engine = build(&overfilled(solver, 5.0, ""));
    let mut dry = 0;
    for k in 0..600 {
        let s = tick(&mut engine);
        let (on, guard) = machine(&s);
        if !on {
            assert!(level(&s) > 5.6, "{solver}: tripped at {} m", level(&s));
            assert!(guard.damage == 0.0 && guard.share >= 0.005, "{guard:?}");
            assert!(dry > 10, "{solver}: it never ran dry of oil first");
            // Stopped, its check valve holds the header off the drum.
            for _ in 0..4 {
                let s = tick(&mut engine);
                assert!(flow(&s, "recycle_line") > -1e-6, "{solver}: it ran back");
            }
            return [f64::from(k), guard.share];
        }
        assert!(flow(&s, "recycle_line") > 0.0, "{solver} tick {k}");
        dry += u32::from(guard.share < 1e-3);
    }
    panic!("{solver}: the drum never reached it");
}

#[test]
fn slow_a_full_drum_trips_it() {
    let newton = a_full_drum_trips_it("newton");
    let simple = a_full_drum_trips_it("simple");
    assert_eq!(newton[0], simple[0]);
    assert!(
        (newton[1] - simple[1]).abs() < 1e-3 * newton[1],
        "{newton:?} {simple:?}"
    );
}
