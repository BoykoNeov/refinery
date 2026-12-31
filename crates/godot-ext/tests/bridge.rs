//! Gates for the translation layer (M6.2, DESIGN §8).
//!
//! What is being pinned here is a **contract**, not physics: the JSON text a
//! frontend writes, the ids it may send, the codes it branches on, and the
//! shape of the snapshot it reads. Physics is gated in `scenarios/tests`.

use refinery_core::components::Composition;
use refinery_core::graph::{ControlMode, ControlledValue, EdgeId, LoopId, NodeId, TripId};
use refinery_core::snapshot::{Command, Snapshot};
use refinery_core::units::{Kelvin, KgPerSec, Meter, Pascal, SquareMeter, Watt};
use refinery_core::SimError;
use refinery_godot_ext::bridge::{Bridge, BridgeError, ErrorReport, Session, MISSING_ID};
use serde_json::Value;

// ---------------------------------------------------------------- fixtures

fn scenario_src(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scenarios")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

fn bridge(name: &str) -> Bridge {
    Bridge::load(&scenario_src(name)).expect("scenario loads")
}

/// The plant M6.1 built: a pump, a control valve, tanks, and a pipe declared
/// punctureable — four of the six commands are exercisable on it alone.
const LEAKY: &str = "leaking_line.toml";

/// A plant with one control loop, declared here rather than shipped.
///
/// **Inline on purpose.** No scenario in `scenarios/` declares a `[[controls]]`
/// table: the thirteen were written before M8 and adding one to any of them would
/// move its snapshot, which is the regression anchor this milestone is measured
/// against. The wired demo that regulates is M8.4's, and a bridge contract test
/// should not be the thing that forces it early — so the two loop-addressed
/// commands get the smallest plant that can carry a loop.
/// The overfill plant with a pressure loop on its column's condenser, in
/// MANUAL (M89.1, docs/DESIGN.md §86.1).
const PRESSURE_LOOP: &str = concat!(
    include_str!("../../../scenarios/crude_unit_overfill.toml"),
    r#"
[[controls]]
name = "column_pressure"
measurement = { node = "column", variable = "pressure" }
actuator = "column"
algorithm = "pi"
mode = "manual"
setpoint_bar = 1.8
gain_per_bar = 1.0
integral_time_s = 60.0
initial_output = 0.95
"#
);

const LEVEL: &str = r#"
[meta]
name = "bridge_level_control"
[simulation]
dt = 0.5
[fidelity]
flow = "newton"
thermo = "constant"
reactions = "none"

[nodes.header]
type = "source"
pressure_bar = 5.0
temperature_c = 20.0

[nodes.control_tank]
type = "tank"
area_m2 = 3.0
height_m = 10.0
initial_level_m = 4.0
temperature_c = 20.0

[nodes.drain_valve]
type = "valve"
kv = 60.0
opening = 0.2

[nodes.rundown]
type = "sink"
pressure_bar = 1.01325

[[pipes]]
name = "fill_line"
from = "header"
to = "control_tank"
length_m = 10.0
diameter_m = 0.10

[[pipes]]
name = "drain_line"
from = "control_tank"
to = "drain_valve"
length_m = 10.0
diameter_m = 0.10

[[pipes]]
name = "rundown_line"
from = "drain_valve"
to = "rundown"
length_m = 10.0
diameter_m = 0.10

[[controls]]
name = "tank_level"
measurement = { node = "control_tank", variable = "level" }
actuator = "drain_valve"
algorithm = "p"
mode = "auto"
setpoint_m = 4.0
gain_per_m = 0.5
"#;

/// A plant with one trip that fires on tick 1 and whose condition then clears,
/// so `reset_trip` has something legal to do (M22, docs/DESIGN.md §26).
///
/// The tank is declared at 5.0 m against a HIGH trip at 4.9 m, so the first trip
/// pass fires it; its action throws the drain wide OPEN (a dump valve trips
/// open, which is why a valve action says its position), and the tank falls
/// under the limit within a few ticks. `TRIP_TICKS` steps well past that.
const TRIP: &str = r#"
[meta]
name = "bridge_trip"
[simulation]
dt = 1.0
[fidelity]
flow = "newton"
thermo = "constant"
reactions = "none"

[nodes.dump_tank]
type = "tank"
area_m2 = 1.0
height_m = 10.0
initial_level_m = 5.0
temperature_c = 20.0

[nodes.dump_valve]
type = "valve"
kv = 50.0
opening = 0.1

[nodes.drain]
type = "sink"
pressure_bar = 1.01325

[[pipes]]
name = "dump_line"
from = "dump_tank"
to = "dump_valve"
length_m = 10.0
diameter_m = 0.10

[[pipes]]
name = "drain_line"
from = "dump_valve"
to = "drain"
length_m = 10.0
diameter_m = 0.10

[[trips]]
name = "dump_on_high_level"
measurement = { node = "dump_tank", variable = "level" }
direction = "high"
limit_m = 4.9
actions = [{ valve = "dump_valve", position = 1.0 }]
"#;
const TRIP_TICKS: u32 = 50;

/// Hydrogen and oil from two supplies into one compressor (M92.4b,
/// docs/DESIGN.md §89.8), more oil than its limit and its protection bypassed.
const WET_MACHINE: &str = r#"
[meta]
name = "wet_machine_bridge"
description = "A compressor drawing hydrogen with oil in it."

[simulation]
dt = 0.5

[fidelity]
flow = "newton"
thermo = "trouton"
line_flash = "equilibrium_with_gases"

[[components]]
name = "gas_oil"
tb_c = 380.0
molar_mass_kg_per_mol = 0.30
density_kg_per_m3 = 900.0
cp_j_per_kg_k = 2400.0
[[components.gas_solubility]]
gas = "hydrogen"
stand_in = "n-eicosane"
a_mpa = 117.55717829642199
b_mpa = 97.048355832363995
c_mpa_per_k = -0.37114383527897199
held_above_c = 150.05

[[components]]
name = "hydrogen"
phase = "gas"
tb_c = -252.87
molar_mass_kg_per_mol = 0.002016
cp_j_per_kg_k = 14300.0

[nodes.oil]
type = "source"
pressure_bar = 100.0
temperature_c = 50.0
composition = { gas_oil = 1.0 }

[nodes.hydrogen]
type = "source"
pressure_bar = 100.0
temperature_c = 50.0
composition = { hydrogen = 1.0 }

[nodes.mix]
type = "junction"

[nodes.recycle]
type = "compressor"
head_kj_per_kg = 120.0
head_curve_kj_per_kg_s2_per_m6 = 100.0
polytropic_efficiency = 0.75
on_liquid = "damage"

[nodes.header]
type = "sink"
pressure_bar = 100.0
temperature_c = 50.0
composition = { hydrogen = 1.0 }

[[pipes]]
name = "oil_line"
from = "oil"
to = "mix"
length_m = 100.0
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
"#;

/// M54's pump plant (`crates/scenarios/tests/gas_lock_reference.rs`): a supply at
/// 125 °C boils, the pump's suction offers over nine tenths vapour by volume, and
/// the pump gas-locks on its first tick.
const GAS_LOCK: &str = r#"
[meta]
name = "gas_lock_bridge"
description = "A pump whose boiling supply gas-locks it."

[simulation]
dt = 0.1

[fidelity]
flow = "newton"
thermo = "trouton"
line_flash = "equilibrium"

[[components]]
name = "light_naphtha"
tb_c = 80.0
molar_mass_kg_per_mol = 0.100
density_kg_per_m3 = 680.0
cp_j_per_kg_k = 2200.0

[[components]]
name = "heavy_naphtha"
tb_c = 150.0
molar_mass_kg_per_mol = 0.130
density_kg_per_m3 = 750.0
cp_j_per_kg_k = 2100.0

[nodes.rundown_source]
type = "source"
pressure_bar = 2.4
temperature_c = 125.0
composition = { light_naphtha = 0.7, heavy_naphtha = 0.3 }

[nodes.feed_pump]
type = "pump"
h0_m = 40.0
a = 800.0
on = true

[nodes.discharge_valve]
type = "valve"
kv = 80.0
opening = 0.6

[nodes.unit_feed]
type = "sink"
pressure_bar = 1.5
temperature_c = 110.0
composition = { light_naphtha = 0.7, heavy_naphtha = 0.3 }

[[pipes]]
name = "suction_line"
from = "rundown_source"
to = "feed_pump"
length_m = 60.0
diameter_m = 0.08

[[pipes]]
name = "discharge"
from = "feed_pump"
to = "discharge_valve"
length_m = 20.0
diameter_m = 0.10

[[pipes]]
name = "feed_line"
from = "discharge_valve"
to = "unit_feed"
length_m = 25.0
diameter_m = 0.10
"#;

// ------------------------------------------------ the wire format, pinned

/// The exact JSON text of every `Command` variant.
///
/// **Wildcard-free on purpose, and this is the point of the test.** The
/// bridge itself never matches on a `Command`'s *fields*, so nothing in
/// `src/` fails to build when a `#[serde]` tag is renamed or a field is
/// spelled differently. This match does: a new variant stops the test suite
/// compiling until its wire text is written down, and a renamed tag fails the
/// assertion below. DESIGN §7 calls these names a frontend contract; this is
/// where that claim is enforced rather than asserted.
fn wire_text(cmd: &Command) -> &'static str {
    match cmd {
        Command::SetValveOpening { .. } => r#"{"cmd":"set_valve_opening","node":2,"opening":0.25}"#,
        Command::SetPumpOn { .. } => r#"{"cmd":"set_pump_on","node":1,"on":false}"#,
        Command::PuncturePipe { .. } => r#"{"cmd":"puncture_pipe","edge":2,"area":0.0001}"#,
        Command::SetHeatInput { .. } => r#"{"cmd":"set_heat_input","node":0,"power":1000.0}"#,
        Command::SetFurnaceDuty { .. } => r#"{"cmd":"set_furnace_duty","node":1,"duty":500000.0}"#,
        Command::SetCoolerDuty { .. } => r#"{"cmd":"set_cooler_duty","node":1,"duty":500000.0}"#,
        Command::SetCoolingWaterFlow { .. } => {
            r#"{"cmd":"set_cooling_water_flow","node":1,"flow":20.0}"#
        }
        Command::SetCoolingWaterInlet { .. } => {
            r#"{"cmd":"set_cooling_water_inlet","node":1,"temperature":293.15}"#
        }
        Command::SetControllerMode { .. } => {
            r#"{"cmd":"set_controller_mode","loop_id":0,"mode":"manual"}"#
        }
        // The setpoint is a TAGGED value, not a bare number, and that is the part
        // of this line worth reading: a loop's setpoint is metres today and
        // Pascals once pressure control un-defers, so the unit travels with the
        // value rather than in a field name (docs/DESIGN.md §10 fork 4).
        Command::SetSetpoint { .. } => {
            r#"{"cmd":"set_setpoint","loop_id":0,"value":{"variable":"level","m":5.0}}"#
        }
        Command::ResetTrip { .. } => r#"{"cmd":"reset_trip","trip_id":0}"#,
        Command::ReplaceTubes { .. } => r#"{"cmd":"replace_tubes","node":1}"#,
        Command::RepairBedWall { .. } => r#"{"cmd":"repair_bed_wall","node":1}"#,
        Command::VentPump { .. } => r#"{"cmd":"vent_pump","node":1}"#,
        Command::SetCompressorOn { .. } => r#"{"cmd":"set_compressor_on","node":1,"on":false}"#,
        Command::SetLiquidProtection { .. } => {
            r#"{"cmd":"set_liquid_protection","node":1,"on":false}"#
        }
        Command::RepairCompressor { .. } => r#"{"cmd":"repair_compressor","node":1}"#,
        Command::ManualTrip { .. } => r#"{"cmd":"manual_trip","trip_id":0}"#,
        Command::SetReservoirPressure { .. } => {
            r#"{"cmd":"set_reservoir_pressure","node":0,"pressure":250000.0}"#
        }
        Command::SetSourceTemperature { .. } => {
            r#"{"cmd":"set_source_temperature","node":0,"temperature":373.15}"#
        }
        Command::SetSourceComposition { .. } => {
            r#"{"cmd":"set_source_composition","node":0,"composition":{"mass_fractions":[0.08,0.14,0.16,0.2,0.14,0.26,0.02]}}"#
        }
        Command::SetRefluxRatio { .. } => {
            r#"{"cmd":"set_reflux_ratio","node":2,"reflux_ratio":3.5}"#
        }
        Command::SetPumparoundDuty { .. } => {
            r#"{"cmd":"set_pumparound_duty","node":2,"pumparound":1,"duty":15000000.0}"#
        }
        Command::SetReboilerDuty { .. } => r#"{"cmd":"set_reboiler_duty","node":2,"duty":0.0}"#,
        Command::SetTotalReflux { .. } => r#"{"cmd":"set_total_reflux","node":2,"on":true}"#,
        Command::SetSlopDrain { .. } => r#"{"cmd":"set_slop_drain","node":2,"open":true}"#,
        Command::SetCondenserCooling { .. } => {
            r#"{"cmd":"set_condenser_cooling","node":2,"on":false}"#
        }
        Command::SetCondenserFreeShare { .. } => {
            r#"{"cmd":"set_condenser_free_share","node":2,"share":0.75}"#
        }
        Command::SetLoopFlow { .. } => {
            r#"{"cmd":"set_loop_flow","node":2,"pumparound_loop":1,"flow":110.0}"#
        }
        Command::SetLoopReturnTemperature { .. } => {
            r#"{"cmd":"set_loop_return_temperature","node":2,"pumparound_loop":0,"temperature":433.15}"#
        }
    }
}

