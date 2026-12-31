//! What is wrong with the plant right now, as one list (M101, docs/DESIGN.md
//! §101).
//!
//! **Nothing here is new physics and no threshold is invented.** An alarm
//! stands only where the snapshot already says a limit is passed: a trip fired,
//! a relief lifted, a tray past flood. [`standing`] reads those fields, in this
//! one place, so no frontend has to know where to hunt for them. A quantity the
//! plant declares no limit for raises nothing, however bad it looks.
//!
//! An alarm drives nothing: no tick reads one.

use crate::graph::{
    ControlAction, ControlMode, EdgeId, LeakRole, LiquidStop, LoopId, NodeId, NodeKind, PlantGraph,
    TripId, TripState,
};
use crate::snapshot::{
    ColumnOperation, ControlSnapshot, EdgeSnapshot, NodeSnapshot, Snapshot, TripStop,
};
use crate::traits::LevelLimit;
use crate::units::P_ATM;
use serde::{Deserialize, Serialize};

/// How bad an alarm is. A property of its kind, [`AlarmKind::severity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Equipment at the end of its range. The plant still does its job.
    Notice,
    /// Equipment doing less than it is asked to.
    Warning,
    /// Broken, stopped by its protection, or losing material.
    Alarm,
}

/// What an alarm is about: `{"node":3}`, `{"pipe":5}`, `{"loop":1}` or
/// `{"trip":0}`, indexing the snapshot's own lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlarmPoint {
    Node(NodeId),
    Pipe(EdgeId),
    Loop(LoopId),
    Trip(TripId),
}

/// Which limit is passed. How far, and which trays or draws, stays on the field
/// each one names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlarmKind {
    /// A trip has fired and is not reset (`TripSnapshot::state`).
    TripFired,
    /// Equipment the trips stopped and did not hand back
    /// (`NodeSnapshot::trip_stop`).
    NotRestarted,
    /// A fire on a node (`NodeSnapshot::heat_input_w`).
    Fire,
    /// A pipe spraying from a puncture (`EdgeSnapshot::leak_mass_flow`).
    PipeLeaking,
    /// A furnace's tubes have burst (`tubes.state`).
    TubesBurst,
    /// A catalyst bed's wall has failed (`wall.state`).
    WallFailed,
    /// A relief valve passing flow.
    ReliefLifting,
    /// A gas space's spring vent passing flow: a reflux drum's or a tank's,
    /// built to open now and then.
    VentLifting,
    /// A tank spilling over its brim.
    TankOverflowing,
    /// A tank run dry (`NodeSnapshot::running_dry`).
    TankDry,
    /// A running pump whose suction is under the head it requires
    /// (`NodeSnapshot::pump_suction` against its `npsh_required`).
    PumpSuctionShort,
    /// A running pump whose liquid boils at its suction, on a pump that
    /// declares no required head (`NodeSnapshot::cavitation`).
    PumpCavitating,
    /// A running pump drawing vapour (`NodeSnapshot::pump_two_phase`).
    PumpDrawingVapour,
    /// A pump locked on gas, until it is vented (`gas_locked`).
    PumpGasLocked,
    /// A compressor drawing liquid past its limit, still running.
    CompressorDrawingLiquid,
    /// A compressor its liquid protection stopped.
    CompressorLiquidTrip,
    /// A compressor wrecked by liquid.
    CompressorWrecked,
    /// A column its feed's water has flooded, separating nothing
    /// (`NodeSnapshot::column_flooded`).
    ColumnWaterFlooded,
    /// A column that could not run at the reboiler duty it is held at
    /// (`NodeSnapshot::column_reboiler_declined`).
    ReboilerDeclined,
    /// A column with a side draw cut back
    /// (`NodeSnapshot::column_draws_cut_back`).
    DrawCutBack,
    /// Trays flooding (`ColumnOperation::trays_flooding`).
    TraysFlooding,
    /// Trays weeping (`ColumnOperation::trays_weeping`).
    TraysWeeping,
    /// A column's reflux drum or base, dry: its reflux pump or its reboiler
    /// runs short (`HoldupOperation::drum_limit`, `base_limit`).
    DrumDry,
    BaseDry,
    /// The same, full, its excess going to slop.
    DrumFull,
    BaseFull,
    /// The drum full with its drain shut, backing up into the condenser.
    DrumBackedUp,
    /// The drum's or the base's level loop asking for more than its stream can
    /// take (`HoldupOperation::drum_loop_at_max`, `base_loop_at_max`).
    DrumLoopAtMax,
    BaseLoopAtMax,
    /// A column's condenser without its cooling water (`coolant_lost`).
    CoolingLost,
    /// The condenser's cooling water at its boiling point.
    CoolingWaterBoiling,
    /// A column asking more of its condenser than it can condense, its
    /// pressure out of control (`CondenserOperation::at_capacity`). Where a
    /// loop in AUTO holds that pressure, only with the loop at the top of its
    /// range: it stands a hair over its target half of the time.
    ColumnPressureHigh,
    /// A column at its design pressure (`CondenserOperation::at_design`).
    ColumnAtDesignPressure,
    /// A column at its relief's ceiling, the relief unable to vent enough
    /// (`CondenserOperation::at_ceiling`).
    ColumnReliefOverwhelmed,
    /// A column whose pressure is held above the atmosphere's, or its reflux
    /// drum, fallen under it (M102): air is drawn in wherever it leaks. A
    /// column set under the atmosphere is built for it and raises nothing.
    ColumnInVacuum,
    /// A pumparound loop's cooler at capacity (`LoopOperation::at_capacity`).
    PumparoundCoolerAtCapacity,
    /// A pumparound loop short of its set flow (`LoopOperation::short_kg_s`).
    PumparoundShort,
    /// A control loop in AUTO with its actuator at the top of its range, still
    /// asking for more (`ControlSnapshot::output`).
    LoopAtMax,
}

