//! Frontend contract: `Command` in, `Snapshot` out. Both plain serde data.
//! Frontends never touch engine internals.

use crate::components::Composition;
use crate::graph::{
    ControlAction, ControlMode, ControlledValue, EdgeId, LoopId, MeasurementPoint, NodeId,
    NodeKind, TankState, TripDirection, TripId, TripReset, TripState,
};
use crate::stream::Stream;
use crate::traits::{LevelLimit, SlopVessel, SolveDiagnostics};
use crate::units::{Kelvin, KgPerSec, Pascal, Seconds, SquareMeter, Watt};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    SetValveOpening {
        node: NodeId,
        opening: f64,
    },
    SetPumpOn {
        node: NodeId,
        on: bool,
    },
    /// Damage: puncture a pipe. Engine adds/updates a leak path to Atmosphere.
    PuncturePipe {
        edge: EdgeId,
        area: SquareMeter,
    },
    /// Damage: external heat on a node (fire). 0 to extinguish.
    ///
    /// Distinct from `SetFurnaceDuty`/`SetCoolerDuty`: this is heat the plant
    /// did not ask for, and it stacks on top of a unit's duty rather than
    /// replacing it — so a fire adds to a furnace and fights a cooler.
    SetHeatInput {
        node: NodeId,
        power: Watt,
    },
    /// Operating setpoint of a fired heater [W released by its burners]: a firing
    /// rate, of which the coil absorbs the share its flame allows and the rest
    /// leaves up the stack (M36, docs/DESIGN.md §40). Must be >= 0; 0 shuts it
    /// down.
    SetFurnaceDuty {
        node: NodeId,
        duty: Watt,
    },
    /// Operating setpoint of a cooler [W REMOVED from the process fluid].
    /// Must be >= 0; 0 shuts it down.
    ///
    /// Separate from `SetFurnaceDuty` rather than one signed `SetDuty`, because
    /// the same positive number would mean opposite things depending on the
    /// node's kind — unreadable at the call site. See `NodeKind::Cooler`.
    SetCoolerDuty {
        node: NodeId,
        duty: Watt,
    },
    /// A water cooler's cooling-water flow [kg/s] (M62.4b, docs/DESIGN.md
    /// §67.13): its duty is a result of the flow, so this is its handle, where
    /// a duty cooler's is `SetCoolerDuty`. Finite and `>= 0`. Also a column's
    /// condenser's (M89.2, §86.2), where it declares a water flow
    /// (`water_flow_kg_per_s`) and its pressure is not held; its consequence
    /// is `holdup.condenser.water_flow` on the column's `kind`.
    SetCoolingWaterFlow {
        node: NodeId,
        flow: KgPerSec,
    },
    /// A cooling water's inlet temperature [K] (M89.2, docs/DESIGN.md
    /// §86.2): summer or winter water. On a water cooler (its
    /// `water_inlet`) or a column's condenser declared as a limit (its
    /// `coolant`), whose pressure is not held. Liquid water: in (0, 100) °C.
    SetCoolingWaterInlet {
        node: NodeId,
        temperature: Kelvin,
    },
    /// Put one control loop in `Auto` (it drives its actuator) or `Manual` (a
    /// human does). See [`crate::graph::ControlMode`].
    ///
    /// **MANUAL→AUTO is not just a flag flip**: the loop's algorithm is seeded
    /// from the position the actuator is actually at, so a loop taking over from
    /// a human does not step the valve (§10 fork 4). That is the same
    /// back-calculation the anti-windup clamp performs, and a controller with no
    /// memory implements it as an explicit no-op — a proportional loop therefore
    /// DOES step the valve on transfer, to whatever `K·e` says, which is the
    /// controller being what it is rather than a defect.
    SetControllerMode {
        loop_id: LoopId,
        mode: ControlMode,
    },
    /// Move one loop's target.
    ///
    /// The value carries its own unit, so a setpoint in the wrong variable is
    /// not something this command can express — the reason
    /// [`ControlledValue`] is a tagged enum rather than a bare `f64` (§10 fork
    /// 4). Range- and finiteness-checked like every other command argument: a
    /// level setpoint must be finite and within the tank's own height, since a
    /// target the plant cannot reach is a loop pinned at saturation forever.
    ///
    /// **A cascade SECONDARY's setpoint is its primary's actuator** (M25,
    /// docs/DESIGN.md §29 fork 4), so it takes a valve's two guards: refused while
    /// the primary is in AUTO (the write would be overwritten at the top of the
    /// next tick), and refused outside the primary's declared range in either mode
    /// (the primary's faceplate would read a position it could never produce). A
    /// human moves a secondary's target by putting its primary in MANUAL.
    SetSetpoint {
        loop_id: LoopId,
        value: ControlledValue,
    },
    /// Replace a furnace's burst tubes (M37, docs/DESIGN.md §42): re-arms the
    /// burn-out, so the tubes can fail again.
    ///
    /// **It mends nothing else**, like `ResetTrip`: the hole is patched by
    /// `PuncturePipe` at area zero on the furnace's outlet pipe, FIRST, and that
    /// is what puts the fire out. Refused on a node that is not a furnace, on
    /// tubes that have not failed, while the hole is still open, and while the
    /// coil is still at or past its failure limit (read fresh at the command):
    /// new tubes there would burst on the next tick.
    ReplaceTubes {
        node: NodeId,
    },
    /// Repair a catalyst bed's failed wall (M58, docs/DESIGN.md §63.4):
    /// re-arms it, so the bed may fail again. `ReplaceTubes`' twin.
    ///
    /// **It mends nothing else**: the hole is patched by `PuncturePipe` at area
    /// zero on the bed's outlet pipe, FIRST, and that is what puts the fire
    /// out. Refused on a node that is not a bed, on a wall that has not failed,
    /// while the hole is still open, and while the bed is still at or past the
    /// wall's limit (read fresh at the command): a wall repaired there would
    /// fail on the next tick.
    RepairBedWall {
        node: NodeId,
    },
    /// Vent a gas-locked pump (M54, docs/DESIGN.md §59.2): clears the lock, so
    /// the pump makes its head again once it is started. It starts nothing.
    /// Refused on a node that is not a pump, on a pump that is not gas-locked
    /// (nothing to vent), and on one still running (stop it first): venting is
    /// what a person does to a stopped pump.
    VentPump {
        node: NodeId,
    },
    /// Start or stop a compressor (M92.4b, docs/DESIGN.md §89.8). A start is
    /// also the reset of its liquid trip: with liquid still in its suction it
    /// runs one tick and trips again. A start is refused on a wrecked one.
    SetCompressorOn {
        node: NodeId,
        on: bool,
    },
    /// Put a compressor's liquid protection on (liquid trips it) or bypass it
    /// (it runs on and liquid damages it) (M92.4b, docs/DESIGN.md §89.8).
    /// Starts and stops nothing. Refused on a compressor no liquid can reach.
    SetLiquidProtection {
        node: NodeId,
        on: bool,
    },
    /// Repair a compressor liquid has damaged (M92.4b, docs/DESIGN.md §89.8):
    /// its whole head comes back once it is started. It starts nothing.
    /// Refused on a sound one and on one still running.
    RepairCompressor {
        node: NodeId,
    },
    /// Re-arm one latched trip (M22, docs/DESIGN.md §26 fork 4).
    ///
    /// **By default it restarts nothing** (`TripReset::Manual`, the real-plant
    /// rule). The pump stays stopped and the valve stays where the trip put it;
    /// the reset only lifts the refusals that held them, so a human can then
    /// restart the equipment by hand. "The trip cleared" and "the plant
    /// restarted" stay two events a player can see. A trip declared
    /// `manual_restart` or `auto` (M40, docs/DESIGN.md §45) hands its equipment
    /// back at the command, if no other latched trip holds it and every trip
    /// that held it allows that.
    ///
    /// Refused while the trip's condition still holds — measured FRESH at the
    /// command, since the state standing now is what the next tick will
    /// measure — on a trip that is not tripped, and on an id naming no trip.
    ResetTrip {
        trip_id: TripId,
    },
    /// Fire one armed trip by hand: the emergency-stop button (M38,
    /// docs/DESIGN.md §43).
    ///
    /// **It does exactly what the trip does when its measurement fires it**,
    /// and does it at the command rather than at the next tick: the trip
    /// latches, every action's equipment goes to its safe state, the loops on
    /// that equipment go to MANUAL, and every writer that would move it is
    /// refused from here on. The state records `by_hand: true` and, as its
    /// tick, the next one — the first to run in the safe state.
    ///
    /// Cleared by `ResetTrip` like any latched trip, under the same rule: a
    /// press on a healthy plant can be reset at once, one on a plant already
    /// past its limit cannot. **One exception**: a trip on a flow or a
    /// furnace's outlet pressed before the first tick has no reading yet, and
    /// its reset is refused until a tick has run. Refused on a trip that is
    /// already tripped, and on an id naming no trip.
    ManualTrip {
        trip_id: TripId,
    },
    /// Move a reservoir's pinned pressure [Pa]: a supply's (`Source`) or a
    /// destination's (`Sink`) (M52, docs/DESIGN.md §57). Takes hold on the next
    /// tick's solve, which reads the pinned pressures fresh; the hydraulics are
    /// quasi-steady, so the plant lands on its new working point there.
    ///
    /// Must be finite and > 0. On a supply it is also refused where its liquid
    /// would boil at the new pressure (see [`Command::SetSourceTemperature`]).
    /// A destination is not asked: its fluid matters only to a back-feed, and a
    /// shipped destination already stands below its liquid's bubble pressure.
    /// Also a closed tank's gas blanket (M98.2, docs/DESIGN.md §98): at least
    /// the atmosphere's pressure, which is the blanket lost. Refused on every
    /// other node — an open tank's bottom pressure is its level, which no
    /// command sets (that would create or destroy liquid), and the atmosphere is
    /// the atmosphere.
    SetReservoirPressure {
        node: NodeId,
        pressure: Pascal,
    },
    /// Move a supply's temperature [K]: the fluid it feeds from the next tick on
    /// (M52, docs/DESIGN.md §57). Holdups downstream warm or cool through their
    /// own inventories; zero-volume nodes follow on the tick.
    ///
    /// Must be finite and > 0, and refused where the supply's liquid would boil
    /// at its own pressure — its bubble pressure at the new temperature above the
    /// supply's pressure. The engine carries a supply as one phase, so a boiling
    /// one would be carried as liquid that is partly vapour (ledger row B46; the
    /// loader refuses the same file). Not asked where the plant's thermo model has
    /// no bubble pressure: it cannot tell.
    ///
    /// Supplies only: a destination's temperature is the fluid it returns if the
    /// plant drives flow backwards into it, not an operating condition.
    SetSourceTemperature {
        node: NodeId,
        temperature: Kelvin,
    },
    /// Move a supply's composition — mass fractions over the slate — the fluid
    /// it feeds from the next tick on (M65.3, docs/DESIGN.md §70.3): a crude
    /// whose water rises and falls, say. Holdups downstream mix it in through
    /// their own inventories.
    ///
    /// One fraction per slate member, each finite and >= 0, summing to one
    /// within 1e-9 (the wire carries the fractions as given; the engine holds
    /// them to `Composition`'s invariant). Refused where the supply's phase
    /// would change — its composition votes on its part of the plant's phase,
    /// which the loader fixed (docs/DESIGN.md §3a) — and, as
    /// [`Command::SetSourceTemperature`] is, where its liquid would boil at its
    /// own pressure on a plant that cannot carry a boiling supply.
    ///
    /// Supplies only: a destination's composition is the fluid it returns if
    /// the plant drives flow backwards into it, not an operating condition.
    SetSourceComposition {
        node: NodeId,
        composition: Composition,
    },
    /// Set a cascade column's declared molar reflux ratio `R = L/D` [-] (M60,
    /// docs/DESIGN.md §65.3) — the control-room handle §5 fork 3 names; never a
    /// product rate. Finite and >= 0; refused on a column with no cascade (the
    /// cut-point splitter has no reflux) and on every other node. Its
    /// consequence is the declared ratio on the column's `kind`; a heat-balance
    /// column may RUN above it (`NodeSnapshot::column_operation`).
    SetRefluxRatio {
        node: NodeId,
        reflux_ratio: f64,
    },
    /// Set one pumparound's duty [W] on a heat-balance cascade column (M60,
    /// docs/DESIGN.md §65.4): `pumparound` indexes the column's
    /// `cascade.pumparounds` as its `kind` lists them. Finite and >= 0 (heat
    /// removed). Its consequence is the duty on the column's `kind`.
    SetPumparoundDuty {
        node: NodeId,
        pumparound: u32,
        duty: Watt,
    },
    /// A pumparound loop's circulation [kg/s] (M72.2, docs/DESIGN.md §77.3):
    /// finite and >= 0, zero a loop that is not running. `pumparound_loop`
    /// indexes the column's `loops` in the order the file lists them. Its
    /// consequence is the loop's flow on `ColumnOperation::loops` and on every
    /// pipe of its line. Refused on a node that is not a column with loops, and
    /// for a loop it does not have.
    SetLoopFlow {
        node: NodeId,
        pumparound_loop: u32,
        flow: KgPerSec,
    },
    /// The temperature a pumparound loop's cooler returns it at [K] (M72.2,
    /// docs/DESIGN.md §77.3): finite and above absolute zero. Its consequence
    /// is the loop's return temperature and duty on `ColumnOperation::loops`
    /// — the return warmer than asked where the cooler is at its capacity.
    SetLoopReturnTemperature {
        node: NodeId,
        pumparound_loop: u32,
        temperature: Kelvin,
    },
    /// Hold a heat-balance cascade column's reboiler at `duty` [W], or free it
    /// with `None` (M66, docs/DESIGN.md §71.1) — the file's `reboiler_duty_mw`,
    /// from the next tick on. Held, the bottom stage's energy balance is an
    /// equation and the reflux ratio the result (M64, §69); freed, the reboiler
    /// closes the column's balance at the declared reflux, as it always has.
    /// Finite and >= 0 (heat added; 0 is a column stripped by steam alone).
    /// Refused off a cascade column and under any separation model but
    /// `heat_balance`; a refusal leaves the column as it was. Its consequence
    /// is `cascade.reboiler_duty` on the column's `kind`.
    SetReboilerDuty {
        node: NodeId,
        duty: Option<Watt>,
    },
    /// Put a column that holds liquid on total reflux, or take it off (M74.6,
    /// docs/DESIGN.md §79.17; Kister, *Distillation Operation*, §12.8): from
    /// the next tick on, the distillate and the side draws shut and all the
    /// drum's level loop asks goes back as reflux; the bottoms stays on the
    /// base's level and the feed is left to the operator — held too long on
    /// its full feed, the column fills and floods. Off, the products open
    /// again on their loops. Refused off a heat-balance column that holds
    /// liquid, and — to put it on — on a column without its steel (a total
    /// reflux without it is refused at full reboiler, §79.15). Its consequence
    /// is `holdup.total_reflux` on the column's `kind` and on its
    /// `column_operation`.
    SetTotalReflux {
        node: NodeId,
        on: bool,
    },
    /// Open or shut a column's reflux-drum drain to slop (M75.2,
    /// docs/DESIGN.md §80.3): from the next tick on, shut, a drum past full
    /// holds its excess, which backs up into the condenser and floods its
    /// tubes — the condenser condensing less, the column's pressure rising;
    /// open, the excess drains to slop within the tick (§79.18), all a shut
    /// drain held at once. Open by default. Refused off a heat-balance
    /// column that holds liquid, and — to shut it — on a column whose
    /// condenser is not a limit (`condenser_limit`), which has no tubes for
    /// its back-up to flood. The drum's drain only: a base past full goes to
    /// slop either way. Its consequence is `holdup.slop_drain_shut` on the
    /// column's `kind` and `holdup.drain_shut` on its `column_operation`.
    SetSlopDrain {
        node: NodeId,
        open: bool,
    },
    /// Cut a column's condenser cooling water, or restore it (M75.4,
    /// docs/DESIGN.md §80.7; Kister, *Distillation Operation*, §9.3 — loss
    /// of coolant, the case that usually sets a column's relief load): from
    /// the next tick on, cut (`on: false`), the condenser condenses nothing
    /// and the column's pressure rises to its relief; restored, it condenses
    /// as it did, its `UA` and coolant unchanged. Refused off a heat-balance
    /// column that holds liquid, and on one whose condenser is not a limit
    /// (`condenser_limit`), which condenses all it is sent whatever cools
    /// it. Its consequence is `holdup.condenser.coolant_lost` on the
    /// column's `kind`.
    SetCondenserCooling {
        node: NodeId,
        on: bool,
    },
    /// Put a column's condenser's free share by hand (M89.1, docs/DESIGN.md
    /// §86.1): the share of its tubes free to condense, in [0, 1], the rest
    /// flooded — what its pressure loop moves in AUTO. Refused while that
    /// loop is in AUTO (the write would be overwritten at the top of the next
    /// tick), and on a column with no pressure loop built: its condenser's
    /// tubes are all free, held so by nothing a hand could move.
    SetCondenserFreeShare {
        node: NodeId,
        share: f64,
    },
}