/// One value of each variant, matching `wire_text` field for field.
fn every_variant() -> Vec<Command> {
    vec![
        Command::SetValveOpening {
            node: NodeId(2),
            opening: 0.25,
        },
        Command::SetPumpOn {
            node: NodeId(1),
            on: false,
        },
        Command::PuncturePipe {
            edge: EdgeId(2),
            area: SquareMeter(1.0e-4),
        },
        Command::SetHeatInput {
            node: NodeId(0),
            power: Watt(1000.0),
        },
        Command::SetFurnaceDuty {
            node: NodeId(1),
            duty: Watt(500_000.0),
        },
        Command::SetCoolerDuty {
            node: NodeId(1),
            duty: Watt(500_000.0),
        },
        Command::SetCoolingWaterFlow {
            node: NodeId(1),
            flow: KgPerSec(20.0),
        },
        // M89.2: summer or winter water.
        Command::SetCoolingWaterInlet {
            node: NodeId(1),
            temperature: Kelvin(293.15),
        },
        Command::SetControllerMode {
            loop_id: LoopId(0),
            mode: ControlMode::Manual,
        },
        Command::SetSetpoint {
            loop_id: LoopId(0),
            value: ControlledValue::Level { m: Meter(5.0) },
        },
        Command::ResetTrip { trip_id: TripId(0) },
        Command::ReplaceTubes { node: NodeId(1) },
        Command::RepairBedWall { node: NodeId(1) },
        Command::VentPump { node: NodeId(1) },
        Command::SetCompressorOn {
            node: NodeId(1),
            on: false,
        },
        Command::SetLiquidProtection {
            node: NodeId(1),
            on: false,
        },
        Command::RepairCompressor { node: NodeId(1) },
        Command::ManualTrip { trip_id: TripId(0) },
        Command::SetReservoirPressure {
            node: NodeId(0),
            pressure: Pascal(250_000.0),
        },
        Command::SetSourceTemperature {
            node: NodeId(0),
            temperature: Kelvin(373.15),
        },
        // M65.3: the wet crude unit's crude, 2 % water.
        Command::SetSourceComposition {
            node: NodeId(0),
            composition: Composition::from_weights(&[0.08, 0.14, 0.16, 0.2, 0.14, 0.26, 0.02])
                .unwrap(),
        },
        Command::SetRefluxRatio {
            node: NodeId(2),
            reflux_ratio: 3.5,
        },
        Command::SetPumparoundDuty {
            node: NodeId(2),
            pumparound: 1,
            duty: Watt(15.0e6),
        },
        Command::SetReboilerDuty {
            node: NodeId(2),
            duty: Some(Watt(0.0)),
        },
        // M74.6: a column that holds liquid on total reflux.
        Command::SetTotalReflux {
            node: NodeId(2),
            on: true,
        },
        // M75.2: a column's reflux-drum drain to slop.
        Command::SetSlopDrain {
            node: NodeId(2),
            open: true,
        },
        // M75.4: a column's condenser cooling water cut.
        Command::SetCondenserCooling {
            node: NodeId(2),
            on: false,
        },
        // M89.1: a column's condenser's free share by hand.
        Command::SetCondenserFreeShare {
            node: NodeId(2),
            share: 0.75,
        },
        // M72.2: a pumparound loop's two handles.
        Command::SetLoopFlow {
            node: NodeId(2),
            pumparound_loop: 1,
            flow: KgPerSec(110.0),
        },
        Command::SetLoopReturnTemperature {
            node: NodeId(2),
            pumparound_loop: 0,
            temperature: Kelvin(433.15),
        },
    ]
}

#[test]
fn command_wire_format_is_pinned_in_both_directions() {
    for cmd in every_variant() {
        let expected = wire_text(&cmd);

        // Out: the engine's serde produces exactly this text.
        let written = serde_json::to_string(&cmd).expect("Command serializes");
        assert_eq!(
            written, expected,
            "the JSON a frontend must READ changed for {cmd:?}"
        );

        // In: that text parses back to the same variant with the same fields.
        // Compared through the text rather than by `PartialEq`, which
        // `Command` does not implement — and re-serializing is a stricter
        // check anyway, since it would catch a field silently defaulting.
        let parsed: Command = serde_json::from_str(expected).expect("Command parses");
        assert_eq!(
            serde_json::to_string(&parsed).unwrap(),
            expected,
            "the JSON a frontend must WRITE changed for {cmd:?}"
        );
    }

    // The count is part of the claim: it is what makes "every variant" true
    // rather than "every variant someone remembered".
    assert_eq!(every_variant().len(), 30, "a Command variant was added");
}

// -------------------------------------------- commands reach a real engine

/// A plant each variant is legal on, and the element it addresses there.
///
/// **Wildcard-free, and that is what makes the sweep below a mechanism rather
/// than a list someone maintains.** A new `Command` variant does not compile
/// until it names somewhere it can be applied.
fn fixture(cmd: &Command) -> Fixture {
    match cmd {
        Command::SetValveOpening { .. } => Fixture::shipped(LEAKY, "discharge_valve"),
        Command::SetPumpOn { .. } => Fixture::shipped(LEAKY, "transfer_pump"),
        Command::PuncturePipe { .. } => Fixture::shipped(LEAKY, "fill_line"),
        Command::SetHeatInput { .. } => Fixture::shipped(LEAKY, "receiving_tank"),
        Command::SetFurnaceDuty { .. } => Fixture::shipped("furnace_heater.toml", "heater"),
        Command::SetCoolerDuty { .. } => Fixture::shipped("cooler_chiller.toml", "chiller"),
        Command::SetCoolingWaterFlow { .. } => {
            Fixture::shipped("product_cooler.toml", "product_cooler")
        }
        Command::SetCoolingWaterInlet { .. } => {
            Fixture::shipped("product_cooler.toml", "product_cooler")
        }
        // A loop-addressed command needs a plant with a loop, and the one it gets
        // is written above rather than shipped — see `LEVEL`.
        Command::SetControllerMode { .. } => Fixture::inline(LEVEL, "tank_level"),
        Command::SetSetpoint { .. } => Fixture::inline(LEVEL, "tank_level"),
        // A reset is legal only on a trip that has fired and whose condition has
        // cleared, so its plant has to be run first — see `TRIP`.
        Command::ResetTrip { .. } => Fixture::Tripped {
            src: TRIP,
            trip: "dump_on_high_level",
            ticks: TRIP_TICKS,
        },
        // New tubes are legal only on burst ones whose hole is patched and whose
        // coil has cooled, so the M37 demo is burst, patched and cooled first —
        // see `Fixture::Burnt`.
        // A press is legal only on an ARMED trip, so the same plant is pressed
        // before its first tick, ahead of the trip pass that would fire it.
        Command::ManualTrip { .. } => Fixture::Tripped {
            src: TRIP,
            trip: "dump_on_high_level",
            ticks: 0,
        },
        // M52: the cavitation demo's supply, at values below its boiling point.
        Command::SetReservoirPressure { .. } => {
            Fixture::shipped("pump_cavitation_flow_limit.toml", "rundown_source")
        }
        Command::SetSourceTemperature { .. } => {
            Fixture::shipped("pump_cavitation_flow_limit.toml", "rundown_source")
        }
        // M65.3: the wet crude unit's crude, wetter.
        Command::SetSourceComposition { .. } => {
            Fixture::shipped("crude_unit_wet.toml", "crude_source")
        }
        // M60: a heat-balance column's declared reflux.
        Command::SetRefluxRatio { .. } => Fixture::shipped("crude_column_hot_feed.toml", "column"),
        // M60.3: the crude unit's second pumparound.
        Command::SetPumparoundDuty { .. } => Fixture::shipped("crude_unit.toml", "column"),
        // M66: the stripped crude unit's reboiler, held where it is.
        Command::SetReboilerDuty { .. } => Fixture::shipped("crude_unit_stripped.toml", "column"),
        // M74.6: the empty-start plant, its steel declared.
        Command::SetTotalReflux { .. } => Fixture::shipped("crude_unit_empty.toml", "column"),
        // M75.2: the drain opened — legal on any column that holds liquid
        // (shut needs a condenser limit, which no shipped plant declares yet).
        Command::SetSlopDrain { .. } => Fixture::shipped("crude_unit_empty.toml", "column"),
        // M75.4: the overfill plant, whose condenser is a limit.
        Command::SetCondenserCooling { .. } => {
            Fixture::shipped("crude_unit_overfill.toml", "column")
        }
        // M89.1: the overfill plant with a pressure loop on its condenser, in
        // MANUAL, so a hand may move it.
        Command::SetCondenserFreeShare { .. } => Fixture::Source {
            src: PRESSURE_LOOP,
            target: "column",
        },
        // M72.4: the crude unit whose pumparounds are loops on the map.
        Command::SetLoopFlow { .. } | Command::SetLoopReturnTemperature { .. } => {
            Fixture::shipped("crude_unit_loops.toml", "column")
        }
        // A vent is legal only on a gas-locked pump that is stopped, so the
        // inline flashing pump plant is run until it locks, then stopped — see
        // `Fixture::GasLocked` (M54, docs/DESIGN.md §59.2).
        Command::VentPump { .. } => Fixture::GasLocked {
            src: GAS_LOCK,
            pump: "feed_pump",
        },
        // M92.4b: a recycle machine on hydrogen and oil, its protection
        // bypassed from load so the oil wears it.
        Command::SetCompressorOn { .. } | Command::SetLiquidProtection { .. } => Fixture::Source {
            src: WET_MACHINE,
            target: "recycle",
        },
        Command::RepairCompressor { .. } => Fixture::Worn {
            src: WET_MACHINE,
            machine: "recycle",
        },
        Command::ReplaceTubes { .. } => Fixture::Burnt {
            plant: "furnace_burnout.toml",
            furnace: "heater",
            outlet: "heated_line",
        },
        // A repair is legal only on a failed wall, patched, on a bed back below
        // its limit — see `Fixture::WallFailed` (M58, docs/DESIGN.md §63.4).
        Command::RepairBedWall { .. } => Fixture::WallFailed {
            plant: "hydrocracker_wall_failure.toml",
            bed: "bed",
            outlet: "product_line",
            feed: "vgo_feed",
        },
    }
}