impl AlarmKind {
    pub fn severity(self) -> Severity {
        use AlarmKind::*;
        match self {
            TripFired
            | Fire
            | PipeLeaking
            | TubesBurst
            | WallFailed
            | ReliefLifting
            | TankOverflowing
            | PumpGasLocked
            | CompressorLiquidTrip
            | CompressorWrecked
            | ColumnWaterFlooded
            | DrumFull
            | BaseFull
            | DrumBackedUp
            | CoolingLost
            | ColumnAtDesignPressure
            | ColumnReliefOverwhelmed => Severity::Alarm,
            NotRestarted
            | TankDry
            | PumpSuctionShort
            | PumpCavitating
            | PumpDrawingVapour
            | CompressorDrawingLiquid
            | ReboilerDeclined
            | DrawCutBack
            | TraysFlooding
            | DrumDry
            | BaseDry
            | CoolingWaterBoiling
            | ColumnPressureHigh
            | ColumnInVacuum
            | PumparoundShort => Severity::Warning,
            VentLifting
            | TraysWeeping
            | DrumLoopAtMax
            | BaseLoopAtMax
            | PumparoundCoolerAtCapacity
            | LoopAtMax => Severity::Notice,
        }
    }
}

/// One limit passed, now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub at: AlarmPoint,
    pub kind: AlarmKind,
    pub severity: Severity,
    /// The tick of the first snapshot that showed it, of this stretch: one that
    /// clears and comes back counts from its return. An alarm a command raises
    /// between two ticks carries the tick the plant stood at.
    pub since_tick: u64,
}