/// A held reboiler duty a column declined (M66.2, docs/DESIGN.md §71.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReboilerDeclined {
    /// The duty the column was asked to hold [W].
    pub asked_w: f64,
    /// Why it could not run there: the column's own refusal at that duty.
    pub reason: String,
}

/// A side draw a column cut back (M67.1, docs/DESIGN.md §72.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawCutBack {
    /// The draw, an index into the column's draws (`NodeKind::Column::draws`).
    pub draw: usize,
    /// The share of its declared rate it ran at [-], at most one: near zero
    /// is a draw that stopped.
    pub of_declared: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeSnapshot {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
    pub pressure_pa: f64,
    /// Resolved node temperature [K] — a tank's own state, a reservoir's fixed
    /// value, or a zero-volume node's mixed inflow temperature. NaN before the
    /// first tick, like `pressure_pa`.
    pub temperature_k: f64,
    /// External heat forced onto this node [W] — the damage model's fire, set
    /// by [`Command::SetHeatInput`] and by nothing else.
    ///
    /// **This is `node.heat_input`, deliberately NOT `energy::heat_load()`.**
    /// That function returns the fire PLUS the node's own unit term — a
    /// furnace's duty, a cooler's negative duty, a tank's ambient exchange —
    /// and reporting the sum here would show every furnace in every scenario
    /// as being on fire. A furnace doing its job and a furnace with a fire on
    /// it are different states, and this field is the one that tells them
    /// apart. The operating setpoints stay where they already are, on `kind`.
    ///
    /// Real from load, not NaN before the first tick: it is a *stored*
    /// quantity, like a tank's temperature, not a *solved* one.
    pub heat_input_w: f64,
    /// A column's condenser and reboiler heat duties [W], when its separation
    /// fidelity computes them (M7.4b).
    ///
    /// **Absent, not zero, wherever there is nothing to report** — on every node
    /// that is not a column, on a column before its first tick, and on a
    /// cut-point column, whose fidelity has no such equipment at all
    /// (`traits::Separation::condenser_duty`). Reporting `0.0` there would be a
    /// number no model produced, and `Command::SetHeatInput`'s own lesson runs
    /// the other way round: a field nothing reports is an oversight, a field
    /// reporting what nothing computed is worse.
    ///
    /// `skip_serializing_if` is what keeps the twelve existing scenarios
    /// byte-identical — the same move `ColumnDraw`'s M7.3 fields made, and the
    /// reason this is an added field rather than a widened one.
    ///
    /// An emergent DIAGNOSTIC: nothing in the forward solve is driven by it. It
    /// is here because a game reads fuel off a reboiler and cooling water off a
    /// condenser, and because a plant-level energy balance at a cascade column
    /// does not close without it — the draws leave at differing tray
    /// temperatures, so the difference of these two IS the column's net external
    /// heat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_duty: Option<ColumnDuty>,
    /// How a heat-balance cascade column ran this tick (M60, docs/DESIGN.md
    /// §65): the share of its feed that flashed to vapour, and the reflux
    /// ratio it ran at. **Absent** wherever the fidelity does not answer —
    /// every node that is not a column, a column before its first tick, the
    /// cut-point splitter and the `"cascade"` model — `column_duty`'s shape,
    /// and what keeps every plant that predates it byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_operation: Option<ColumnOperation>,
    /// A heat-balance column flooded with water this tick (M63.4,
    /// docs/DESIGN.md §68.4): its feed, at least 15 % water, could not be
    /// separated, so it passed straight through — its water out by the water
    /// draw, its oil to the bottoms. The text is the refusal the column's solve
    /// gave, kept so a pass-through never hides a cause that is not the water.
    /// **Absent** while the column fractionates, and on every other node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_flooded: Option<String>,
    /// A heat-balance column that declined its held reboiler duty this tick
    /// (M66.2, docs/DESIGN.md §71.2): it could not run at the duty asked for
    /// and ran at the duty it ran at last — `column_duty.reboiler_w`. The duty
    /// asked for and the column's own reason. **Absent** while the column runs
    /// at the duty it holds, and on every other node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_reboiler_declined: Option<ReboilerDeclined>,
    /// The side draws a heat-balance column cut back this tick (M67.1,
    /// docs/DESIGN.md §72.1): each draw's tray could not supply its declared
    /// share, so it took what leaves the tray its minimum liquid. **Absent**
    /// while every draw runs at its declared share, and on every other node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub column_draws_cut_back: Vec<DrawCutBack>,
    /// Whether the liquid at this node is boiling, and the bubble pressure the
    /// verdict was made against (M11, docs/DESIGN.md §13).
    ///
    /// **`None` means "there is no criterion at this node", never "healthy".**
    /// Three different things produce it, and a frontend must render all three
    /// as *unknown*: the node is not on the hydraulic flow path (a holdup below
    /// its bubble point is a two-phase inventory, which is a different and
    /// deferred problem); its fluid is a gas, which cannot cavitate because it
    /// is already vapour; or the plant's `ThermoModel` has no vapour–liquid
    /// equilibrium, which is fourteen of the fifteen shipped plants.
    ///
    /// That is `column_duty`'s shape and `column_duty`'s argument. Reporting
    /// `cavitating: false` where nothing was computed would be
    /// [`NodeSnapshot::heat_input_w`]'s lesson pointed the other way — not a
    /// field nothing reports, but a field reporting what nothing computed, and
    /// here it would be a clean bill of health issued by a model that has no
    /// opinion.
    ///
    /// Also `None` before the first tick, where there is no solved pressure to
    /// compare and no resolved temperature to evaluate at. `pressure_pa` reports
    /// NaN there; this reports absence, because a NaN bubble pressure is a
    /// number the model never produced and rule 5 forbids handing one out.
    ///
    /// `skip_serializing_if` is what keeps every plant that cannot answer
    /// byte-identical, the move `column_duty` and `ColumnDraw`'s M7.3 fields
    /// both made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cavitation: Option<CavitationSnapshot>,
    /// What cavitation is costing this pump (M50, docs/DESIGN.md §55): its net
    /// positive suction head available and the share of its curve's head it
    /// delivers.
    ///
    /// **It can disagree with `cavitation`, and should.** `cavitation` compares
    /// the BULK suction pressure with the bubble pressure; a pump loses head
    /// before that, because the liquid accelerating into the impeller eye drops
    /// below its bulk pressure — which is what `NPSH3` measures. So a pump can
    /// read `cavitating: false` here and deliver a quarter of its head.
    ///
    /// **Absent** on every pump that declares no `npsh_required_m`, on every node
    /// that is not a pump, and on the first tick, whose solve has no bubble
    /// pressure from a previous tick to read — the pump then delivers its whole
    /// curve. Skipped when absent, so every plant without the key publishes the
    /// bytes it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pump_suction: Option<PumpSuctionSnapshot>,
    /// What the vapour at its inlet is costing this pump (M54, docs/DESIGN.md
    /// §59): the vapour's share of the inlet's volume, the share of its head
    /// RELAP5's multiplier takes, and the pressure it still makes.
    ///
    /// **Absent** on every node that is not a running pump whose inlet carries
    /// vapour — so on every plant without a line flash, and skipped then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pump_two_phase: Option<PumpTwoPhaseSnapshot>,
    /// This tank ran dry in the last tick's solve: the network drew more than it
    /// held, so the solve took everything left as the tank's supply and from then
    /// on the tank passes its feed straight through (M24, docs/DESIGN.md §28).
    /// M27 added it, reversing §28 fork 6's "no flag" (DEFERRED row B37).
    ///
    /// **The solve's own verdict (`HydraulicSolution::starved`), not "mass is
    /// zero".** The two differ in both directions. On the tick a tank dries it
    /// still held inventory when the tick began. And an empty tank nothing draws
    /// on is empty, not running dry, and is not flagged. Mass alone was the
    /// reading §28 fork 6 left a frontend, and on a plant whose thermo cannot
    /// flag the pump beside the tank as cavitating it was the only one.
    ///
    /// **Absent means the last solve did not starve this node**, which covers
    /// every node that is not a tank and every tick before the first, when there
    /// has been no solve. Unlike `cavitation`'s absence this is not "unknown": a
    /// tank runs dry only inside a solve, so before one there is nothing to
    /// report. Skipped when false, which keeps every tick of every plant that
    /// never runs dry byte-identical.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub running_dry: bool,
    /// The height [m] of the free-water layer at this tank's bottom (M62.3,
    /// docs/DESIGN.md §67.3): `m_w/(ρ_w·A)`, under the oil, inside the tank's
    /// whole level (which is both layers' volumes over its area). Zero while
    /// the tank holds no water.
    ///
    /// **Absent** on every node that is not a tank and on every plant whose
    /// slate declares no `free_water` member — skipped then, so those plants
    /// publish the bytes they did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water_level_m: Option<f64>,
    /// The liquid's level [m] in a separator, a closed drum of gas and liquid
    /// (M92.3a, docs/DESIGN.md §89.5). Its pressure is `pressure_pa`, its two
    /// phases the `contents` of its `kind`. **Absent** on every other node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separator_level_m: Option<f64>,
    /// A furnace's stack loss [W] over the last tick: the share of its duty
    /// that went up the flue rather than into its coil (M36, docs/DESIGN.md
    /// §40). `duty − flue_loss_w` is what the coil absorbed, so a frontend reads
    /// the heater's efficiency off it.
    ///
    /// **Absent, not zero, wherever there is nothing to report**: on every node
    /// that is not a furnace, and on a furnace before its first tick, when no
    /// sweep has computed one — `column_duty`'s shape and its argument. An
    /// unlit furnace reports `0.0`, which IS computed: nothing fired, nothing
    /// lost. Skipped when absent, which keeps every plant with no furnace
    /// byte-identical.
    ///
    /// A DIAGNOSTIC: nothing in the forward solve reads it. It is here because
    /// a plant's energy books, kept from published state, do not close without
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flue_loss_w: Option<f64>,
    /// A water cooler's last tick (M62.4b, docs/DESIGN.md §67.13): the heat its
    /// cooling water took and the water's outlet. Absent on every other node,
    /// and on a water cooler nothing flowed through. A DIAGNOSTIC the plant's
    /// energy books need beside the streams, as a furnace's flue loss is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water_cooler: Option<WaterCoolerSnapshot>,
    /// A furnace's burn-out fire [W] over the last tick (M37, docs/DESIGN.md
    /// §42): what leaked out of its burst tubes, times the fluid's heating
    /// value, burning in its firebox as extra fuel. `0.0` on intact tubes and on
    /// a patched hole — computed, so reported. Whether the tubes HAVE failed is
    /// on `kind` (`tubes.state`).
    ///
    /// **Absent, not zero, wherever there is nothing to report**, exactly as
    /// `flue_loss_w`: every node that is not a furnace, and a furnace before its
    /// first tick. Skipped when absent, which keeps every plant with no furnace
    /// byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tube_fire_w: Option<f64>,
    /// The heat a catalyst bed's reaction released into it over the last tick
    /// [W] (M57.1, docs/DESIGN.md §62.1): `−ṁ·Δh_rxn`, positive when the
    /// reaction heats the bed, negative when it absorbs. The bed's temperature
    /// itself is on `kind` (`bed.temperature`).
    ///
    /// **Absent, not zero, wherever there is nothing to report**, exactly as
    /// `flue_loss_w`: every node that is not a bed, and a bed before its first
    /// tick. A bed with no flow reports `0.0`, which IS computed. Skipped when
    /// absent, which keeps every plant with no bed byte-identical.
    ///
    /// A DIAGNOSTIC, published because a plant's energy books do not close
    /// without it: the sensible datum does not track chemistry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction_heat_w: Option<f64>,
    /// The residence time a catalyst bed's chemistry ran over in the last tick
    /// [s] (M57.1, docs/DESIGN.md §62.2): `τ = V·ρ_feed/ṁ`, which follows the
    /// flow. Absent on every node that is not a bed, before the first tick,
    /// and at zero flow, where `τ` is infinite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residence_time_s: Option<f64>,
    /// The fire a catalyst bed's failed wall feeds [W] over the last tick
    /// (M58, docs/DESIGN.md §63.3): what leaked out of its hole, times the
    /// heating value, burning outside the vessel — all of it; the share that
    /// heated the bed is `wall.fire_share` of it, on `kind`. `0.0` on an intact
    /// wall and on a patched hole — computed, so reported. Whether the wall HAS
    /// failed is on `kind` (`wall.state`).
    ///
    /// **Absent, not zero, wherever there is nothing to report**, exactly as
    /// `reaction_heat_w`: every node that is not a bed, and a bed before its
    /// first tick. Skipped when absent, which keeps every plant with no bed
    /// byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_fire_w: Option<f64>,
    /// The factor a catalyst bed's every rate ran at over the last tick
    /// (dimensionless; M59.1, docs/DESIGN.md §64.1): `(p/p_ref)^n`, `p` its
    /// hydrogen pass's pressure. 1 at the design pressure, 0 with no hydrogen.
    /// The pass's pressure itself is the pass node's `pressure_pa`. On a bed
    /// on a line of gas and liquid (M92.2c, §89.4), `p` is the hydrogen's
    /// partial pressure, `hydrogen_partial_pressure_pa`.
    ///
    /// **Absent on every bed with neither a hydrogen pass nor hydrogen in its
    /// stream's declared kinetics**, on every node that is
    /// not a bed, and before the first tick. Skipped when absent, which keeps
    /// every plant without hydrogen byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogen_factor: Option<f64>,
    /// The heat a catalyst bed's hydrogen carried INTO it over the last tick
    /// [W] (M59.1, docs/DESIGN.md §64.2): `H_in,H2 − H_out,H2`, negative while
    /// the hydrogen cools the bed. Absent exactly where `hydrogen_factor` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogen_heat_w: Option<f64>,
    /// The hydrogen a catalyst bed's reaction consumed from its pass over the
    /// last tick [kg/s] (M59.2, docs/DESIGN.md §64.11): the pass's net inflow,
    /// what the gas side lost. The BOOKED figure — a loop's mass closes on it.
    ///
    /// **Absent on every bed whose pass declares no consumption**, and wherever
    /// `hydrogen_factor` is absent. Skipped when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogen_consumed_kg_s: Option<f64>,
    /// The sensible enthalpy that consumed hydrogen took off the books [W]: it
    /// is consumed at the bed's outlet temperature. A loop's energy closes on
    /// it beside `reaction_heat_w`. Absent exactly where
    /// `hydrogen_consumed_kg_s` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogen_consumed_heat_w: Option<f64>,
    /// What the last tick's reaction draws [kg/s], `ṁ_oil · Σ Δyᵢ · uptakeᵢ`:
    /// consumed over the NEXT tick, scaled by how the pass's pressure moves.
    /// Absent exactly where `hydrogen_consumed_kg_s` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogen_demand_kg_s: Option<f64>,
    /// The hydrogen's partial pressure in the vapour a catalyst bed on a line
    /// of gas and liquid held over the last tick [Pa] (M92.2c, docs/DESIGN.md
    /// §89.4): the pressure its `hydrogen_factor` was read at, from its feed
    /// flashed at the bed's start-of-tick temperature and its own pressure.
    ///
    /// **Absent on every bed of oil alone**, on every node that is not a bed,
    /// and before the first tick. Skipped when absent, which keeps every plant
    /// without such a bed byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogen_partial_pressure_pa: Option<f64>,
    /// The hydrogen such a bed's reaction consumed INTO its products over the
    /// last tick [kg/s] (M92.2c, §89.4): the stream's gas lost it and the
    /// lumps it formed gained it, so the stream kept its mass. Absent exactly
    /// where `hydrogen_partial_pressure_pa` is; `0.0` on a bed with no uptake
    /// table and at zero flow, computed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hydrogen_into_products_kg_s: Option<f64>,
    /// The trips' stop of this equipment, and whether they will hand it back
    /// (M43, docs/DESIGN.md §48): `{"status":"held","barred_by":[…]}` while a
    /// trip holds it, `{"status":"not_restarted","at_tick":…,"barred_by":[…]}`
    /// once the last let go without handing it back.
    ///
    /// **Why it is here**: an `auto` or `manual_restart` trip that re-arms and
    /// leaves its furnace dark — a press, a `manual` trip beside it, tubes that
    /// burst during the stop (M42) — was otherwise a cleared trip and a dark
    /// furnace with nothing saying why, and the engine's reason sat in a private
    /// record dropped at that very moment.
    ///
    /// **Absent when the trips have nothing to say**: equipment no trip has
    /// stopped, equipment they handed back, and equipment a person has since
    /// restarted. Skipped when absent, so a plant whose trips never fire
    /// publishes the bytes it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trip_stop: Option<TripStop>,
    /// Whether this supply's liquid is clear of boiling at its own pressure, and
    /// whether the plant can tell at all (M52, docs/DESIGN.md §57):
    /// `{"check":"measured","bubble_pressure_pa":…}`, `{"check":"gas"}` or
    /// `{"check":"cannot_tell"}`.
    ///
    /// **Written on every supply, and that is the user's decision** ("accept it,
    /// but say so"): a supply whose plant has no bubble pressure takes any
    /// temperature and pressure a command gives it, unchecked, and this field is
    /// where the engine says so rather than leaving a frontend to infer it from
    /// the fidelity. Where it is measured on a plant that carries liquid only,
    /// the bubble pressure is never above the supply's own — the loader and both
    /// supply commands refuse that — so a screen draws the margin from it. **On a
    /// plant that selects `[fidelity] line_flash = "equilibrium"` it can be**
    /// (M53, docs/DESIGN.md §58): the supply is then boiling where it stands, and
    /// `vapour_fraction` below says how much of it is vapour. A margin drawn from
    /// it there is negative.
    ///
    /// Absent on every node that is not a supply, and before the first tick: it
    /// is computed with the tick's other diagnostics, for `cavitation`'s reason
    /// (a model's `Err` cannot be swallowed in `snapshot`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supply_boiling: Option<SupplyBoiling>,
    /// The share of the MASS leaving this node that is vapour [-], in `(0, 1]`
    /// (M53, docs/DESIGN.md §58): a supply above its bubble point, and a valve or
    /// junction whose stream boiled as its pressure fell. The same number every
    /// edge leaving the node carries as `Stream::vapour_fraction`.
    ///
    /// Absent on a node whose stream is all liquid, before the first tick, and
    /// on every node of a plant that does not select the line flash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vapour_fraction: Option<f64>,
}