/// Where a command can be applied, and what it addresses there.
///
/// Two constructors rather than a tuple, because a loop-addressed command names
/// something the phone book has no entry for: `Bridge` resolves node and edge
/// names, and a loop's id travels on the snapshot beside its name instead (a
/// name→id lookup for loops is a frontend affordance, and belongs with M8.5).
enum Fixture {
    Shipped {
        plant: &'static str,
        target: &'static str,
    },
    Inline {
        src: &'static str,
        control: &'static str,
    },
    /// A trip-addressed command: the plant is stepped `ticks` times first, and
    /// the trip's id is read off `snapshot.trips` beside its name.
    Tripped {
        src: &'static str,
        trip: &'static str,
        ticks: u32,
    },
    /// A furnace whose tubes have burst (M37, docs/DESIGN.md §42): the shipped
    /// plant is run past its burst (tick 1 145), its hole patched and its fuel
    /// cut through the bridge, and run on until the coil is cold.
    Burnt {
        plant: &'static str,
        furnace: &'static str,
        outlet: &'static str,
    },
    /// A catalyst bed whose wall has failed (M58, docs/DESIGN.md §63): the
    /// shipped plant with its bed made 60 times lighter, so a debug build gets
    /// through the story in a few hundred ticks, run past the failure, its hole
    /// patched and its feed chilled through the bridge, and run on until the
    /// bed is back below its limit.
    WallFailed {
        plant: &'static str,
        bed: &'static str,
        outlet: &'static str,
        feed: &'static str,
    },
    /// A node-addressed command on an inline plant: as `Shipped`, the plant's
    /// text given rather than its file's name.
    Source {
        src: &'static str,
        target: &'static str,
    },
    /// A pump that has gas-locked (M54, docs/DESIGN.md §59.2): the inline plant,
    /// whose supply boils, is run until the pump locks, and the pump is stopped
    /// through the bridge.
    GasLocked {
        src: &'static str,
        pump: &'static str,
    },
    /// A compressor oil has worn (M92.4b, docs/DESIGN.md §89.8), then stopped
    /// through the bridge: a repair is legal only on one of those.
    Worn {
        src: &'static str,
        machine: &'static str,
    },
}

impl Fixture {
    fn shipped(plant: &'static str, target: &'static str) -> Self {
        Fixture::Shipped { plant, target }
    }
    fn inline(src: &'static str, control: &'static str) -> Self {
        Fixture::Inline { src, control }
    }
}

/// Every variant is accepted by a real engine through the bridge.
///
/// Driven from `every_variant()`, whose completeness `wire_text`'s match
/// already forces — so "every" here is enforced by the compiler, not by the
/// author's memory. This gate covers ACCEPTANCE only; the per-command effects
/// are the hand-picked sweep below, which deliberately does not claim to be
/// exhaustive.
#[test]
fn every_command_variant_is_accepted_by_a_real_engine() {
    for cmd in every_variant() {
        let (mut sim, key, id, where_) = match fixture(&cmd) {
            Fixture::Shipped { plant, target } => {
                let sim = bridge(plant);
                let value = serde_json::to_value(&cmd).expect("Command to JSON");
                let key = if value.get("node").is_some() {
                    "node"
                } else if value.get("edge").is_some() {
                    "edge"
                } else {
                    panic!(
                        "{cmd:?} addresses neither a node nor an edge, and its fixture \
                            says it is shipped-plant addressed — `Referent` and this \
                            sweep both need a decision"
                    )
                };
                let id = if key == "node" {
                    sim.node_id(target)
                } else {
                    sim.edge_id(target)
                }
                .unwrap_or_else(|e| panic!("{plant} has no '{target}': {e}"));
                (sim, key, id, plant)
            }
            Fixture::Source { src, target } => {
                let sim = Bridge::load(src).expect("inline plant loads");
                let id = sim
                    .node_id(target)
                    .unwrap_or_else(|e| panic!("the inline plant has no '{target}': {e}"));
                (sim, "node", id, "the inline plant")
            }
            // A loop's id is read off the snapshot beside its name, which is how a
            // frontend addresses one: there is no `loop_id(name)` on the bridge.
            Fixture::Inline { src, control } => {
                let sim = Bridge::load(src).expect("inline control plant loads");
                let id = snapshot_value(&sim)["controls"]
                    .as_array()
                    .and_then(|loops| {
                        loops
                            .iter()
                            .find(|l| l["name"] == control)
                            .and_then(|l| l["id"].as_i64())
                    })
                    .unwrap_or_else(|| panic!("inline plant has no control loop '{control}'"));
                (sim, "loop_id", id, "the inline control plant")
            }
            Fixture::Tripped { src, trip, ticks } => {
                let mut sim = Bridge::load(src).expect("inline trip plant loads");
                for _ in 0..ticks {
                    sim.tick().expect("the inline trip plant ticks");
                }
                let id = snapshot_value(&sim)["trips"]
                    .as_array()
                    .and_then(|trips| {
                        trips
                            .iter()
                            .find(|t| t["name"] == trip)
                            .and_then(|t| t["id"].as_i64())
                    })
                    .unwrap_or_else(|| panic!("inline plant has no trip '{trip}'"));
                (sim, "trip_id", id, "the inline trip plant")
            }
            Fixture::Burnt {
                plant,
                furnace,
                outlet,
            } => {
                let mut sim = bridge(plant);
                for _ in 0..1_160 {
                    sim.tick().expect("the burn-out demo ticks");
                }
                let heater = sim.node_id(furnace).expect("the furnace");
                let pipe = sim.edge_id(outlet).expect("its outlet");
                sim.apply_command_json(&format!(
                    r#"{{"cmd":"puncture_pipe","edge":{pipe},"area":0.0}}"#
                ))
                .expect("the patch");
                sim.apply_command_json(&format!(
                    r#"{{"cmd":"set_furnace_duty","node":{heater},"duty":0.0}}"#
                ))
                .expect("the cut");
                for _ in 0..600 {
                    sim.tick().expect("the cooling plant ticks");
                }
                (sim, "node", heater, plant)
            }
            Fixture::WallFailed {
                plant,
                bed,
                outlet,
                feed,
            } => {
                let src = scenario_src(plant).replace(
                    "bed_heat_capacity_mj_per_k = 30.0",
                    "bed_heat_capacity_mj_per_k = 0.5",
                );
                let mut sim = Bridge::load(&src).expect("the light wall-failure plant loads");
                for _ in 0..200 {
                    sim.tick().expect("the wall-failure demo ticks");
                }
                let id = sim.node_id(bed).expect("the bed");
                let pipe = sim.edge_id(outlet).expect("its outlet");
                let supply = sim.node_id(feed).expect("its feed");
                sim.apply_command_json(&format!(
                    r#"{{"cmd":"puncture_pipe","edge":{pipe},"area":0.0}}"#
                ))
                .expect("the patch");
                sim.apply_command_json(&format!(
                    r#"{{"cmd":"set_source_temperature","node":{supply},"temperature":473.15}}"#
                ))
                .expect("the chill");
                for _ in 0..400 {
                    sim.tick().expect("the cooling plant ticks");
                }
                (sim, "node", id, plant)
            }
            Fixture::Worn { src, machine } => {
                let mut sim = Bridge::load(src).expect("the inline wet machine loads");
                for _ in 0..3 {
                    sim.tick().expect("the inline wet machine ticks");
                }
                let id = sim.node_id(machine).expect("the machine");
                sim.apply_command_json(&format!(
                    r#"{{"cmd":"set_compressor_on","node":{id},"on":false}}"#
                ))
                .expect("the stop");
                (sim, "node", id, "the inline wet machine")
            }
            Fixture::GasLocked { src, pump } => {
                let mut sim = Bridge::load(src).expect("inline gas-lock plant loads");
                for _ in 0..40 {
                    sim.tick().expect("the inline gas-lock plant ticks");
                }
                let id = sim.node_id(pump).expect("the pump");
                sim.apply_command_json(&format!(
                    r#"{{"cmd":"set_pump_on","node":{id},"on":false}}"#
                ))
                .expect("the stop");
                (sim, "node", id, "the inline gas-lock plant")
            }
        };

        // Rewrite the placeholder id in the canned variant with one this
        // plant actually has, leaving every other field as written.
        let mut value = serde_json::to_value(&cmd).expect("Command to JSON");
        let object = value.as_object_mut().expect("Command is a JSON object");
        object.insert(key.to_string(), Value::from(id));

        sim.apply_command_json(&value.to_string())
            .unwrap_or_else(|e| panic!("{cmd:?} refused on {where_}: {e}"));
    }
}

/// The effects themselves, hand-picked per command. **Not exhaustive**, by
/// name and by intent: what each command should physically do differs enough
/// that a generic assertion would say nothing. Completeness of the variant
/// set is `every_command_variant_is_accepted_by_a_real_engine`'s job.
#[test]
fn each_command_has_its_documented_effect() {
    // Valve, pump and puncture, on M6.1's leaky plant.
    let mut sim = bridge(LEAKY);
    let valve = sim.node_id("discharge_valve").unwrap();
    let pump = sim.node_id("transfer_pump").unwrap();
    let pipe = sim.edge_id("fill_line").unwrap();

    sim.apply_command_json(&format!(
        r#"{{"cmd":"set_valve_opening","node":{valve},"opening":0.25}}"#
    ))
    .expect("valve opening accepted");
    assert!(
        snapshot_value(&sim)["nodes"][valve as usize]["kind"]["opening"]
            .as_f64()
            .unwrap()
            == 0.25,
        "SetValveOpening did not reach the valve"
    );

    sim.apply_command_json(&format!(
        r#"{{"cmd":"set_pump_on","node":{pump},"on":false}}"#
    ))
    .expect("pump command accepted");
    assert_eq!(
        snapshot_value(&sim)["nodes"][pump as usize]["kind"]["on"],
        Value::Bool(false),
        "SetPumpOn did not reach the pump"
    );

    sim.apply_command_json(&format!(
        r#"{{"cmd":"set_pump_on","node":{pump},"on":true}}"#
    ))
    .unwrap();
    sim.apply_command_json(&format!(
        r#"{{"cmd":"puncture_pipe","edge":{pipe},"area":0.0005}}"#
    ))
    .expect("puncture accepted");
    sim.tick().expect("tick after puncture");
    let leaked = snapshot_value(&sim)["edges"][pipe as usize]["leak_mass_flow"]
        .as_f64()
        .unwrap();
    assert!(
        leaked > 0.0,
        "PuncturePipe reached the engine but no mass left through the hole \
         (leak_mass_flow = {leaked}) — this is M6.0's defect, at the bridge"
    );

    // SetHeatInput: a fire on the receiving tank raises its temperature.
    let mut sim = bridge(LEAKY);
    let sink_tank = sim.node_id("receiving_tank").unwrap();
    let before = {
        sim.tick().unwrap();
        snapshot_value(&sim)["nodes"][sink_tank as usize]["kind"]["temperature"]
            .as_f64()
            .unwrap()
    };
    sim.apply_command_json(&format!(
        r#"{{"cmd":"set_heat_input","node":{sink_tank},"power":5000000.0}}"#
    ))
    .expect("heat input accepted");
    for _ in 0..20 {
        sim.tick().unwrap();
    }
    let after = snapshot_value(&sim)["nodes"][sink_tank as usize]["kind"]["temperature"]
        .as_f64()
        .unwrap();
    assert!(
        after > before,
        "SetHeatInput did not heat the tank ({before} K -> {after} K)"
    );
    // The two duty commands need their own units.
    let mut furnace = bridge("furnace_heater.toml");
    let heater = furnace.node_id("heater").unwrap();
    furnace
        .apply_command_json(&format!(
            r#"{{"cmd":"set_furnace_duty","node":{heater},"duty":250000.0}}"#
        ))
        .expect("furnace duty accepted");
    assert_eq!(
        snapshot_value(&furnace)["nodes"][heater as usize]["kind"]["duty"]
            .as_f64()
            .unwrap(),
        250_000.0,
        "SetFurnaceDuty did not reach the furnace"
    );

    let mut cooler = bridge("cooler_chiller.toml");
    let chiller = cooler.node_id("chiller").unwrap();
    cooler
        .apply_command_json(&format!(
            r#"{{"cmd":"set_cooler_duty","node":{chiller},"duty":250000.0}}"#
        ))
        .expect("cooler duty accepted");
    assert_eq!(
        snapshot_value(&cooler)["nodes"][chiller as usize]["kind"]["duty"]
            .as_f64()
            .unwrap(),
        250_000.0,
        "SetCoolerDuty did not reach the cooler"
    );
}

// ------------------------------------------------------- the trust boundary