/// Every limit `snapshot` says is passed, in the order it was first seen:
/// oldest first, so a fault that spreads reads downwards. Those of one tick
/// stand as the snapshot lists them: nodes, pipes, loops, trips.
///
/// `before` is the list of the last look, whose `since_tick` one still standing
/// keeps. `graph` gives what an edge or a relief valve is there for, which a
/// snapshot does not say.
pub fn standing(graph: &PlantGraph, snapshot: &Snapshot, before: &[Alarm]) -> Vec<Alarm> {
    let mut found = Vec::new();
    for node in &snapshot.nodes {
        node_alarms(graph, snapshot, node, &mut |kind| {
            found.push((AlarmPoint::Node(node.id), kind));
        });
    }
    for edge in &snapshot.edges {
        if edge.leak_mass_flow > 0.0 {
            found.push((AlarmPoint::Pipe(edge.id), AlarmKind::PipeLeaking));
        }
        if let LeakRole::Overflow { owner } = graph.pipe(edge.id).leak {
            if passes(edge) {
                found.push((AlarmPoint::Node(owner), AlarmKind::TankOverflowing));
            }
        }
    }
    for control in &snapshot.controls {
        // A column's pressure loop at its end is the column's own alarm.
        let column = control
            .actuates
            .is_some_and(|id| matches!(graph.node(id).kind, NodeKind::Column { .. }));
        if at_max(control) && !column {
            found.push((AlarmPoint::Loop(control.id), AlarmKind::LoopAtMax));
        }
    }
    for trip in &snapshot.trips {
        if matches!(trip.state, TripState::Tripped { .. }) {
            found.push((AlarmPoint::Trip(trip.id), AlarmKind::TripFired));
        }
    }
    let mut alarms: Vec<Alarm> = found
        .into_iter()
        .map(|(at, kind)| Alarm {
            at,
            kind,
            severity: kind.severity(),
            since_tick: before
                .iter()
                .find(|was| was.at == at && was.kind == kind)
                .map_or(snapshot.tick, |was| was.since_tick),
        })
        .collect();
    // Stable: those of one tick keep the order above.
    alarms.sort_by_key(|alarm| alarm.since_tick);
    alarms
}

fn passes(edge: &EdgeSnapshot) -> bool {
    edge.stream.mass_flow.value() > 0.0
}

fn node_alarms(
    graph: &PlantGraph,
    snapshot: &Snapshot,
    node: &NodeSnapshot,
    raise: &mut impl FnMut(AlarmKind),
) {
    if node.heat_input_w > 0.0 {
        raise(AlarmKind::Fire);
    }
    if matches!(node.trip_stop, Some(TripStop::NotRestarted { .. })) {
        raise(AlarmKind::NotRestarted);
    }
    if node.running_dry {
        raise(AlarmKind::TankDry);
    }
    match &node.kind {
        NodeKind::Furnace { tubes, .. } if tubes.state.is_failed() => raise(AlarmKind::TubesBurst),
        NodeKind::BedReactor { wall, .. } if wall.state.is_failed() => raise(AlarmKind::WallFailed),
        NodeKind::ReliefValve { .. }
            if snapshot
                .edges
                .iter()
                .any(|edge| edge.from == node.id && passes(edge)) =>
        {
            raise(if graph.gas_valve_owner(node.id).is_some() {
                AlarmKind::VentLifting
            } else {
                AlarmKind::ReliefLifting
            });
        }
        NodeKind::Pump { on: true, .. } => {
            if let Some(kind) = pump_alarm(node) {
                raise(kind);
            }
        }
        NodeKind::Compressor {
            liquid: Some(guard),
            ..
        } => match guard.state {
            LiquidStop::Tripped { .. } => raise(AlarmKind::CompressorLiquidTrip),
            LiquidStop::Wrecked { .. } => raise(AlarmKind::CompressorWrecked),
            LiquidStop::Clear if guard.share >= guard.limit => {
                raise(AlarmKind::CompressorDrawingLiquid);
            }
            LiquidStop::Clear => {}
        },
        NodeKind::Column {
            cascade: Some(spec),
            ..
        } if spec
            .holdup
            .as_ref()
            .and_then(|holdup| holdup.condenser.as_ref())
            .is_some_and(|condenser| condenser.coolant_lost) =>
        {
            raise(AlarmKind::CoolingLost);
        }
        _ => {}
    }
    if node.column_flooded.is_some() {
        raise(AlarmKind::ColumnWaterFlooded);
    }
    if node.column_reboiler_declined.is_some() {
        raise(AlarmKind::ReboilerDeclined);
    }
    if !node.column_draws_cut_back.is_empty() {
        raise(AlarmKind::DrawCutBack);
    }
    if let Some(ran) = &node.column_operation {
        let held = snapshot
            .controls
            .iter()
            .any(|c| c.actuates == Some(node.id) && c.mode == ControlMode::Auto && !at_max(c));
        column_alarms(ran, held, raise);
    }
}