/// What the engine can say about a supply boiling at its own conditions — see
/// [`NodeSnapshot::supply_boiling`] (M52, docs/DESIGN.md §57).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "check", rename_all = "snake_case")]
pub enum SupplyBoiling {
    /// The bubble pressure [Pa] of the supply's liquid at its temperature —
    /// `ThermoModel::bubble_pressure`, the pressure below which it boils.
    Measured { bubble_pressure_pa: f64 },
    /// The supply is a gas: there is nothing in it to boil.
    Gas,
    /// The plant's thermo model has no vapour–liquid equilibrium, so whether
    /// this supply boils is not something it can answer. Its temperature and
    /// pressure are taken unchecked.
    CannotTell,
}

/// A piece of equipment the trips stopped — see [`NodeSnapshot::trip_stop`]
/// (M43, docs/DESIGN.md §48).
///
/// Tagged `status`, as `TripState` is. `barred_by` is always written, in
/// `RestartBar`'s order; empty means nothing stands in the way of a restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TripStop {
    /// A trip holds it in its safe state now. `barred_by` is what would keep
    /// it stopped if the last trip holding it let go NOW — the same verdict
    /// the engine then acts on, made by the same function. Empty: the trips
    /// hand it back (an `auto` or `manual_restart` trip, §45).
    Held { barred_by: Vec<RestartBar> },
    /// The last trip holding it let go and did NOT hand it back: a person
    /// restarts it. `at_tick` is the first tick that ran with the trips let go
    /// — the tick whose trip pass re-armed an `auto` trip, or the tick after a
    /// person's reset, as `TripState::Tripped`'s `at_tick` is for a press.
    /// `barred_by` is never empty: it is why.
    ///
    /// **Published while the equipment still stands where the trip left it**:
    /// a furnace at zero duty, a pump off, a valve at the trip's position, and
    /// no loop on it in AUTO. A person restarting it ends it, and so does the
    /// next stop, which is `Held` again.
    NotRestarted {
        at_tick: u64,
        barred_by: Vec<RestartBar>,
    },
}