/// `Engine::apply` **refuses** an out-of-range node or edge id (M27).
///
/// Until M27 this was a characterization test asserting that it PANICKED, the
/// behaviour the bridge's guard existed to keep unreachable. `core` now checks
/// every node and edge id a command names before any arm touches the graph
/// (rule 5), so the engine half of the trust boundary is an ordinary
/// `InvalidCommand`. Both kinds of id are asserted because they are two checks:
/// deleting the edge half alone used to leave `PuncturePipe` panicking.
///
/// The bridge's own guard stays — it is what gives a stale id the `unknown_id`
/// code rather than `invalid_command` (see `src/bridge.rs`).
#[test]
fn core_refuses_an_out_of_range_id() {
    let file = refinery_scenarios::load_str(&scenario_src(LEAKY)).unwrap();
    let mut engine = refinery_scenarios::build_engine(&file).unwrap();

    let commands = [
        (
            Command::SetPumpOn {
                node: NodeId(9999),
                on: false,
            },
            "NodeId(9999) names no node",
        ),
        // The trip guard reads the node's NAME for its message before the arm's
        // own lookup, so this one reached the graph first.
        (
            Command::SetValveOpening {
                node: NodeId(9999),
                opening: 0.5,
            },
            "NodeId(9999) names no node",
        ),
        (
            Command::PuncturePipe {
                edge: EdgeId(9999),
                area: SquareMeter(1.0e-4),
            },
            "EdgeId(9999) names no pipe",
        ),
    ];
    for (cmd, expected) in commands {
        let what = format!("{cmd:?}");
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.apply(cmd)));
        match outcome {
            Ok(Err(SimError::InvalidCommand(message))) => assert!(
                message.contains(expected),
                "{what}: refused, but not by the id check: {message}"
            ),
            Ok(other) => panic!("{what}: expected an InvalidCommand, got {other:?}"),
            Err(_) => panic!("{what}: core panicked on an out-of-range id (rule 5)"),
        }
    }
}

#[test]
fn an_out_of_range_id_is_refused_by_the_bridge_not_forwarded() {
    for (json, what) in [
        (r#"{"cmd":"set_pump_on","node":9999,"on":false}"#, "node"),
        (
            r#"{"cmd":"puncture_pipe","edge":9999,"area":0.0001}"#,
            "edge",
        ),
    ] {
        let mut sim = bridge(LEAKY);
        let before = sim.snapshot_json();
        let err = sim
            .apply_command_json(json)
            .expect_err("an out-of-range id must be refused");
        assert_eq!(
            ErrorReport::from(&err).code,
            "unknown_id",
            "wrong code for an out-of-range {what} id"
        );
        assert_eq!(
            sim.snapshot_json(),
            before,
            "a refused command changed the plant"
        );
    }
}

#[test]
fn malformed_and_unknown_commands_are_refused_without_touching_the_engine() {
    let cases = [
        ("not json at all", "bad_json"),
        (r#"{"cmd":"self_destruct","node":0}"#, "bad_json"),
        (r#"{"cmd":"set_pump_on","node":1}"#, "bad_json"), // missing field
        (
            r#"{"cmd":"set_valve_opening","node":1,"opening":2.0}"#,
            "invalid_command",
        ), // valid id, bad value
        (
            r#"{"cmd":"set_pump_on","node":0,"on":true}"#,
            "invalid_command",
        ), // valid id, not a pump
    ];
    for (json, expected_code) in cases {
        let mut sim = bridge(LEAKY);
        let before = sim.snapshot_json();
        let err = match sim.apply_command_json(json) {
            Err(err) => err,
            Ok(()) => panic!("expected a refusal for {json}, got Ok"),
        };
        assert_eq!(
            ErrorReport::from(&err).code,
            expected_code,
            "wrong code for {json}"
        );
        assert_eq!(
            sim.snapshot_json(),
            before,
            "a refused command changed the plant: {json}"
        );
    }
}

// ----------------------------------------------------------- names and ids

#[test]
fn names_resolve_to_the_ids_the_snapshot_reports() {
    let sim = bridge(LEAKY);
    let snapshot = snapshot_value(&sim);

    for node in snapshot["nodes"].as_array().unwrap() {
        let name = node["name"].as_str().unwrap();
        assert_eq!(
            sim.node_id(name).unwrap(),
            node["id"].as_i64().unwrap(),
            "node '{name}' resolves to the wrong id"
        );
    }
    for edge in snapshot["edges"].as_array().unwrap() {
        let name = edge["name"].as_str().unwrap();
        assert_eq!(
            sim.edge_id(name).unwrap(),
            edge["id"].as_i64().unwrap(),
            "edge '{name}' resolves to the wrong id"
        );
    }

    // Every name is listed, and nothing else is.
    assert_eq!(
        sim.node_names().len(),
        snapshot["nodes"].as_array().unwrap().len()
    );
    assert_eq!(
        sim.edge_names().len(),
        snapshot["edges"].as_array().unwrap().len()
    );

    // An unknown name is an error, not a panic and not a plausible id.
    let err = sim
        .node_id("no_such_node")
        .expect_err("unknown name refused");
    assert_eq!(ErrorReport::from(&err).code, "unknown_name");
    let err = sim
        .edge_id("no_such_edge")
        .expect_err("unknown name refused");
    assert_eq!(ErrorReport::from(&err).code, "unknown_name");
}

/// M6.1 splits a declared punctureable pipe into two halves plus an orifice.
/// The declared name must resolve to the UPSTREAM half — the edge
/// `PuncturePipe` addresses and the one carrying `leak_mass_flow` (DESIGN
/// §3b). Resolving to the downstream half would be silently wrong: both are
/// pipes, both carry flow, and only the leak number would give it away.
#[test]
fn the_declared_pipe_name_resolves_to_the_upstream_half() {
    let mut sim = bridge(LEAKY);
    let declared = sim.edge_id("fill_line").unwrap();
    let downstream = sim.edge_id("fill_line__downstream").unwrap();
    let orifice = sim.edge_id("fill_line__leak").unwrap();
    assert_ne!(declared, downstream);
    assert_ne!(declared, orifice);

    let snapshot = snapshot_value(&sim);
    let junction = snapshot["edges"][declared as usize]["to"].as_i64().unwrap();
    assert_eq!(
        snapshot["nodes"][junction as usize]["kind"]["type"], "junction",
        "the declared name is not the half that ends at the leak junction"
    );
    assert_eq!(
        snapshot["edges"][downstream as usize]["from"]
            .as_i64()
            .unwrap(),
        junction,
        "the downstream half does not start at the same junction"
    );

    // And it is the edge the leak flow is reported on.
    sim.apply_command_json(&format!(
        r#"{{"cmd":"puncture_pipe","edge":{declared},"area":0.0005}}"#
    ))
    .unwrap();
    sim.tick().unwrap();
    let snapshot = snapshot_value(&sim);
    assert!(
        snapshot["edges"][declared as usize]["leak_mass_flow"]
            .as_f64()
            .unwrap()
            > 0.0,
        "the declared name resolves to an edge that reports no leak"
    );
    assert_eq!(
        snapshot["edges"][downstream as usize]["leak_mass_flow"]
            .as_f64()
            .unwrap(),
        0.0
    );
}

/// Name uniqueness is a **requirement** of the lookup API — `Bridge::load`
/// refuses a plant that breaks it, because a duplicated name makes
/// `node_id`/`edge_id` ambiguous. The sweep over the repo's scenarios is
/// evidence that the requirement is not onerous in practice; it is not what
/// makes the requirement true.
#[test]
fn every_scenario_in_the_repo_loads_with_unique_names() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios");
    let mut checked = 0;
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort(); // deterministic order, and a deterministic failure message

    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let sim =
            Bridge::load(&src).unwrap_or_else(|e| panic!("{} failed to load: {e}", path.display()));
        let snapshot: Value = serde_json::from_str(&sim.snapshot_json()).unwrap();
        assert_eq!(
            sim.node_names().len(),
            snapshot["nodes"].as_array().unwrap().len(),
            "{} has duplicate node names",
            path.display()
        );
        assert_eq!(
            sim.edge_names().len(),
            snapshot["edges"].as_array().unwrap().len(),
            "{} has duplicate edge names",
            path.display()
        );
        checked += 1;
    }
    assert!(
        checked >= 10,
        "only {checked} scenarios swept — expected the whole folder"
    );
}

// ------------------------------------------------------------- the snapshot

/// Collect the JSON paths whose value is `null`, with array indices erased so
/// the result is a claim about FIELDS rather than about how many nodes the
/// fixture happens to have.
fn null_paths(value: &Value, path: &str, out: &mut Vec<String>) {
    match value {
        Value::Null => out.push(path.to_string()),
        Value::Array(items) => {
            for item in items {
                null_paths(item, &format!("{path}[]"), out);
            }
        }
        Value::Object(fields) => {
            for (key, item) in fields {
                let child = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                null_paths(item, &child, out);
            }
        }
        _ => {}
    }
}

fn snapshot_value(sim: &Bridge) -> Value {
    serde_json::from_str(&sim.snapshot_json()).expect("snapshot JSON parses as generic JSON")
}

/// Before the first tick, exactly three fields are `null` — the three the
/// engine documents as NaN until a solve has happened.
///
/// The gate is the field SET, not "the round trip fails": a round-trip
/// assertion would keep passing if a different field started emitting null,
/// or if serde changed which error it raised. The failed round trip is a
/// consequence, checked below as one.
#[test]
fn pre_tick_json_is_null_in_exactly_the_documented_fields() {
    let sim = bridge(LEAKY);
    assert_eq!(sim.tick_index(), 0, "fixture has already ticked");

    let mut found = Vec::new();
    null_paths(&snapshot_value(&sim), "", &mut found);
    found.sort();
    found.dedup();

    assert_eq!(
        found,
        vec![
            "edges[].dissipation_w".to_string(),
            "nodes[].pressure_pa".to_string(),
            "nodes[].temperature_k".to_string(),
        ],
        "the set of not-yet-solved fields changed; a scene reading any new one \
         gets null where it expected a number"
    );

    // The consequence, stated once: this JSON is emit-only until a tick.
    assert!(
        serde_json::from_str::<Snapshot>(&sim.snapshot_json()).is_err(),
        "pre-tick JSON round-trips now — which would mean the nulls are gone"
    );

    // A stored number is NOT a solved one: the tank's own temperature is real
    // while the node's resolved temperature is null. Both are correct.
    let snapshot = snapshot_value(&sim);
    let tank = snapshot["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"]["type"] == "tank")
        .unwrap();
    assert!(tank["temperature_k"].is_null());
    assert!(tank["kind"]["temperature"].as_f64().unwrap() > 0.0);
}