/// The worst thing wrong at a running pump's suction: one cause, one alarm.
fn pump_alarm(node: &NodeSnapshot) -> Option<AlarmKind> {
    let NodeKind::Pump {
        gas_locked,
        suction,
        ..
    } = &node.kind
    else {
        return None;
    };
    if *gas_locked {
        return Some(AlarmKind::PumpGasLocked);
    }
    if node.pump_two_phase.is_some() {
        return Some(AlarmKind::PumpDrawingVapour);
    }
    match (suction, &node.pump_suction) {
        (Some(needs), Some(has)) => (has.npsh_available_m < needs.npsh_required.value())
            .then_some(AlarmKind::PumpSuctionShort),
        // Its reading comes with the second tick (`NodeSnapshot::pump_suction`).
        (Some(_), None) => None,
        (None, _) => node
            .cavitation
            .is_some_and(|suction| suction.cavitating)
            .then_some(AlarmKind::PumpCavitating),
    }
}

/// `held`: a loop has the column's pressure, with condenser to spare.
fn column_alarms(ran: &ColumnOperation, held: bool, raise: &mut impl FnMut(AlarmKind)) {
    if !ran.trays_flooding.is_empty() {
        raise(AlarmKind::TraysFlooding);
    }
    if !ran.trays_weeping.is_empty() {
        raise(AlarmKind::TraysWeeping);
    }
    if ran.loops.iter().any(|run| run.at_capacity) {
        raise(AlarmKind::PumparoundCoolerAtCapacity);
    }
    if ran.loops.iter().any(|run| run.short_kg_s > 0.0) {
        raise(AlarmKind::PumparoundShort);
    }
    let Some(holdup) = &ran.holdup else {
        return;
    };
    match holdup.drum_limit {
        LevelLimit::Normal => {}
        LevelLimit::Dry => raise(AlarmKind::DrumDry),
        LevelLimit::Full => raise(AlarmKind::DrumFull),
        LevelLimit::BackedUp => raise(AlarmKind::DrumBackedUp),
    }
    match holdup.base_limit {
        LevelLimit::Normal => {}
        LevelLimit::Dry => raise(AlarmKind::BaseDry),
        // Only a drum backs up into anything.
        LevelLimit::Full | LevelLimit::BackedUp => raise(AlarmKind::BaseFull),
    }
    if holdup.drum_loop_at_max {
        raise(AlarmKind::DrumLoopAtMax);
    }
    if holdup.base_loop_at_max {
        raise(AlarmKind::BaseLoopAtMax);
    }
    let Some(condenser) = &holdup.condenser else {
        return;
    };
    if condenser.water.is_some_and(|water| water.boiling) {
        raise(AlarmKind::CoolingWaterBoiling);
    }
    // One pressure, one alarm: the worst it has come to.
    if condenser.at_ceiling {
        raise(AlarmKind::ColumnReliefOverwhelmed);
    } else if condenser.at_design {
        raise(AlarmKind::ColumnAtDesignPressure);
    } else if condenser.at_capacity && !held {
        raise(AlarmKind::ColumnPressureHigh);
    }
    // The drum's is the lowest pressure of a column with an overhead line.
    let lowest = condenser
        .overhead
        .map_or(condenser.pressure_pa, |line| line.drum_pressure_pa);
    if lowest < P_ATM.value() && condenser.set_pressure_pa >= P_ATM.value() {
        raise(AlarmKind::ColumnInVacuum);
    }
}

/// The output [-] from which a loop's actuator counts as at its top. A PI loop
/// on its stop steps off it every other tick (docs/DEFERRED.md C50), measured
/// 0.997 at the lowest, and a list that blinked with it would say nothing.
const TOP_OF_RANGE: f64 = 0.99;

/// Whether a loop asks more than its actuator's whole range gives. The other
/// stop is left out: a vent or a relief-like loop stands shut on a calm day.
fn at_max(control: &ControlSnapshot) -> bool {
    let Some(measured) = control.measurement else {
        return false;
    };
    let over = measured.magnitude() - control.setpoint.magnitude();
    let asks_more = match control.action {
        ControlAction::Direct => over > 0.0,
        ControlAction::Reverse => over < 0.0,
    };
    control.mode == ControlMode::Auto && control.output >= TOP_OF_RANGE && asks_more
}