/// The cavitation criterion at one node — see [`NodeSnapshot::cavitation`].
///
/// Two fields carrying one relationship, deliberately. The `bool` is the
/// deliverable: docs/DESIGN.md §3 used to tell frontends to infer cavitation
/// from a negative absolute pressure, which fires late by the fluid's whole
/// vapour pressure, so the engine says it rather than leaving it to be
/// inferred. The pressure is what makes the verdict auditable and what a margin
/// gauge draws — a frontend holding only the `bool` cannot show a plant getting
/// closer.
///
/// Two fields carrying one relationship is also how they drift, so their
/// agreement is a gate rather than an assumption (`EdgeSnapshot::leak_mass_flow`
/// has the same shape and the same defence).
///
/// **The engine reports this; it does not act on it.** A cavitating pump still
/// delivers its full head, because the vapour that would spoil it is mass in a
/// phase the state vector does not have (`docs/DEFERRED.md` B3). The
/// disagreement is known, named, and preferred to a clamp that would make a
/// converged solve stop conserving.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CavitationSnapshot {
    /// Bubble pressure of this node's liquid at its resolved temperature [Pa] —
    /// `ThermoModel::bubble_pressure`, the pressure below which it boils.
    pub bubble_pressure_pa: f64,
    /// `pressure_pa < bubble_pressure_pa`: the engine's own verdict.
    pub cavitating: bool,
}