/// The slate crosses the bridge, and it is real BEFORE the first tick (M8.5).
///
/// Both halves matter to a scene. That the slate crosses at all is what lets
/// `demo/plant.gd` draw a fill level instead of mass on a shared scale — the
/// M6.2 deferral. That it is real pre-tick is what lets a scene lay itself out
/// in `_ready()`, before `_physics_process` has run once: like a name or a
/// tank's own temperature, the slate is a STORED quantity and not a solved one,
/// so it is the wrong side of this file's `null` boundary to be NaN.
///
/// The arithmetic itself is gated on the engine side
/// (`scenarios/tests/snapshot_slate.rs`); what is bridge-specific is that the
/// keys survive the crossing, since this JSON is a scene's only channel.
#[test]
fn the_slate_crosses_the_bridge_and_is_real_before_the_first_tick() {
    let sim = bridge(LEAKY);
    assert_eq!(sim.tick_index(), 0, "fixture has already ticked");
    let snapshot = snapshot_value(&sim);

    let slate = snapshot["slate"]
        .as_array()
        .expect("a snapshot carries a slate");
    assert_eq!(slate.len(), 1, "leaking_line is water only");
    assert_eq!(slate[0]["name"], "water");
    assert_eq!(
        slate[0]["density_kg_per_m3"].as_f64().unwrap(),
        998.0,
        "water's density crosses unrounded"
    );

    // The scene's own computation, over the keys the scene reads: a tank
    // declared at 8.0 m in a 10 m shell draws 80% full, with no tick required.
    let tank = snapshot["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == "supply_tank")
        .expect("leaking_line has a supply_tank")
        .clone();
    let fractions = tank["kind"]["composition"]["mass_fractions"]
        .as_array()
        .unwrap();
    let inverse: f64 = fractions
        .iter()
        .zip(slate)
        .filter(|(f, _)| f.as_f64().unwrap() > 0.0)
        .map(|(f, c)| f.as_f64().unwrap() / c["density_kg_per_m3"].as_f64().unwrap())
        .sum();
    let level = tank["kind"]["mass"].as_f64().unwrap()
        / ((1.0 / inverse) * tank["kind"]["area"].as_f64().unwrap());
    // The round trip is `(ρ·A·h)/(ρ·A)` in f64 — exact but for two roundings,
    // so the bound is a few ULP rather than a chosen tolerance.
    assert!(
        (level - 8.0).abs() < 1e-11,
        "supply_tank is declared at 8.0 m; the snapshot reconstructs {level}"
    );
    let fraction = level / tank["kind"]["height"].as_f64().unwrap();
    assert!(
        (fraction - 0.80).abs() < 1e-11,
        "8 m in a 10 m shell draws 80% full; got {fraction}"
    );
}

/// After a solve there are no nulls, and the JSON is **exactly** reversible.
///
/// The exactness half is load-bearing beyond this crate: it is what pins
/// `serde_json`'s `float_roundtrip` feature in the workspace manifest. Without
/// it the default parser lands 1–2 ULP off for some values, and a saved
/// snapshot would not reload as the state it was written from. Swept over
/// several plants and several ticks rather than one snapshot, because whether
/// a given float survives the default parser is luck — the first version of
/// this gate caught it on exactly two edge floats out of ~90.
#[test]
fn post_tick_json_has_no_nulls_and_round_trips_exactly() {
    for plant in [LEAKY, "tank_pump_valve.toml", "furnace_heater.toml"] {
        let mut sim = bridge(plant);
        for tick in 1..=25 {
            sim.tick()
                .unwrap_or_else(|e| panic!("{plant} tick {tick}: {e}"));

            let json = sim.snapshot_json();
            let mut found = Vec::new();
            null_paths(&snapshot_value(&sim), "", &mut found);
            assert!(found.is_empty(), "{plant} tick {tick}: null at {found:?}");

            let parsed: Snapshot = serde_json::from_str(&json)
                .unwrap_or_else(|e| panic!("{plant} tick {tick} does not parse: {e}"));
            assert_eq!(
                serde_json::to_string(&parsed).unwrap(),
                json,
                "{plant} tick {tick}: the JSON round trip is lossy — check that \
                 serde_json still has the `float_roundtrip` feature"
            );
        }
        assert_eq!(sim.tick_index(), 25);
    }
}

/// The bridge is a pass-through, not a second engine: driving it must give
/// byte-identical snapshots to driving `Engine` directly. This is what makes
/// every physics gate in `scenarios/tests` apply to the frontend too.
#[test]
fn the_bridge_reproduces_a_direct_engine_run_byte_for_byte() {
    let src = scenario_src(LEAKY);

    let file = refinery_scenarios::load_str(&src).unwrap();
    let mut direct = refinery_scenarios::build_engine(&file).unwrap();
    let mut sim = Bridge::load(&src).unwrap();

    let valve_direct = Command::SetValveOpening {
        node: NodeId(sim.node_id("discharge_valve").unwrap() as u32),
        opening: 0.3,
    };
    direct.apply(valve_direct).unwrap();
    sim.apply_command_json(&format!(
        r#"{{"cmd":"set_valve_opening","node":{},"opening":0.3}}"#,
        sim.node_id("discharge_valve").unwrap()
    ))
    .unwrap();

    for tick in 1..=50 {
        direct.tick().unwrap();
        sim.tick().unwrap();
        assert_eq!(
            serde_json::to_string(&direct.snapshot()).unwrap(),
            sim.snapshot_json(),
            "bridge and direct runs diverged at tick {tick}"
        );
    }
}

// ------------------------------------------------------------- error codes

/// Codes are a frontend contract: a scene branches on them. Every `SimError`
/// variant is constructed here, so a renamed code fails, and the mapping in
/// `src/bridge.rs` is itself a wildcard-free match, so a NEW variant fails to
/// compile rather than falling into a catch-all.
#[test]
fn error_codes_are_stable() {
    let cases: Vec<(BridgeError, &str)> = vec![
        (BridgeError::BadJson("x".into()), "bad_json"),
        (BridgeError::NotLoaded, "not_loaded"),
        (BridgeError::FileUnreadable("x".into()), "file_unreadable"),
        (BridgeError::UnknownId("x".into()), "unknown_id"),
        (BridgeError::UnknownName("x".into()), "unknown_name"),
        (BridgeError::DuplicateName("x".into()), "duplicate_name"),
        (BridgeError::BadRewind("x".into()), "bad_rewind"),
        (BridgeError::NothingToUndo("x".into()), "nothing_to_undo"),
        (BridgeError::ReplayDiverged("x".into()), "replay_diverged"),
        (BridgeError::BadSave("x".into()), "bad_save"),
        (BridgeError::SaveFormat("x".into()), "save_format"),
        (BridgeError::SaveDiverged("x".into()), "save_diverged"),
        (
            BridgeError::Sim(SimError::SolverDiverged {
                iterations: 7,
                residual: 1.5,
                residual_history: vec![9.0, 3.0, 1.5],
            }),
            "solver_diverged",
        ),
        (
            BridgeError::Sim(SimError::NonFiniteState {
                location: "somewhere".into(),
            }),
            "non_finite_state",
        ),
        (
            BridgeError::Sim(SimError::InvalidCommand("x".into())),
            "invalid_command",
        ),
        (BridgeError::Sim(SimError::Scenario("x".into())), "scenario"),
        (
            BridgeError::Sim(SimError::Numerical("x".into())),
            "numerical",
        ),
    ];

    for (err, expected) in &cases {
        let report = ErrorReport::from(err);
        assert_eq!(&report.code, expected, "code changed for {err:?}");
        assert!(!report.message.is_empty(), "empty message for {err:?}");
    }

    // The diverged report carries the summary and NOT the history — the
    // decision recorded in `BridgeError`'s docs, gated so it stays true.
    // Found by code rather than by index: a variant added above must not
    // silently re-point this at a different error.
    let diverged = ErrorReport::from(
        &cases
            .iter()
            .find(|(_, code)| *code == "solver_diverged")
            .expect("the diverged case is still in the list")
            .0,
    );
    assert!(
        diverged.message.contains('7') && diverged.message.contains("1.500e0"),
        "the diverged summary lost its iterations/residual: {}",
        diverged.message
    );
    assert!(
        !diverged.message.contains("9"),
        "the residual history leaked into the game-facing payload: {}",
        diverged.message
    );
}

// ----------------------------------------------------------------- Session

// `Session` is what the gdext binding calls, method for method. Everything
// below therefore gates code that no test can otherwise reach: the binding's
// own lines are `GString` marshalling with the decisions removed, so gating
// `Session` is gating the binding's behaviour.

fn outcome_code(json: &str) -> Option<String> {
    let value: Value = serde_json::from_str(json).expect("an outcome is JSON");
    match value {
        Value::Null => None,
        other => Some(
            other["code"]
                .as_str()
                .expect("an outcome that is not null carries a code")
                .to_string(),
        ),
    }
}

/// A Godot node exists before it is told what to simulate, so every call has
/// to answer in that state. **All of them, not the ones someone remembered**:
/// the point is that a scene calling any method on a fresh node gets a
/// documented value instead of a panic or a plausible-looking lie.
#[test]
fn every_session_call_answers_before_a_scenario_is_loaded() {
    let mut sim = Session::new();

    assert!(!sim.is_loaded());
    assert_eq!(sim.tick_index(), MISSING_ID, "unloaded must not read as 0");
    assert_eq!(sim.node_id("supply_tank"), MISSING_ID);
    assert_eq!(sim.edge_id("fill_line"), MISSING_ID);
    assert_eq!(sim.snapshot_json(), "null");
    assert_eq!(sim.node_names_json(), "null");
    assert_eq!(sim.edge_names_json(), "null");
    assert_eq!(sim.journal_json(10), "null");

    assert_eq!(outcome_code(&sim.tick()).as_deref(), Some("not_loaded"));
    assert_eq!(
        outcome_code(&sim.apply_command_json(r#"{"cmd":"set_pump_on","node":1,"on":false}"#))
            .as_deref(),
        Some("not_loaded"),
        "a command must not be judged before there is a plant to judge it against"
    );
    assert_eq!(outcome_code(&sim.rewind(0)).as_deref(), Some("not_loaded"));
    assert_eq!(outcome_code(&sim.recover()).as_deref(), Some("not_loaded"));
    assert_eq!(sim.last_good_tick(), MISSING_ID);
    assert_eq!(
        outcome_code(&sim.save_json("{}")).as_deref(),
        Some("not_loaded")
    );

    // And loading turns all of that on.
    assert_eq!(outcome_code(&sim.load_scenario(&scenario_src(LEAKY))), None);
    assert!(sim.is_loaded());
    assert_eq!(sim.tick_index(), 0, "loaded but unsolved is 0, not -1");
    assert!(sim.node_id("supply_tank") >= 0);
    assert_ne!(sim.snapshot_json(), "null");
}

/// Success is the JSON `null`, failure is an object with a code. One shape,
/// so a scene parses once and branches on truthiness — the contract the
/// binding's return type rests on.
#[test]
fn a_session_outcome_is_null_or_a_coded_object() {
    let mut sim = Session::new();
    assert_eq!(sim.load_scenario(&scenario_src(LEAKY)), "null");
    assert_eq!(sim.tick(), "null");

    let refused = sim.apply_command_json("not json at all");
    let value: Value = serde_json::from_str(&refused).expect("a refusal is JSON");
    assert_eq!(value["code"], "bad_json");
    assert!(
        value["message"].as_str().is_some_and(|m| !m.is_empty()),
        "a refusal with no message tells a log nothing: {refused}"
    );
}

/// A typo in a scenario path must not destroy a running game. The previously
/// loaded plant survives a failed load **unchanged** — same rule a refused
/// `Command` follows, and the only reason this is testable at all is that the
/// decision lives here rather than in the binding.
#[test]
fn a_failed_load_leaves_the_running_plant_untouched() {
    let mut sim = Session::new();
    sim.load_scenario(&scenario_src(LEAKY));
    for _ in 0..10 {
        assert_eq!(sim.tick(), "null");
    }
    let before = sim.snapshot_json();

    assert_eq!(
        outcome_code(&sim.load_scenario("this is not toml")).as_deref(),
        Some("scenario")
    );
    assert!(sim.is_loaded(), "a failed load unloaded the running plant");
    assert_eq!(sim.tick_index(), 10);
    assert_eq!(
        sim.snapshot_json(),
        before,
        "a failed load disturbed the running plant"
    );

    // A successful load, by contrast, does replace it.
    assert_eq!(
        outcome_code(&sim.load_scenario(&scenario_src("tank_pump_valve.toml"))),
        None
    );
    assert_eq!(sim.tick_index(), 0);
}

/// The names lookups are the same phone book, in the shape that crosses.
#[test]
fn session_name_lists_match_the_bridges() {
    let mut sim = Session::new();
    sim.load_scenario(&scenario_src(LEAKY));
    let direct = bridge(LEAKY);

    let nodes: Vec<String> = serde_json::from_str(&sim.node_names_json()).unwrap();
    let edges: Vec<String> = serde_json::from_str(&sim.edge_names_json()).unwrap();
    assert_eq!(nodes, direct.node_names());
    assert_eq!(edges, direct.edge_names());
    assert!(edges.contains(&"fill_line__leak".to_string()));

    for name in &nodes {
        assert_eq!(sim.node_id(name), direct.node_id(name).unwrap());
    }
    assert_eq!(
        sim.node_id("no_such_node"),
        MISSING_ID,
        "an unknown name must not resolve to a plausible id"
    );
}

/// The binding's whole claim to correctness is that `Session` is a
/// pass-through. Driving one against a direct `Engine` for 50 ticks, with a
/// command applied, is that claim as a gate — the `Bridge`-level version of
/// this test does not cover the `Option` layer the binding actually talks to.
#[test]
fn a_session_reproduces_a_direct_engine_run_byte_for_byte() {
    let src = scenario_src(LEAKY);

    let file = refinery_scenarios::load_str(&src).unwrap();
    let mut direct = refinery_scenarios::build_engine(&file).unwrap();
    let mut sim = Session::new();
    assert_eq!(sim.load_scenario(&src), "null");

    let pipe = sim.edge_id("fill_line");
    direct
        .apply(Command::PuncturePipe {
            edge: EdgeId(pipe as u32),
            area: SquareMeter(5.0e-4),
        })
        .unwrap();
    assert_eq!(
        sim.apply_command_json(&format!(
            r#"{{"cmd":"puncture_pipe","edge":{pipe},"area":0.0005}}"#
        )),
        "null"
    );

    for tick in 1..=50 {
        direct.tick().unwrap();
        assert_eq!(sim.tick(), "null");
        assert_eq!(
            serde_json::to_string(&direct.snapshot()).unwrap(),
            sim.snapshot_json(),
            "session and direct runs diverged at tick {tick}"
        );
    }
    assert_eq!(sim.tick_index(), 50);
}

#[test]
fn a_scenario_that_does_not_load_reports_as_a_scenario_error() {
    let err = match Bridge::load("this is not toml") {
        Err(err) => err,
        Ok(_) => panic!("garbage TOML loaded as a plant"),
    };
    assert_eq!(ErrorReport::from(&err).code, "scenario");
}

// ------------------------------------------------- refusals a player reads

/// Every command shape that addresses a node, with a value each refusal of
/// the VALUE lets through, so what is refused is the node itself (its kind,
/// its trip, its loop). `{n}` is the node; `{c}` a composition of the plant's
/// own length. The shapes are `command_storm.rs`'s, written out here.
const NODE_SHAPES: &[&str] = &[
    r#"{"cmd":"set_valve_opening","node":{n},"opening":0.5}"#,
    r#"{"cmd":"set_valve_opening","node":{n},"opening":0.0}"#,
    r#"{"cmd":"set_pump_on","node":{n},"on":true}"#,
    r#"{"cmd":"vent_pump","node":{n}}"#,
    r#"{"cmd":"set_compressor_on","node":{n},"on":true}"#,
    r#"{"cmd":"set_liquid_protection","node":{n},"on":true}"#,
    r#"{"cmd":"repair_compressor","node":{n}}"#,
    r#"{"cmd":"set_heat_input","node":{n},"power":0.0}"#,
    r#"{"cmd":"set_furnace_duty","node":{n},"duty":100000.0}"#,
    r#"{"cmd":"set_cooler_duty","node":{n},"duty":100000.0}"#,
    r#"{"cmd":"set_cooling_water_flow","node":{n},"flow":10.0}"#,
    r#"{"cmd":"replace_tubes","node":{n}}"#,
    r#"{"cmd":"repair_bed_wall","node":{n}}"#,
    r#"{"cmd":"set_reservoir_pressure","node":{n},"pressure":200000.0}"#,
    r#"{"cmd":"set_source_temperature","node":{n},"temperature":300.0}"#,
    r#"{"cmd":"set_source_composition","node":{n},"composition":{"mass_fractions":{c}}}"#,
    r#"{"cmd":"set_reflux_ratio","node":{n},"reflux_ratio":1.0}"#,
    r#"{"cmd":"set_reboiler_duty","node":{n},"duty":100000.0}"#,
    r#"{"cmd":"set_pumparound_duty","node":{n},"pumparound":7,"duty":100000.0}"#,
    r#"{"cmd":"set_loop_flow","node":{n},"pumparound_loop":7,"flow":10.0}"#,
    r#"{"cmd":"set_loop_return_temperature","node":{n},"pumparound_loop":7,"temperature":400.0}"#,
    r#"{"cmd":"set_total_reflux","node":{n},"on":true}"#,
    r#"{"cmd":"set_slop_drain","node":{n},"open":false}"#,
    r#"{"cmd":"set_condenser_cooling","node":{n},"on":false}"#,
];

/// Every command a plant refuses, sent to every node, pipe, loop and trip it
/// has — once with its trips armed, once with all of them pressed. The text
/// of each `InvalidCommand`, deduplicated.
fn every_refusal(plant: &str) -> std::collections::BTreeSet<String> {
    let mut sim = bridge(plant);
    for _ in 0..3 {
        sim.tick().expect("the plant runs");
    }
    let snapshot: Value = serde_json::from_str(&sim.snapshot_json()).unwrap();
    let count = |key: &str| snapshot[key].as_array().map_or(0, Vec::len);
    let (slate, loops, trips) = (count("slate"), count("controls"), count("trips"));
    let composition = format!("{:?}", {
        let mut x = vec![0.0_f64; slate];
        x[0] = 1.0;
        x
    });
    let nodes: Vec<i64> = sim
        .node_names()
        .iter()
        .map(|name| sim.node_id(name).unwrap())
        .collect();
    let edges: Vec<i64> = sim
        .edge_names()
        .iter()
        .map(|name| sim.edge_id(name).unwrap())
        .collect();
    let mut refusals = std::collections::BTreeSet::new();
    let mut send = |sim: &mut Bridge, json: String| {
        if let Err(BridgeError::Sim(SimError::InvalidCommand(message))) =
            sim.apply_command_json(&json)
        {
            refusals.insert(message);
        }
    };
    for pressed in [false, true] {
        if pressed {
            for trip in 0..trips {
                send(
                    &mut sim,
                    format!(r#"{{"cmd":"manual_trip","trip_id":{trip}}}"#),
                );
            }
        }
        for &node in &nodes {
            for shape in NODE_SHAPES {
                let json = shape
                    .replace("{n}", &node.to_string())
                    .replace("{c}", &composition);
                send(&mut sim, json);
            }
        }
        for &edge in &edges {
            send(
                &mut sim,
                format!(r#"{{"cmd":"puncture_pipe","edge":{edge},"area":0.0001}}"#),
            );
        }
        for id in 0..loops {
            for json in [
                format!(r#"{{"cmd":"set_controller_mode","loop_id":{id},"mode":"auto"}}"#),
                format!(
                    r#"{{"cmd":"set_setpoint","loop_id":{id},"value":{{"variable":"level","m":5.0}}}}"#
                ),
            ] {
                send(&mut sim, json);
            }
        }
        for trip in 0..trips {
            send(
                &mut sim,
                format!(r#"{{"cmd":"reset_trip","trip_id":{trip}}}"#),
            );
        }
    }
    refusals
}

/// A refusal is shown to the player as it comes back (docs/DESIGN.md §44
/// rule 2), so it names equipment by name, never by its id's debug form
/// (`NodeId(21)`) — plan `refusal-messages.md`, ledger F6. The exception, an
/// id that names nothing, cannot arise here: every id sent is the plant's own.
///
/// The hydrocracker has valves, pumps, coolers, beds, loops and trips; the
/// three column plants add a cut-point column, pumparound loops and a column
/// that holds liquid with a condenser limit.
#[test]
fn a_refusal_names_its_equipment_not_its_id() {
    let mut refusals = std::collections::BTreeSet::new();
    for plant in [
        "hydrocracker_hydrogen_quench.toml",
        "crude_column.toml",
        "crude_unit_loops.toml",
        "crude_unit_overfill.toml",
    ] {
        refusals.extend(every_refusal(plant));
    }
    let leaks: Vec<&String> = refusals.iter().filter(|m| m.contains("Id(")).collect();
    assert!(
        leaks.is_empty(),
        "{} of {} refusals print an id:\n{}",
        leaks.len(),
        refusals.len(),
        leaks
            .iter()
            .map(|m| m.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    // The sweep reached what it is for: many kinds of refusal, and F6's own.
    assert!(refusals.len() >= 30, "only {} refusals", refusals.len());
    let held = refusals
        .iter()
        .find(|m| m.contains("is held at opening"))
        .expect("a valve a latched trip holds was refused");
    assert!(
        held.contains("moved by hand") && !held.contains("reopened"),
        "F6: a trip-held valve's refusal says what any move needs: {held}"
    );
}

// ----------------------------------------------------------- Rewind (M76)

// A failed tick is not the end of the session (docs/plans/failed-tick-
// recovery.md, slice 1). The engine is deterministic, so the plant at any past
// tick is the plant file plus every command that reached the engine, each sent
// again at the tick it was first sent at. These gate that the session keeps
// that record and replays it exactly.

fn valve_json(node: i64, opening: f64) -> String {
    format!(r#"{{"cmd":"set_valve_opening","node":{node},"opening":{opening}}}"#)
}

/// A fresh session on `src`, ticked to `ticks`, sending each `(tick, json)`
/// when the tick index equals its tick — in list order, so two at one tick go
/// in the order given. A command at `ticks` itself is sent after the last
/// tick. Every tick must succeed; the commands' outcomes are not judged here.
fn run_with(src: &str, commands: &[(i64, String)], ticks: i64) -> Session {
    let mut sim = Session::new();
    assert_eq!(sim.load_scenario(src), "null");
    let mut next = commands.iter().peekable();
    loop {
        while let Some((_, json)) = next.next_if(|(at, _)| *at == sim.tick_index()) {
            sim.apply_command_json(json);
        }
        if sim.tick_index() == ticks {
            return sim;
        }
        assert_eq!(sim.tick(), "null", "tick {} failed", sim.tick_index() + 1);
    }
}

/// The valve commands the replay tests send on the leaking line: one before
/// the first tick, two at one tick whose ORDER decides the valve, one exactly
/// at the tick `rewind(150)` goes back to, and one after it.
fn leaky_commands(valve: i64) -> Vec<(i64, String)> {
    vec![
        (0, valve_json(valve, 0.3)),
        (100, valve_json(valve, 0.9)),
        (100, valve_json(valve, 0.5)),
        (150, valve_json(valve, 0.1)),
        (200, valve_json(valve, 0.8)),
    ]
}

/// Replay is exact: rewinding to the tick a session stands at gives the same
/// plant to the bit, and so does a fresh session fed the same commands — and
/// the rewound plant goes on to tick the same as one never rewound.
#[test]
fn a_rewind_to_now_rebuilds_the_same_plant() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let commands = leaky_commands(valve);

    let mut sim = run_with(&src, &commands, 300);
    let before = sim.snapshot_json();
    assert_eq!(sim.rewind(300), "null");
    assert_eq!(sim.tick_index(), 300);
    assert_eq!(
        sim.snapshot_json(),
        before,
        "rewind(300) at 300 moved the plant"
    );
    assert_eq!(run_with(&src, &commands, 300).snapshot_json(), before);

    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    assert_eq!(
        sim.snapshot_json(),
        run_with(&src, &commands, 350).snapshot_json(),
        "the rewound plant ticks on differently from one never rewound"
    );
}

/// The history of a plant (M102) is written again by the replay: a rewind
/// forgets what came after, and a save needs to hold none of it.
#[test]
fn the_history_follows_a_rewind_and_a_save() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let mut sim = run_with(&src, &leaky_commands(valve), 300);
    let read = |sim: &Session, last| -> Vec<Value> {
        serde_json::from_str(&sim.journal_json(last)).expect("an array")
    };
    let all = read(&sim, 100);
    let openings = |entries: &[Value]| -> Vec<f64> {
        let commands = entries.iter().filter_map(|e| e.get("command"));
        commands.map(|c| c["opening"].as_f64().unwrap()).collect()
    };
    assert_eq!(openings(&all), [0.3, 0.9, 0.5, 0.1, 0.8]);
    assert_eq!(read(&sim, 2), all[all.len() - 2..]);
    assert!(read(&sim, 0).is_empty() && read(&sim, -1).is_empty());

    let saved = loaded_from(&save_of(&sim));
    assert_eq!(saved.journal_json(100), sim.journal_json(100));
    assert_eq!(sim.rewind(150), "null");
    assert_eq!(openings(&read(&sim, 100)), [0.3, 0.9, 0.5]);
}

/// `rewind(150)` is the plant as tick 150 left it, before anything sent at
/// 150: the command at 150 and the one at 200 are gone, so ticking on to 300
/// gives a run that never sent them. Order within a tick is kept.
#[test]
fn a_rewind_forgets_the_commands_from_its_tick_on() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let commands = leaky_commands(valve);
    let kept: Vec<(i64, String)> = commands
        .iter()
        .filter(|(at, _)| *at < 150)
        .cloned()
        .collect();

    let mut sim = run_with(&src, &commands, 300);
    assert_eq!(sim.rewind(150), "null");
    assert_eq!(sim.tick_index(), 150);
    assert_eq!(
        sim.snapshot_json(),
        run_with(&src, &kept, 150).snapshot_json()
    );
    for _ in 0..150 {
        assert_eq!(sim.tick(), "null");
    }
    let never_sent = run_with(&src, &kept, 300).snapshot_json();
    assert_eq!(sim.snapshot_json(), never_sent);

    // The fixture can tell: the two commands at tick 100 the other way round
    // leave a different plant, so the equality above checked their order.
    let mut swapped = kept.clone();
    swapped.swap(1, 2);
    assert_ne!(run_with(&src, &swapped, 300).snapshot_json(), never_sent);

    // Back to the start: the plant as loaded, even the command at tick 0 gone.
    assert_eq!(sim.rewind(0), "null");
    assert_eq!(sim.tick_index(), 0);
    assert_eq!(sim.snapshot_json(), loaded(&src).snapshot_json());
}

/// A rewind into the future, or before the start, is refused and moves
/// nothing.
#[test]
fn a_rewind_outside_the_run_is_refused() {
    let src = scenario_src(LEAKY);
    let mut sim = run_with(&src, &[], 40);
    let before = sim.snapshot_json();
    for to in [-1, 41, i64::MAX] {
        assert_eq!(outcome_code(&sim.rewind(to)).as_deref(), Some("bad_rewind"));
        assert_eq!(sim.tick_index(), 40);
        assert_eq!(sim.snapshot_json(), before);
    }
}

/// A command the engine refused still reached it, and is still in the
/// record: the engine notes that a command arrived before it judges it, and
/// on a plant whose lines carry vapour that note changes the next tick's
/// start (`Engine::apply`, M69.2). A replay that left the refused command out
/// would rebuild a different plant.
#[test]
fn a_refused_command_is_replayed_too() {
    let src = scenario_src("flashing_rundown.toml");
    let tank = loaded(&src).node_id("rundown_tank");
    let refused = valve_json(tank, 0.5);

    let mut sim = loaded(&src);
    for _ in 0..30 {
        assert_eq!(sim.tick(), "null");
    }
    assert_eq!(
        outcome_code(&sim.apply_command_json(&refused)).as_deref(),
        Some("invalid_command"),
        "the fixture needs a command the engine itself refuses"
    );
    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    let before = sim.snapshot_json();
    assert_ne!(
        before,
        run_with(&src, &[], 80).snapshot_json(),
        "the fixture needs a plant where the refused command leaves a trace"
    );
    assert_eq!(sim.rewind(80), "null");
    assert_eq!(sim.snapshot_json(), before);

    // A command the BRIDGE refused (bad JSON, an unknown id) never reached the
    // engine and is not recorded. Recording it would change nothing a frontend
    // can see — replayed, it is refused the same way — so this only pins that
    // such a command does not spoil a rewind.
    assert_eq!(
        outcome_code(&sim.apply_command_json("not json")).as_deref(),
        Some("bad_json")
    );
    assert_eq!(sim.tick(), "null");
    assert_eq!(sim.rewind(81), "null");
}

fn recovery(json: &str) -> (i64, Vec<String>) {
    let value: Value = serde_json::from_str(json).expect("recover answers JSON");
    assert!(value.get("code").is_none(), "recover refused: {json}");
    let dropped = value["dropped"]
        .as_array()
        .expect("dropped is a list")
        .iter()
        .map(|c| {
            c.as_str()
                .expect("each dropped command is its JSON text")
                .to_string()
        })
        .collect();
    (
        value["rewound_to"].as_i64().expect("rewound_to is a tick"),
        dropped,
    )
}

/// A command that breaks the very next tick: the tick fails, `recover` puts
/// the plant back as it was just before the command, says which command it
/// undid, and the plant runs on. A second `recover` undoes the command before
/// that one; with none left it is refused and moves nothing.
#[test]
fn recover_undoes_the_command_that_broke_the_next_tick() {
    let src = scenario_src("vessel_pressure_control.toml");
    let mut sim = loaded(&src);
    let header = sim.node_id("header");
    let flare = sim.node_id("flare");
    let harmless =
        format!(r#"{{"cmd":"set_reservoir_pressure","node":{header},"pressure":2900000.0}}"#);
    let breaking = format!(r#"{{"cmd":"set_reservoir_pressure","node":{flare},"pressure":1e300}}"#);

    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    assert_eq!(sim.apply_command_json(&harmless), "null");
    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    let good = sim.snapshot_json();
    assert_eq!(
        sim.apply_command_json(&breaking),
        "null",
        "accepted: no ceiling"
    );
    assert!(
        outcome_code(&sim.tick()).is_some(),
        "the next tick must fail"
    );
    assert_eq!(sim.last_good_tick(), 100);

    let (to, dropped) = recovery(&sim.recover());
    assert_eq!(to, 100);
    assert_eq!(dropped, vec![breaking]);
    assert_eq!(sim.tick_index(), 100);
    assert_eq!(sim.snapshot_json(), good, "not the plant as it was");
    for _ in 0..500 {
        assert_eq!(sim.tick(), "null");
    }

    let (to, dropped) = recovery(&sim.recover());
    assert_eq!((to, dropped), (50, vec![harmless]));
    assert_eq!(sim.snapshot_json(), run_with(&src, &[], 50).snapshot_json());

    let before = sim.snapshot_json();
    assert_eq!(
        outcome_code(&sim.recover()).as_deref(),
        Some("nothing_to_undo")
    );
    assert_eq!(sim.tick_index(), 50);
    assert_eq!(sim.snapshot_json(), before);
}

/// A command whose harm shows only some ticks later: 1 GW into the knockout
/// drum, which runs four good ticks and then fails (found by sending each
/// extreme value to each small plant; the command storm's freezing feed fails
/// at once when sent alone). `recover` goes back past the good ticks between,
/// to just before the command — the user's choice of 2026-11-14, so a delayed
/// failure does not fail again at once.
#[test]
fn recover_goes_back_past_a_delayed_failure() {
    let src = scenario_src("knockout_drum.toml");
    let mut sim = loaded(&src);
    let drum = sim.node_id("drum");
    let heating = format!(r#"{{"cmd":"set_heat_input","node":{drum},"power":1e9}}"#);
    for _ in 0..20 {
        assert_eq!(sim.tick(), "null");
    }
    let good = sim.snapshot_json();
    assert_eq!(sim.apply_command_json(&heating), "null");
    let mut failed = None;
    for _ in 0..400 {
        if outcome_code(&sim.tick()).is_some() {
            failed = Some(sim.tick_index());
            break;
        }
    }
    let last_good = failed.expect("1 GW must break the drum");
    assert!(
        last_good > 20,
        "the fixture needs a DELAYED failure, got {last_good}"
    );
    assert_eq!(sim.last_good_tick(), last_good);

    let (to, dropped) = recovery(&sim.recover());
    assert_eq!((to, dropped), (20, vec![heating]));
    assert_eq!(sim.snapshot_json(), good);
    for _ in 0..500 {
        assert_eq!(sim.tick(), "null");
    }
}

/// A newly loaded plant starts a new record: nothing from the plant before
/// it is undone or replayed.
#[test]
fn a_load_starts_a_new_record() {
    let mut sim = run_with(&scenario_src(LEAKY), &[], 0);
    let valve = sim.node_id("discharge_valve");
    assert_eq!(sim.apply_command_json(&valve_json(valve, 0.4)), "null");
    assert_eq!(
        sim.load_scenario(&scenario_src("tank_pump_valve.toml")),
        "null"
    );
    assert_eq!(
        outcome_code(&sim.recover()).as_deref(),
        Some("nothing_to_undo")
    );
    assert_eq!(sim.tick(), "null");
    assert_eq!(sim.rewind(1), "null");
    assert_eq!(sim.last_good_tick(), 1);
}

fn loaded(src: &str) -> Session {
    let mut sim = Session::new();
    assert_eq!(sim.load_scenario(src), "null");
    sim
}

/// `recover` undoes ONE command, the last the engine accepted: one sent
/// before it at the same tick stays, and a refused one after it is not what
/// gets undone.
#[test]
fn recover_undoes_only_the_last_accepted_command() {
    let src = scenario_src(LEAKY);
    let mut sim = run_with(&src, &[], 10);
    let valve = sim.node_id("discharge_valve");
    let tank = sim.node_id("receiving_tank");
    let first = valve_json(valve, 0.3);
    let second = valve_json(valve, 0.6);
    assert_eq!(sim.apply_command_json(&first), "null");
    assert_eq!(sim.apply_command_json(&second), "null");
    assert_eq!(
        outcome_code(&sim.apply_command_json(&valve_json(tank, 0.5))).as_deref(),
        Some("invalid_command")
    );

    let (to, dropped) = recovery(&sim.recover());
    assert_eq!((to, dropped), (10, vec![second]));
    let kept = vec![(10, first)];
    assert_eq!(
        sim.snapshot_json(),
        run_with(&src, &kept, 10).snapshot_json()
    );
    for _ in 0..20 {
        assert_eq!(sim.tick(), "null");
    }
    assert_eq!(
        sim.snapshot_json(),
        run_with(&src, &kept, 30).snapshot_json()
    );
}

/// A failed tick is not all-or-nothing: the trips, latches and loops run
/// before the solve, so a failed attempt moves the plant. A frontend that
/// carries on after one — a correcting command, then good ticks — has a plant
/// that went through it, and a rewind must go through it too: the failed
/// attempt is in the record and is replayed, failing again.
#[test]
fn a_failed_tick_is_replayed_too() {
    let src = scenario_src("vessel_pressure_control.toml");
    let mut sim = loaded(&src);
    let flare = sim.node_id("flare");
    let breaking = format!(r#"{{"cmd":"set_reservoir_pressure","node":{flare},"pressure":1e300}}"#);
    let mending =
        format!(r#"{{"cmd":"set_reservoir_pressure","node":{flare},"pressure":110000.0}}"#);
    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    assert_eq!(sim.apply_command_json(&breaking), "null");
    assert!(
        outcome_code(&sim.tick()).is_some(),
        "the next tick must fail"
    );
    assert_eq!(sim.apply_command_json(&mending), "null");
    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    let before = sim.snapshot_json();
    assert_ne!(
        before,
        run_with(&src, &[(50, breaking.clone()), (50, mending)], 100).snapshot_json(),
        "the fixture needs a failed attempt that leaves a trace"
    );
    assert_eq!(sim.rewind(100), "null");
    assert_eq!(
        sim.snapshot_json(),
        before,
        "the replay skipped the failed attempt"
    );

    // `recover` undoes the mending command, back to the state it was sent
    // into — the failed attempt's — and then the breaking one, back to the
    // plant as tick 50 left it.
    let (to, _) = recovery(&sim.recover());
    assert_eq!(to, 50);
    let (to, dropped) = recovery(&sim.recover());
    assert_eq!((to, dropped), (50, vec![breaking]));
    assert_eq!(sim.snapshot_json(), run_with(&src, &[], 50).snapshot_json());
}

// ------------------------------------------------------ Save and load (M77)

// A save is the plant file plus the record M76 keeps — every command that
// reached the engine, accepted or refused, and every failed tick, each at its
// tick — and loading one replays it (docs/plans/save-and-load.md, slice 1).
// These gate that a loaded save is the saved plant to the bit, and that a save
// that cannot be that plant is refused without touching the running one.

/// What a screen hands `save_json` to have back on load: opaque to the bridge.
const NOTE: &str = r#"{"scene":"res://demo/pump.tscn","plant":"gaslock","said":{"a":"b"}}"#;

fn save_of(sim: &Session) -> String {
    let save = sim.save_json(NOTE);
    assert_eq!(outcome_code_of_object(&save), None, "save refused: {save}");
    save
}

/// `save_json` answers a save (an object with `format`) or a refusal (an
/// object with `code`); this is the code, or `None` for a save.
fn outcome_code_of_object(json: &str) -> Option<String> {
    let value: Value = serde_json::from_str(json).expect("save_json answers JSON");
    value
        .get("code")
        .map(|code| code.as_str().expect("a code is text").to_string())
}

fn loaded_from(save: &str) -> Session {
    let mut sim = Session::new();
    assert_eq!(sim.load_save(save), "null", "the save did not load");
    sim
}

/// A save loads as the plant it was made from, byte for byte, and the two go
/// on the same: one more command to each and 500 ticks. The screen's note
/// comes back as it went in.
#[test]
fn a_save_loads_as_the_same_plant() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let mut sim = run_with(&src, &leaky_commands(valve), 300);
    let save = save_of(&sim);

    let value: Value = serde_json::from_str(&save).unwrap();
    assert_eq!(value["format"], 1);
    assert_eq!(value["tick"], 300);
    assert_eq!(value["engine"], env!("CARGO_PKG_VERSION"));
    assert_eq!(value["scenario_source"], src.as_str());
    assert_eq!(
        value["frontend"],
        serde_json::from_str::<Value>(NOTE).unwrap()
    );

    let fingerprint = value["fingerprint"]
        .as_str()
        .expect("a save has a fingerprint");
    assert!(
        fingerprint.starts_with("fnv1a64:") && fingerprint.len() == 8 + 16,
        "{fingerprint}"
    );

    let mut again = loaded_from(&save);
    assert_eq!(again.tick_index(), 300);
    assert_eq!(again.snapshot_json(), sim.snapshot_json());
    assert_eq!(
        again.load_note(),
        "",
        "a save loaded as it was has nothing to say"
    );

    let more = valve_json(valve, 0.35);
    assert_eq!(sim.apply_command_json(&more), "null");
    assert_eq!(again.apply_command_json(&more), "null");
    for _ in 0..500 {
        assert_eq!(sim.tick(), "null");
        assert_eq!(again.tick(), "null");
    }
    assert_eq!(again.snapshot_json(), sim.snapshot_json());
}

/// The two things M76 found a replay must repeat survive a save too: a command
/// the engine refused (it moves a vapour plant's next tick) and a failed tick
/// (it moves the plant before it fails). A save that kept only the accepted
/// commands would load as a different plant, or not at all.
#[test]
fn a_save_keeps_refused_commands_and_failed_ticks() {
    // The refused command, on the vapour plant of `a_refused_command_is_replayed_too`.
    let src = scenario_src("flashing_rundown.toml");
    let mut sim = loaded(&src);
    let tank = sim.node_id("rundown_tank");
    for _ in 0..30 {
        assert_eq!(sim.tick(), "null");
    }
    assert_eq!(
        outcome_code(&sim.apply_command_json(&valve_json(tank, 0.5))).as_deref(),
        Some("invalid_command")
    );
    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    assert_ne!(sim.snapshot_json(), run_with(&src, &[], 80).snapshot_json());
    assert_eq!(
        loaded_from(&save_of(&sim)).snapshot_json(),
        sim.snapshot_json()
    );

    // The failed tick, on the plant of `a_failed_tick_is_replayed_too`.
    let src = scenario_src("vessel_pressure_control.toml");
    let mut sim = loaded(&src);
    let flare = sim.node_id("flare");
    let breaking = format!(r#"{{"cmd":"set_reservoir_pressure","node":{flare},"pressure":1e300}}"#);
    let mending =
        format!(r#"{{"cmd":"set_reservoir_pressure","node":{flare},"pressure":110000.0}}"#);
    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    assert_eq!(sim.apply_command_json(&breaking), "null");
    assert!(
        outcome_code(&sim.tick()).is_some(),
        "the next tick must fail"
    );
    assert_eq!(sim.apply_command_json(&mending), "null");
    for _ in 0..50 {
        assert_eq!(sim.tick(), "null");
    }
    let mut again = loaded_from(&save_of(&sim));
    assert_eq!(again.snapshot_json(), sim.snapshot_json());

    // The loaded plant's record is the saved one: undo reaches back past the
    // save, through the failed attempt, as it does on the session saved.
    assert_eq!(again.recover(), sim.recover());
    assert_eq!(again.snapshot_json(), sim.snapshot_json());
    assert_eq!(again.recover(), sim.recover());
    assert_eq!(
        again.snapshot_json(),
        run_with(&src, &[], 50).snapshot_json()
    );
}

/// A save made after a rewind holds only what the rewind kept.
#[test]
fn a_save_after_a_rewind_holds_only_what_survived() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let commands = leaky_commands(valve);
    let kept: Vec<(i64, String)> = commands
        .iter()
        .filter(|(at, _)| *at < 150)
        .cloned()
        .collect();

    let mut sim = run_with(&src, &commands, 300);
    assert_eq!(sim.rewind(150), "null");
    let save = save_of(&sim);
    let record = serde_json::from_str::<Value>(&save).unwrap()["record"]
        .as_array()
        .expect("the record is a list")
        .clone();
    assert_eq!(record.len(), kept.len(), "{record:?}");
    let mut again = loaded_from(&save);
    assert_eq!(
        again.snapshot_json(),
        run_with(&src, &kept, 150).snapshot_json()
    );
    for _ in 0..50 {
        assert_eq!(again.tick(), "null");
    }
    assert_eq!(
        again.snapshot_json(),
        run_with(&src, &kept, 200).snapshot_json()
    );
}

/// A command sent after the last tick and saved before the next is in the
/// save: a loaded plant shows it at once and ticks on with it.
#[test]
fn a_save_holds_a_command_sent_since_the_last_tick() {
    let src = scenario_src(LEAKY);
    let mut sim = run_with(&src, &[], 40);
    let valve = sim.node_id("discharge_valve");
    assert_eq!(sim.apply_command_json(&valve_json(valve, 0.2)), "null");
    let mut again = loaded_from(&save_of(&sim));
    assert_eq!(again.snapshot_json(), sim.snapshot_json());
    // The fingerprint is taken with that command in, and so is the replay's.
    assert_eq!(again.load_note(), "");
    for _ in 0..60 {
        assert_eq!(again.tick(), "null");
    }
    let with = run_with(&src, &[(40, valve_json(valve, 0.2))], 100).snapshot_json();
    assert_eq!(again.snapshot_json(), with);
    assert_ne!(with, run_with(&src, &[], 100).snapshot_json());
}

/// The plant file inside the save is the truth, not the file it came from: a
/// save whose source was changed by one number loads as the changed plant —
/// and, its fingerprint being the unchanged plant's, says it came out
/// different.
#[test]
fn a_save_is_its_own_plant_file() {
    let src = scenario_src(LEAKY);
    let altered = src.replacen("initial_level_m = 8.0", "initial_level_m = 7.0", 1);
    assert_ne!(
        altered, src,
        "the fixture's number is no longer in the file"
    );

    let save = save_of(&run_with(&src, &[], 20));
    let mut value: Value = serde_json::from_str(&save).unwrap();
    value["scenario_source"] = Value::String(altered.clone());
    let again = loaded_from(&value.to_string());
    assert_eq!(
        again.snapshot_json(),
        run_with(&altered, &[], 20).snapshot_json()
    );
    assert_ne!(
        again.snapshot_json(),
        run_with(&src, &[], 20).snapshot_json()
    );
    assert!(
        again.load_note().contains("came out different"),
        "{}",
        again.load_note()
    );
}

/// A save whose plant replays to other numbers than it was saved with — what a
/// changed engine does, here a fingerprint changed by hand — still loads, as
/// the plant the replay made, and `load_note` says it came out different and
/// names the engines. Refusing it would lose every save at every physics
/// change. A refused save after it leaves the note; a fresh plant clears it.
#[test]
fn a_save_that_replays_differently_loads_with_a_note() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let sim = run_with(&src, &leaky_commands(valve), 300);
    let mut value: Value = serde_json::from_str(&save_of(&sim)).unwrap();
    value["fingerprint"] = Value::from("fnv1a64:0000000000000000");

    let mut again = loaded_from(&value.to_string());
    assert_eq!(again.snapshot_json(), sim.snapshot_json());
    let note = again.load_note();
    assert!(
        note.contains("came out different") && note.contains(env!("CARGO_PKG_VERSION")),
        "{note}"
    );

    assert_eq!(
        outcome_code(&again.load_save("not json")).as_deref(),
        Some("bad_save")
    );
    assert_eq!(
        again.load_note(),
        note,
        "a refused save keeps the last note"
    );
    assert_eq!(again.load_scenario(&src), "null");
    assert_eq!(again.load_note(), "", "a fresh plant clears the note");
}

/// A save made before saves carried a fingerprint (no `fingerprint` field) is
/// still format 1 and loads as it always did, with nothing to say.
#[test]
fn a_save_without_a_fingerprint_still_loads() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let sim = run_with(&src, &leaky_commands(valve), 300);
    let mut value: Value = serde_json::from_str(&save_of(&sim)).unwrap();
    assert!(value
        .as_object_mut()
        .unwrap()
        .remove("fingerprint")
        .is_some());

    let again = loaded_from(&value.to_string());
    assert_eq!(again.snapshot_json(), sim.snapshot_json());
    assert_eq!(again.load_note(), "");
}

/// Every way a save can be wrong has its own code, and none of them touches the
/// plant that is running. `save_diverged` is what an engine changed between
/// saving and loading looks like, so its message names both engines.
#[test]
fn a_bad_save_is_refused_and_moves_nothing() {
    let src = scenario_src(LEAKY);
    let valve = loaded(&src).node_id("discharge_valve");
    let good: Value =
        serde_json::from_str(&save_of(&run_with(&src, &leaky_commands(valve), 300))).unwrap();
    let edited = |edit: &dyn Fn(&mut Value)| {
        let mut value = good.clone();
        edit(&mut value);
        value.to_string()
    };

    let cases: Vec<(String, &str)> = vec![
        ("not json".to_string(), "bad_save"),
        ("[1, 2]".to_string(), "bad_save"),
        (r#"{"tick": 3}"#.to_string(), "bad_save"),
        (edited(&|v| v["format"] = Value::from("1")), "bad_save"),
        (edited(&|v| v["format"] = Value::from(2)), "save_format"),
        (r#"{"format": 2}"#.to_string(), "save_format"),
        (edited(&|v| v["record"] = Value::from(7)), "bad_save"),
        (
            edited(&|v| v.as_object_mut().unwrap().remove("tick").map(drop).unwrap()),
            "bad_save",
        ),
        // The record out of tick order, and an entry past the save's tick.
        (
            edited(&|v| v["record"].as_array_mut().unwrap().swap(0, 4)),
            "bad_save",
        ),
        (edited(&|v| v["tick"] = Value::from(199)), "bad_save"),
        // An accepted command marked refused: replayed, the engine accepts it.
        (
            edited(&|v| v["record"][0]["accepted"] = Value::Bool(false)),
            "save_diverged",
        ),
        // A failed tick where the tick succeeds.
        (
            edited(&|v| {
                v["record"]
                    .as_array_mut()
                    .unwrap()
                    .insert(1, serde_json::json!({"what": "failed_tick", "tick": 50}))
            }),
            "save_diverged",
        ),
        // A plant file this engine no longer reads.
        (
            edited(&|v| v["scenario_source"] = Value::from("not toml")),
            "save_diverged",
        ),
    ];

    let mut sim = run_with(&scenario_src("tank_pump_valve.toml"), &[], 10);
    let before = sim.snapshot_json();
    for (save, expected) in &cases {
        let answer = sim.load_save(save);
        assert_eq!(
            outcome_code(&answer).as_deref(),
            Some(*expected),
            "{save:.120}"
        );
        assert_eq!(sim.tick_index(), 10, "a refused save moved the plant");
        assert_eq!(
            sim.snapshot_json(),
            before,
            "a refused save moved the plant"
        );
    }

    let diverged = sim.load_save(&cases[10].0);
    let message: Value = serde_json::from_str(&diverged).unwrap();
    let message = message["message"].as_str().unwrap();
    assert!(
        message.contains(env!("CARGO_PKG_VERSION")) && message.contains("tick 0"),
        "a diverged save must name the engine and the tick: {message}"
    );
}

/// The screen's note must be JSON, so the save is one JSON document.
#[test]
fn a_save_note_that_is_not_json_is_refused() {
    let sim = run_with(&scenario_src(LEAKY), &[], 5);
    assert_eq!(
        outcome_code_of_object(&sim.save_json("not json")).as_deref(),
        Some("bad_json")
    );
}

/// **Every shipped plant describes itself** (M87): `describe_json` reads each
/// file in `scenarios/` to its `[meta]` name — the file's own stem — and a
/// one-line description a player can read: present, and not a placeholder
/// left from generating it (M86.5's plants were generated with "PENDING"
/// until their probe ran). A source that is no plant reads as the load's
/// error, not as an empty description.
#[test]
fn every_shipped_plant_describes_itself() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    assert!(files.len() >= 76, "{} plants", files.len());
    for path in files {
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        let src = std::fs::read_to_string(&path).unwrap();
        let read: Value = serde_json::from_str(&refinery_godot_ext::bridge::describe_json(&src))
            .unwrap_or_else(|e| panic!("{stem}: {e}"));
        assert_eq!(read["name"], stem.as_str(), "{stem}: {read}");
        let description = read["description"].as_str().unwrap_or_default();
        assert!(
            description.len() > 20,
            "{stem}: no description to show: {read}"
        );
        assert!(
            !description.contains("PENDING"),
            "{stem}: a placeholder: {description}"
        );
    }
    let refused: Value =
        serde_json::from_str(&refinery_godot_ext::bridge::describe_json("not a plant")).unwrap();
    assert!(refused["code"].is_string(), "{refused}");
    assert!(refused.get("description").is_none(), "{refused}");
}