/// A pump's suction at the last solve — see [`NodeSnapshot::pump_suction`]
/// (M50, docs/DESIGN.md §55).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PumpSuctionSnapshot {
    /// Net positive suction head available [m]; negative below the bubble
    /// pressure.
    pub npsh_available_m: f64,
    /// Share of the curve's head delivered, in `[0, 1]`.
    pub head_fraction: f64,
}

/// A pump in two-phase service at the last solve — see
/// [`NodeSnapshot::pump_two_phase`] (M54, docs/DESIGN.md §59).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PumpTwoPhaseSnapshot {
    /// The vapour's share of the inlet's volume, in `[0, 1]`.
    pub void_fraction: f64,
    /// The share of the curve's head the vapour took, in `[0, 1]`.
    pub head_multiplier: f64,
    /// The pressure the pump makes at the solved flow [Pa].
    pub pressure_rise_pa: f64,
}

/// A water cooler's tick — see `NodeSnapshot::water_cooler`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WaterCoolerSnapshot {
    /// Heat taken from the stream into the cooling water [W]; negative where
    /// the water was the warmer inlet.
    pub duty_w: f64,
    /// The cooling water's outlet temperature [K].
    pub water_outlet_k: f64,
}

/// A column's two emergent heat duties [W] — see `NodeSnapshot::column_duty`.
///
/// Both are non-negative MAGNITUDES with the direction in the name, the
/// `Furnace`/`Cooler` convention: a condenser removes heat, a reboiler adds it,
/// and a signed pair would make a condenser that heats representable.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColumnDuty {
    /// Heat REMOVED at the total condenser [W], ≥ 0.
    pub condenser_w: f64,
    /// Heat ADDED at the reboiler [W], ≥ 0.
    pub reboiler_w: f64,
}

/// How a heat-balance cascade column ran — see `NodeSnapshot::column_operation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnOperation {
    /// The share of the feed's MOLES that is vapour after an adiabatic flash at
    /// the column's pressure [-], in `[0, 1]`.
    pub feed_vapour_fraction: f64,
    /// The molar reflux ratio `R = L/D` the column ran at [-].
    pub reflux_ratio: f64,
    /// Each stage's temperature [K], top stage first, the reboiler last — the
    /// converged profile (M60.4, docs/DESIGN.md §65.10). Empty when the pass
    /// published no profile (an idle column).
    #[serde(default)]
    pub stage_temperatures_k: Vec<f64>,
    /// The vapour leaving each stage upward [mol/s], in the same order; the
    /// first is what the condenser takes. Empty when there is no profile.
    ///
    /// **The OIL's vapour** on a column whose feed carries free water (M62.5,
    /// docs/DESIGN.md §67.17): the water vapour rides beside it and is not in
    /// this number. A stage's whole vapour is this plus its water's — above
    /// the feed stage on dry trays the water draw's molar rate.
    #[serde(default)]
    pub stage_vapour_mol_s: Vec<f64>,
    /// The liquid leaving each stage downward [mol/s], in the same order, zero
    /// at the reboiler — the trays' liquid load, the circulation included
    /// between a loop's two stages (M72.1, docs/DESIGN.md §77.1). Only on a
    /// column with pumparound loops; absent, and not serialized, elsewhere.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stage_liquid_mol_s: Vec<f64>,
    /// Each pumparound loop as it ran, in the order the column declares them
    /// (M72.1, §77.1). Absent on a column without loops.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loops: Vec<LoopOperation>,
    /// Each tray's hydraulics, top tray first, one per stage above the
    /// reboiler (M73.1, docs/DESIGN.md §78.3). Only on a column that declares
    /// its trays; absent, and not serialized, elsewhere. Each stage solves at
    /// its tray's `pressure_pa` (M73.2, §78.9).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trays: Vec<TrayOperation>,
    /// The trays flooding, by stage (one-based from the top): past jet flood
    /// or with the downcomer backed up past its limit. Made from `trays` by
    /// `TrayHydraulics::flooding` and nothing else, so the two cannot
    /// disagree. Absent while none floods.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trays_flooding: Vec<u32>,
    /// The trays weeping, by stage: holes slower than the weep point. Made
    /// from `trays` by `TrayHydraulics::weeping`. Absent while none weeps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trays_weeping: Vec<u32>,
    /// What a column that holds liquid read this tick (M74, docs/DESIGN.md
    /// §79.2). Absent, and not serialized, on every other column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holdup: Option<HoldupOperation>,
    /// What a column that holds liquid sent to its slop line this tick, the
    /// drum's before the base's (M74.6, docs/DESIGN.md §79.18): a vessel past
    /// full, its excess off-spec and not product, on no pipe. Its
    /// `HoldupOperation` limit reads `"full"` — the alarm. Absent, and not
    /// serialized, while neither is past full.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slop: Vec<SlopOperation>,
    /// What its relief vented to the flare this tick (M75.3, docs/DESIGN.md
    /// §80.5), on a column that declares one — shut, nothing. Absent, and
    /// not serialized, on every other column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relief: Option<ReliefOperation>,
}

/// A column's relief as it ran — see `ColumnOperation::relief`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReliefOperation {
    /// The valve's opening [-], 0 (shut) to 1 (full lift).
    pub opening: f64,
    /// What it vented [kg/s].
    pub flow_kg_s: f64,
    /// The temperature it vented at [K], the top stage's.
    pub temperature_k: f64,
    /// The heat it carried out of the column [W], on the column's own
    /// enthalpy datum.
    pub heat_w: f64,
    /// Its composition (mass fractions).
    pub composition: Composition,
}

/// A drum's or a base's excess past full, sent to slop — see
/// `ColumnOperation::slop`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlopOperation {
    /// The vessel that overflowed: `"drum"` or `"base"`.
    pub vessel: SlopVessel,
    /// Its flow [kg/s].
    pub flow_kg_s: f64,
    /// The temperature it leaves at [K].
    pub temperature_k: f64,
    /// Its composition (mass fractions).
    pub composition: Composition,
}

/// A column's liquid held, as it ran this tick (M74, docs/DESIGN.md §79.2):
/// its drum's and base's levels and the limits they ran into, and which
/// stream holds the base.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HoldupOperation {
    /// The reboiler held, the bottoms holding the base's level (§79.1's
    /// scheme B); or free, holding it itself (A).
    pub reboiler_held: bool,
    /// The drum's and the base's liquid over their working volumes [-]; half
    /// at their normal levels.
    pub drum_level: f64,
    pub base_level: f64,
    /// `"dry"` where a drum's reflux pump or a base's reboiler runs short,
    /// `"full"` where its excess goes to the slop line — the "drum full" /
    /// "base full" alarm (M74.6, `ColumnOperation::slop`) — else `"normal"`.
    pub drum_limit: LevelLimit,
    pub base_limit: LevelLimit,
    /// The distillate at its maximum, its level loop asking for more; the
    /// base's stream likewise — the bottoms, or a free reboiler (M74.3
    /// follow-up, docs/DESIGN.md §79.6).
    pub drum_loop_at_max: bool,
    pub base_loop_at_max: bool,
    /// On total reflux (M74.6, docs/DESIGN.md §79.17): the distillate and
    /// the side draws shut, the drum's level held by the reflux. Absent, not
    /// serialized, while off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub total_reflux: bool,
    /// The drum's drain to slop shut (M75.2, docs/DESIGN.md §80.3): past
    /// full, its excess backs up into the condenser (`drum_limit`
    /// `"backed_up"`, `condenser.flooded_share`); past the condenser flooded
    /// whole, to slop all the same (`"full"` with this set). Absent, not
    /// serialized, while open.
    #[serde(default, skip_serializing_if = "is_false")]
    pub drain_shut: bool,
    /// Its condenser and the pressure it holds (M75.1, docs/DESIGN.md
    /// §80.1). Absent, not serialized, on a column that declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condenser: Option<CondenserOperation>,
}

/// A column's condenser's faceplate (M75.1, docs/DESIGN.md §80.1) — see
/// `HoldupOperation::condenser`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CondenserOperation {
    /// The pressure the column ran at [Pa], its top stage's.
    pub pressure_pa: f64,
    /// The pressure its control holds while it can [Pa]: the declared one.
    pub set_pressure_pa: f64,
    /// What the condenser could condense at that pressure [W].
    pub capacity_w: f64,
    /// The pressure out of control: the column asks more than the condenser
    /// condenses at the set pressure — "column pressure high".
    pub at_capacity: bool,
    /// The pressure at the column's design pressure: the most it rises to
    /// without a relief; with one, its relief lifting (M75.3).
    pub at_design: bool,
    /// The share of its tubes the drum's liquid has backed up into [-]
    /// (M75.2, docs/DESIGN.md §80.3), its drain shut: 0 to 1, the
    /// capacity `capacity_w` that of the rest. Absent, not serialized,
    /// while nothing backs up.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub flooded_share: f64,
    /// The pressure held at its relief's ceiling, 121 % of the design
    /// pressure (gauge), the relief at full lift unable to vent what the
    /// condenser leaves (M75.3, docs/DESIGN.md §80.5) — the alarm. Absent,
    /// not serialized, while off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub at_ceiling: bool,
    /// The level the column ran its pressure at, where `[fidelity]
    /// column_pressure` (or a frontend's cap) put it below the one its own
    /// declarations support (M89.0, docs/DESIGN.md §86) — the condenser's
    /// keys it no longer reads, said so. Absent, not serialized, at its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<crate::traits::ColumnPressureLevel>,
    /// Its cooling water (M89.2, docs/DESIGN.md §86.2). Absent, not
    /// serialized, on a condenser that declares no water flow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water: Option<CondenserWaterOperation>,
    /// Its overhead's drop (M90.1, docs/DESIGN.md §87): the drum's pressure
    /// under the top's. Absent, not serialized, where the column runs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overhead: Option<OverheadOperation>,
    /// The overhead's drop declared but unread, the column run below the
    /// level that reads it — said so. Absent, not serialized, while off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub overhead_unread: bool,
    /// The make-up gas in the overhead (M94, docs/DESIGN.md §92). Absent, not
    /// serialized, on a condenser that declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub make_up_gas: Option<MakeUpGasOperation>,
    /// What the reflux drum's off-gas vent passed (M95.1, docs/DESIGN.md §94).
    /// Absent, not serialized, on a condenser that declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_gas: Option<OffGasOperation>,
}

/// A reflux drum's off-gas as it ran — see `CondenserOperation::off_gas`. Its
/// composition is its pipes'.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OffGasOperation {
    /// The vent's opening [-], 0 (shut) to 1.
    pub opening: f64,
    /// The oil's vapour in what it passed [kg/s].
    pub oil_kg_s: f64,
    /// All it passed, the make-up gas counted [kg/s].
    pub vent_kg_s: f64,
    /// The temperature it left at [K].
    pub temperature_k: f64,
}

/// A column's make-up gas as it ran — see `CondenserOperation::make_up_gas`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MakeUpGasOperation {
    /// The gas held in the condenser and the drum at the end of the tick [kg].
    pub held_kg: f64,
    /// What came in and what was vented this tick [kg/s].
    pub supply_kg_s: f64,
    pub vent_kg_s: f64,
    /// The share of the condenser's tubes the gas covered [-], 0 to 1.
    pub covered_share: f64,
}

/// A column's overhead line's faceplate (M90.1, docs/DESIGN.md §87) — see
/// `CondenserOperation::overhead`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverheadOperation {
    /// The reflux drum's pressure [Pa], what the pressure loop reads.
    pub drum_pressure_pa: f64,
    /// The top's pressure over the drum's [Pa]: the line's and the
    /// condenser's friction on the vapour.
    pub drop_pa: f64,
    /// The vapour through the line [kg/s].
    pub line_flow_kg_s: f64,
    /// The vapour's density at the top [kg/m³].
    pub line_density_kg_m3: f64,
}

/// A column's condenser's cooling water's faceplate (M89.2, docs/DESIGN.md
/// §86.2) — see `CondenserOperation::water`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CondenserWaterOperation {
    /// The heat the water took [W]: what the condenser condensed.
    pub duty_w: f64,
    /// The water's outlet temperature [K].
    pub outlet_k: f64,
    /// The water capped at boiling: the condenser takes only what heats it
    /// to 100 °C — "cooling water boiling". Absent, not serialized, while off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub boiling: bool,
    /// How the condenser was rated on its water (M89.2b, docs/DESIGN.md
    /// §86.2): `"one_temperature"` or `"zones"`.
    pub rating: crate::traits::CondenserRating,
}

/// Whether a flag is off — what keeps `HoldupOperation::total_reflux` off
/// the wire while a column is not on total reflux.
fn is_false(value: &bool) -> bool {
    !*value
}

/// One tray's hydraulics — see `ColumnOperation::trays`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrayOperation {
    /// The tray's stage, one-based from the top.
    pub stage: u32,
    /// The pressure its stage solved at [Pa] (M73.2, docs/DESIGN.md §78.9):
    /// the column's declared pressure on the top tray, each below higher by
    /// the drop across the tray above — that drop capped at 100 % of jet
    /// flood, so past flood these pressures rise slower than the published
    /// `pressure_drop_pa` add up.
    pub pressure_pa: f64,
    /// The vapour's velocity over its velocity at jet flood [-]; past one
    /// the tray floods.
    pub flood_fraction: f64,
    /// The holes' vapour velocity over the weep point's [-]; under one the
    /// tray weeps.
    pub weep_margin: f64,
    /// The pressure drop across the tray [Pa], as the correlation reads it —
    /// past jet flood too.
    pub pressure_drop_pa: f64,
    /// The downcomer's clear-liquid backup over its limit [-]; past one the
    /// tray floods.
    pub downcomer_backup: f64,
}

/// Whether a flow is zero — what keeps `LoopOperation::short_kg_s` off the
/// wire while a loop's line delivers its setpoint.
fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}

/// One pumparound loop's faceplate — see `ColumnOperation::loops`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoopOperation {
    /// The stage it draws from, one-based from the top.
    pub draw_stage: u32,
    /// The stage it returns to, one-based from the top.
    pub return_stage: u32,
    /// The circulation it ran at [kg/s].
    pub flow_kg_s: f64,
    /// The temperature it returned at [K].
    pub return_temperature_k: f64,
    /// The heat its cooler took out [W], ≥ 0.
    pub duty_w: f64,
    /// Its cooler ran at capacity, the return warmer than the setpoint.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_capacity: bool,
    /// How far short of its set flow its line delivered it [kg/s] (M72.3,
    /// docs/DESIGN.md §77.13): the setpoint less `flow_kg_s`, the whole of it
    /// where the line's pump is stopped. **Absent** while the line delivers
    /// its setpoint.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub short_kg_s: f64,
}

/// One control loop's faceplate — what a frontend draws and what §7's rule
/// ("every command must have a reported consequence") requires exist.
///
/// `Command::SetSetpoint` writing a field no snapshot reports would be M6.0's
/// `PuncturePipe` with the direction reversed: the defect §7 already documents.
/// So the surface is specified with the commands rather than discovered later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlSnapshot {
    pub id: LoopId,
    /// Scenario-given loop name — what a faceplate is labelled with.
    pub name: String,
    /// WHERE the loop measures (M41, docs/DESIGN.md §46; `docs/DEFERRED.md`
    /// F3): `{"node":3}` or `{"pipe":5}`, indexing the snapshot's own `nodes`
    /// and `edges` — `TripSnapshot::watches`'s form. Never `{"coil":…}`: the
    /// loader refuses a loop on a coil (§39). With the variable `setpoint` is
    /// tagged with, it says which gauge the faceplate belongs on.
    ///
    /// **Always written**: every loop measures something. Static data in every
    /// snapshot, as a node's `kind` is.
    pub watches: MeasurementPoint,
    /// The algorithm driving it ("proportional", "proportional_integral"), from
    /// `Controller::name`.
    pub algorithm: String,
    pub mode: ControlMode,
    /// Which way the output moves the measurement (M18, docs/DESIGN.md §22).
    ///
    /// **Skipped when `direct`**, so every loop that predates M18 publishes the
    /// bytes it always did, and `default` reads an absent key back as direct —
    /// admissible by M8.5's test because absence is a TRUE statement about every
    /// such loop. Published at all because the error the controller saw is
    /// `measurement − setpoint` on a direct loop and `setpoint − measurement` on a
    /// reverse one: without this field a reader rebuilding it gets the wrong sign
    /// on every furnace loop.
    #[serde(default, skip_serializing_if = "ControlAction::is_direct")]
    pub action: ControlAction,
    /// The target. Carries its unit in its own tagged form, because a bare
    /// `setpoint` would be a number whose unit depends on a sibling field — see
    /// [`ControlledValue`].
    pub setpoint: ControlledValue,
    /// **The measurement the controller ACTED ON**, not a re-read of what is true
    /// now.
    ///
    /// Those differ by one tick: the loop runs at the top of the tick on the
    /// state standing at the start of it (docs/DESIGN.md §10 fork 3). Reporting
    /// the fresh one would make a lagging loop look instantaneous — hiding the
    /// lag from precisely the person debugging it.
    ///
    /// Same type as `setpoint` by construction, so a loop cannot report a
    /// setpoint in one variable against a measurement in another, and the
    /// difference a reader takes between them — in the order `action` names — is
    /// the error the controller saw.
    ///
    /// **Absent when the loop had nothing to act on** (M19, docs/DESIGN.md §23):
    /// a furnace or cooler OUTLET before the first tick — so at load and after
    /// tick 1 — and while it is stagnant. A frontend renders the absence as
    /// *unknown*, never as zero; on those ticks the loop wrote nothing and
    /// `output` is the actuator's own position. Skipped rather than written as
    /// `null`, and `default` reads the absent key back as `None`. Every loop that
    /// measures a stored quantity has a value from load, so this is `Some` on
    /// every loop written before M19, and `Option<T>` holding a value serializes
    /// exactly as `T` — their bytes cannot have moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<ControlledValue>,
    /// Actuator position, dimensionless in `[0, 1]`.
    ///
    /// In `Auto` this is the controller's output and is what was written to the
    /// actuator. In `Manual` the loop writes nothing and this tracks the
    /// actuator's real position, which is what a DCS faceplate shows.
    ///
    /// **Still a bare fraction now that an actuator is not a valve** (M17,
    /// docs/DESIGN.md §21). This doc used to say it "gains a unit question only
    /// when an actuator that is not a valve un-defers", and a cooler is that
    /// actuator. The answer: for a valve it is the opening, for a cooler it is the
    /// duty as a fraction of the loop's declared `max_duty_mw` — and for a
    /// furnace (M18) the same, whichever way the loop acts: a reverse loop's
    /// faceplate reads the real firing fraction, which is why the inverted
    /// `(1 − u)·max` map was rejected. The watts are already published on the
    /// node's own `kind.duty`, so a second copy here would be a second owner.
    ///
    /// On a cascade primary (M25) it is the secondary's setpoint as a fraction
    /// of the primary's declared range; the setpoint itself is published on the
    /// secondary's own faceplate, so it is not copied here either.
    pub output: f64,
    /// The loop whose setpoint this one writes, when this loop is a cascade
    /// PRIMARY (M25, docs/DESIGN.md §29 fork 7).
    ///
    /// A faceplate needs the link to draw it, and a frontend may not reach into
    /// the engine for it (rule 6). **Skipped when `None`**, so every loop that
    /// writes equipment — every loop before M25 — publishes the bytes it always
    /// did, and `default` reads the absent key back as `None`, a true statement
    /// about those loops.
    ///
    /// **"Open" is not a field.** A cascade is open whenever its secondary will
    /// not act — not in AUTO, or nothing to measure — and both are already on the
    /// secondary's faceplate (`mode`, `measurement`), read through this link. A
    /// field saying it would be a second owner of one fact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drives: Option<LoopId>,
    /// The node this loop moves — the valve whose opening it writes, or the
    /// cooler or furnace whose duty it writes — indexing the snapshot's own
    /// `nodes` (M80, docs/DESIGN.md §83).
    ///
    /// **Exactly one of `drives` and `actuates` is written**: a loop writes
    /// either another loop's setpoint or one piece of equipment
    /// ([`crate::graph::Actuator`]). A frontend needs this one to put a hand on
    /// a valve a loop in AUTO holds: the engine refuses that write and names the
    /// loop only in the refusal's words, and a screen may not match on words.
    /// The loader refuses two loops on one actuator, so a node is named by at
    /// most one loop. **Skipped when `None`**, a cascade primary, so a
    /// primary's bytes are as they were; every other loop's bytes gained it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actuates: Option<NodeId>,
    /// The pump this loop holds its valve for, and the opening it holds (M45.1,
    /// docs/DESIGN.md §50): the file's declaration, static data like `drives`.
    ///
    /// **"Holding" is not a field**, for `drives`' reason: the loop holds exactly
    /// while it is in AUTO and the pump is off, and both are already published —
    /// `mode` here and the pump's own `kind.on` — and they are what the next
    /// tick's pass reads. A flag would be a second owner of one fact. **Skipped
    /// when `None`**, so every loop without the key publishes the bytes it
    /// always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_pump_stop: Option<crate::graph::OnPumpStop>,
    /// What this loop's quench check last compared (M57.4, docs/DESIGN.md
    /// §62.11): `{"quench_k":…,"joins_k":…}`, the quench arriving at the mix and
    /// the stream it joins. A loop on a catalyst bed acts the right way only
    /// while the first is below the second, and one in AUTO that finds it is
    /// not is switched to MANUAL.
    ///
    /// **"Frozen" is not a field**, for `drives`' reason: a quench loop in
    /// MANUAL whose quench is not colder than what it joins is frozen, and both
    /// facts are published here. **Skipped when `None`**, every loop that is not
    /// on a bed, so no earlier plant's bytes move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quench: Option<crate::graph::QuenchReading>,
}

/// One trip, as a frontend draws it (M22, docs/DESIGN.md §26 fork 8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripSnapshot {
    pub id: TripId,
    /// Scenario-given trip name.
    pub name: String,
    /// WHERE the trip measures (M40, docs/DESIGN.md §45; `docs/DEFERRED.md`
    /// F2): `{"node":3}`, `{"pipe":5}` or `{"coil":2}`, indexing the snapshot's
    /// own `nodes` and `edges`. With the variable `limit` is tagged with, it
    /// says which gauge the trip belongs on: a coil's temperature is the
    /// tubes, a furnace node's temperature its outlet, a pipe's flow that pipe.
    ///
    /// **Always written**, unlike the optional fields: every trip watches
    /// something. Static data in every snapshot, as a node's `kind` is.
    pub watches: MeasurementPoint,
    pub direction: TripDirection,
    /// The limit, carrying its own unit the way a loop's setpoint does.
    pub limit: ControlledValue,
    /// Who resets it and whether the reset restarts the equipment (M40,
    /// docs/DESIGN.md §45): `{"mode":"manual_restart"}`, or
    /// `{"mode":"auto","reset_at":{…}}` with the reading it re-arms past.
    /// **Skipped when `manual`**, the default and every trip before M40, and
    /// `default` reads the absent key back as manual — a true statement.
    #[serde(default, skip_serializing_if = "TripReset::is_manual")]
    pub reset: TripReset,
    /// The trips that must be clear before this one's reset may restart its
    /// equipment (M44, docs/DESIGN.md §49), indexing the snapshot's own
    /// `trips`. **Skipped when empty**, every trip before M44.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restart_permissives: Vec<TripId>,
    /// The measurement the last trip pass compared against `limit`.
    ///
    /// **Absent before the first tick**, when no pass has run. A level, a
    /// pressure and a holdup's temperature exist from load (fork 2), so after
    /// tick 1 they are always present. **A flow is also absent on tick 1's
    /// snapshot** (M33, docs/DESIGN.md §36): that tick's pass ran before any
    /// solve, so it had nothing to read, and the trip compared nothing. From
    /// tick 2 on it is always present. Skipped when absent, as a loop's is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<ControlledValue>,
    /// `{"status":"armed"}`, or `{"status":"tripped","at_tick":…}` from the tick
    /// whose pass fired it until a reset.
    pub state: TripState,
}

/// One reason a stop by the trips will not end, or did not end, in the trips
/// handing the equipment back (M43, docs/DESIGN.md §48). Each is one cause, so
/// a frontend can say which a person can still lift: while a trip holds the
/// equipment `TubesBurst` (new tubes), `TripAboutToFire` and
/// `PermissiveNotClear` (the other trips clear) can go away; the rest stand
/// for the whole stop.
///
/// Declared in the order the engine lists them, and `Ord` on that order, so a
/// list of them is always written the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartBar {
    /// A trip that held it during this stop resets by hand and restarts
    /// nothing (`reset = "manual"`, the default and the real-plant rule, §45).
    ResetRestartsNothing,
    /// A trip that held it was pressed by hand — the emergency stop (§43, §45).
    PressedByHand,
    /// Its tubes burst while the trips held it dark (M42, §47). New tubes do not
    /// lift this one: the stop's restart is a person's.
    TubesBurstDuringStop,
    /// Its tubes, as they stand, have burst or will burst on the next tick (M41,
    /// §46). New tubes lift this one.
    TubesBurst,
    /// Another trip on it is armed and its reading, read fresh, is already in
    /// its condition, so it would cut the equipment again at the next trip pass
    /// (M44, docs/DESIGN.md §49). Reachable only between ticks — a person's
    /// reset lands after the readings moved and before that trip's pass — since
    /// inside the pass such a trip has latched first. Lifts with the reading.
    TripAboutToFire,
    /// A trip named in the `restart_permissives` of a trip that held it during
    /// this stop is not clear: tripped, or armed with its fresh reading in its
    /// condition (M44, §49) — the feed pump's trip still active, say, when the
    /// furnace's own trip lets go. Lifts when every one of them is clear.
    PermissiveNotClear,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeSnapshot {
    pub id: EdgeId,
    pub name: String,
    pub from: NodeId,
    pub to: NodeId,
    pub stream: Stream,
    /// Power friction dissipated into this stream [W], from the last solve;
    /// NaN before the first tick, like `NodeSnapshot::pressure_pa`.
    ///
    /// `Φ = α·Q|Q|·Q` — pipe wall, valve trim and pump curve droop, but never
    /// elevation head or the pump's own jump, which are reversible (DESIGN §3a).
    /// A device folds into its outlet edge, so a valve's throttling heat appears
    /// on the edge LEAVING it, and `stream.temperature` (the edge's outlet)
    /// already carries the rise it causes.
    pub dissipation_w: f64,
    /// Mass escaping through this pipe's leak path [kg/s], ≥ 0 outward.
    ///
    /// Nonzero only on a pipe the scenario declared punctureable — specifically
    /// the UPSTREAM half of it, which keeps the declared pipe's name and is the
    /// end a frontend draws a spray from. Every other edge reports 0.0,
    /// including the orifice edge itself: it is in `edges` as an ordinary edge
    /// carrying this same mass as its own `stream.mass_flow`, and reporting the
    /// number twice on the same edge would say the plant lost it twice.
    ///
    /// **This is a convenience VIEW of the orifice edge's flow, and two fields
    /// carrying one quantity is how they drift** — so their agreement is a gate
    /// (`leak_reference::snapshot_leak_flow_matches_the_orifice_edge`), not an
    /// assumption. 0.0 before the first solve, where the orifice has no flow yet;
    /// unlike `dissipation_w` this is not NaN there, because "no leak has flowed"
    /// is a true statement about a plant that has not run, not a missing one.
    pub leak_mass_flow: f64,
}

/// One pseudo-component, as a frontend needs to read it — the slate's
/// **name** and the **density** that turns a mass into a volume (M8.5).
///
/// Deliberately not the whole [`crate::components::PseudoComponent`]: `tb`,
/// `molar_mass` and `cp` are inputs to models that run *inside* the engine, and
/// a frontend that read them could only recompute what the engine already
/// reports. These two are the ones a frontend cannot obtain any other way — the
/// name to label a fraction with, the density to size a level by.
///
/// Order is the slate's own declaration order, which is what makes it usable:
/// `TankState::composition`'s `mass_fractions` index into exactly this list
/// (`components::Slate` — "order is canonical"). A frontend zips the two.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentSnapshot {
    /// The scenario's own name for this cut, e.g. `"heavy_naphtha"`.
    pub name: String,
    /// Liquid density at reference conditions [kg/m³], or `null` for a
    /// gas-phase component, whose density is `P·M̄/(R·T)` and not a constant
    /// (`components::PseudoComponent::density`).
    ///
    /// **On the fill-level path this is never `null`**, and that is enforced
    /// rather than hoped: the loader refuses a tank whose composition is
    /// gas-phase (`components::Composition::mixture_density`), and the one other
    /// holdup kind — `NodeKind::Vessel` — has a *pressure* for a state, not a
    /// level. So a frontend computing `ρ = 1/Σ(fᵢ/ρᵢ)` over a tank's own
    /// nonzero fractions cannot meet one, and needs no fallback for it. It is an
    /// `Option` because the *slate* may still carry gas cuts that no tank holds.
    ///
    /// Spelled like the scenario key `density_kg_per_m3`, so the number a
    /// frontend reads back is named the same as the number an author wrote.
    pub density_kg_per_m3: Option<f64>,
}

/// Complete observable state after a tick. Serializable (JSON for humans,
/// bincode if profiling ever demands it). Golden-snapshot tests compare
/// these byte-for-byte for determinism.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub tick: u64,
    pub sim_time: Seconds,
    /// The engine's pseudo-component slate, in declaration order (M8.5).
    ///
    /// **This is what lets a frontend compute a tank's fill level**, which is
    /// the M6.2 deferral this closes: a tank reports mass [kg], area [m²] and
    /// height [m], and `h = m/(ρ·A)` needs a density the snapshot did not carry.
    /// The fix is the slate rather than a precomputed `level_m` field, because
    /// the same deferral names two other triggers a level would not have served
    /// — a per-component readout and a component *name* — and because a level is
    /// a view of data a frontend now holds, not a measurement only the engine
    /// can make.
    ///
    /// **No `default`, and no `skip_serializing_if`** — the opposite of every
    /// other field added to this struct, and the difference is real. `controls:
    /// []` and `column_duty: None` are true statements about a plant (it has no
    /// loops; that node is not a column). An empty slate is not a statement, it
    /// is impossible: `components::Slate::new` refuses one, so every engine that
    /// exists has at least one component. A `default` would let a document
    /// written before this field deserialize into a `Snapshot` whose slate says
    /// "no components", which is `heat_input_w`'s lesson pointed the other way —
    /// not a field nothing reports, but a field reporting what nothing holds.
    ///
    /// **Constant for the life of an engine, and repeated on every snapshot
    /// anyway.** The alternative is a header emitted once, which would make line
    /// 400 of a JSON-lines run uninterpretable on its own and would give the
    /// Godot bridge — whose entire outward surface is `snapshot_json` — nowhere
    /// to put it. The cost is ~40 bytes per component per emitted snapshot.
    ///
    /// This is the field whose arrival moved every scenario's snapshot bytes;
    /// see docs/ROADMAP.md M8.5 for the measurement.
    pub slate: Vec<ComponentSnapshot>,
    pub nodes: Vec<NodeSnapshot>,
    pub edges: Vec<EdgeSnapshot>,
    pub solver: SolveDiagnostics,
    /// Convenience view for frontends: (node name, tank state).
    pub tanks: Vec<(String, TankState)>,
    /// One entry per control loop, in declaration order — which is also
    /// execution order and `LoopId` order.
    ///
    /// A list beside the nodes, and deliberately **no per-node controller
    /// field**: that would be the inverse of `NodeSnapshot::column_duty`'s
    /// argument, reporting "no loop here" on every node of every plant. Absent
    /// where there is nothing to report, and the report lives with the loop that
    /// owns it.
    ///
    /// `skip_serializing_if` is what keeps the thirteen pre-M8 scenarios
    /// byte-identical — none declares a loop, so the key is not emitted at all.
    /// The same move `ColumnDraw` and `column_duty` both made, and `default` is
    /// its other half, so a snapshot written before M8.2 still deserializes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<ControlSnapshot>,
    /// One entry per trip, in declaration order — `TripId` order and evaluation
    /// order (M22, docs/DESIGN.md §26 fork 8).
    ///
    /// `controls`' shape and argument: absent where there is nothing to report,
    /// which is every plant written before M22, and `skip_serializing_if` is what
    /// keeps those byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trips: Vec<TripSnapshot>,
    /// Every limit the plant is past right now, oldest first (M101,
    /// docs/DESIGN.md §101): one list of what the fields above say, made from
    /// them by [`crate::alarms::standing`]. **Skipped when empty**, so a plant
    /// with nothing wrong publishes the bytes it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alarms: Vec<crate::alarms::Alarm>,
}
