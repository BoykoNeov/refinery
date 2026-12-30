//! Shared network compilation — the single source of truth for the fidelity
//! seam. Both `NewtonFlowSolver` and `SimpleFlowSolver` compile the same graph
//! into the same branch characteristics (`elements::QuadraticBranch`), classify
//! nodes identically, and build the returned `HydraulicSolution` through the
//! same `edge_flows` + `finalize` (NaN-scan). Consequently the two fidelities
//! solve the *same* fixed point and their solutions share byte-identical
//! structure — a prerequisite for the I5 cross-fidelity agreement test. The
//! only intended difference between the solvers is HOW they drive the residual
//! to zero (dense Newton vs conductance-scaled relaxation), never the element
//! physics or the boundary classification.

use crate::elements::{
    cavitation_head_fraction, cavitation_head_fraction_dsigma, check_opening, check_opening_slope,
    compressor_multiplier, flashing_orifice, fold_flashing_valve, fold_gas_valve,
    fold_vapour_valve, gas_orifice, pipe_resistance, relief_opening, relief_opening_slope,
    specific_heat_ratio_factor, two_phase_head_multiplier, QuadraticBranch, CHOKE_BLEND,
    FLASHING_ONSET_BAND, ORIFICE_CD,
};
use refinery_core::components::{Composition, Phase, Slate};
use refinery_core::energy::{boundary_temperature, leaving_vapour, upwind_end, NodeStates};
use refinery_core::error::SimError;
use refinery_core::graph::{
    Blowdown, EdgeId, GasSpace, GasValve, LeakRole, Node, NodeId, NodeKind, Pipe, PlantGraph,
    PumpSuction, TankState,
};
use refinery_core::traits::{
    CompressorSuctionState, EnthalpyModel, HydraulicSolution, LineFlashModel, PumpSuctionState,
    PumpTwoPhaseState, SolveDiagnostics, StarvedTank, ThermoModel, TwoPhaseDensity,
};
use refinery_core::units::{
    Kelvin, KgPerM3, KgPerSec, Meter, Pascal, Seconds, Watt, G, P_ATM, R_GAS,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// Valve openings below this snap to fully closed, so a valve "cracked to
/// 1e-9" cannot anchor a subnetwork with a numerically negligible (near-
/// singular) conductance — it is treated as closed instead.
pub const OPEN_EPS: f64 = 1e-6;
/// Reference density for valve SG (ρ_rel). Matches `PseudoComponent::water`
/// so water gives ρ_rel = 1.0.
pub const RHO_WATER_REF: f64 = 998.0;
/// Floor [Pa] on the pressure at which a gas edge's transport density is
/// evaluated.
///
/// A Newton iterate can overshoot to a non-positive pressure on its way to the
/// root; `rho = P*M/(R*T)` would then be zero or negative and `compile_edge`
/// would `Err` out of a *transient* rather than letting the line search reject
/// the step. Flooring the evaluation pressure keeps the coefficient finite and
/// tiny, so the trial's residual is enormous and Armijo discards it - which is
/// the mechanism that already handles every other bad step. At any converged
/// physical solution `P >> 1 Pa`, so the floor never touches an answer; it is a
/// regularisation of the ITERATE, the same role `eps_dp` plays for `sqrt(dp)`.
pub const RHO_EVAL_P_FLOOR: f64 = 1.0;

/// One edge compiled for the solve: its series branch, transport density, and
/// whether it conducts (open path) for connectivity.
#[derive(Clone)]
pub struct CompiledEdge {
    pub src: NodeId,
    pub tgt: NodeId,
    pub branch: QuadraticBranch,
    /// Transport density [kg/m³] (ṁ = ρ·Q).
    pub rho: f64,
    /// True if the branch can carry flow (α finite & > 0); false = closed.
    pub conducts: bool,
    /// `d ln ṁ / d P_src` [1/Pa] through a relief valve's OPENING, which the
    /// branch above holds frozen at the iterate it was compiled at (M26,
    /// docs/DESIGN.md §30). Newton adds `ṁ·k` to the source column of its
    /// Jacobian; without it, a PSV partly open on a vessel at a long timestep
    /// makes every Newton step overshoot by about a whole step (ledger row A14).
    ///
    /// `0.0` on every edge that is not a relief valve's outlet, on a relief valve
    /// outside its accumulation band (the opening's slope is exactly zero there),
    /// and on one whose opening snapped shut below `OPEN_EPS`. The game fidelity
    /// never reads it: its sweep and group step use `flow_ddp` alone.
    pub relief_opening_log_slope: f64,
    /// `d ln ṁ / dS` [1/Pa] through a CHECK valve's opening, `S` being the
    /// forward drive across its branch (M30, docs/DESIGN.md §33). The relief
    /// term's sibling with one difference that matters: the disc reads
    /// `P_src − P_tgt`, not `P_src` alone, so Newton adds `ṁ·k` to the edge's
    /// CONDUCTANCE — both columns, symmetrically — rather than to the source
    /// column. `0.0` everywhere the relief term is, for the same reasons.
    pub check_opening_log_slope: f64,
    /// A check valve's forward drive `S` [Pa] at the iterate this edge was
    /// compiled at, and its band [Pa] from shut to full lift (M49,
    /// docs/DESIGN.md §54). Newton reads it to keep one step from carrying a
    /// fully open disc to shut, where its slope leaves the Jacobian. `None` on
    /// every edge that is not a check valve's outlet.
    pub check_band: Option<CheckBand>,
    /// A cavitating pump's head at the iterate this edge was compiled at, and
    /// how the branch moves with the pump's own suction pressure (M50,
    /// docs/DESIGN.md §55). `None` on every edge that does not leave a pump with
    /// a suction limit and a bubble pressure to read.
    pub pump_suction: Option<PumpSuctionSlope>,
    /// How the edge's flow moves with its UPWIND node's pressure through its
    /// two-phase density (M53, docs/DESIGN.md §58 fork 3). `None` on every edge
    /// whose upwind stream is liquid on both sides of the iterate, which is every
    /// edge of a plant without a line flash.
    pub density_slope: Option<DensitySlope>,
    /// The share of the branch's friction heat booked on the fluid [-]: its
    /// LIQUID's share of the flowing volume on a two-phase edge, `1.0` on every
    /// other (M53, docs/DESIGN.md §58 fork 6). On this engine's datum a liquid's
    /// enthalpy has no pressure term, so throttling heats it by `v·ΔP`; an ideal
    /// gas's enthalpy does not move with pressure, so throttling heats nothing.
    pub heated_share: f64,
    /// A running pump's inlet in two-phase service at the iterate this edge was
    /// compiled at, and the share of its branch its push now is (M54,
    /// docs/DESIGN.md §59). `None` on every edge that does not leave a running
    /// pump whose inlet carries vapour, which is every edge of a plant without a
    /// line flash. How the push moves with the pump's pressure rides on the
    /// edge's `density_slope`, whose two sides recompile this whole branch.
    pub pump_two_phase: Option<PumpTwoPhase>,
    /// The liquid's share of the volume a running compressor draws, in
    /// `[0, 1]` [-] (M92.4b, docs/DESIGN.md §89.8). `None` on every edge that
    /// does not leave one, and on every plant whose streams hold no gas and
    /// liquid together.
    pub compressor_liquid: Option<f64>,
    /// How a valve's flow moves with its two ends' pressures through its
    /// boiling jet, which the branch above holds frozen at the iterate (M62.6c,
    /// docs/DESIGN.md §67.20). `None` on every edge whose valve passes its
    /// stream by the liquid law.
    pub choke: Option<ChokeSlope>,
    /// What a kilogram through this edge counts as in the balance of each of
    /// its ends, `[source, target]` [kg/kg] (M92.3a, docs/DESIGN.md §89.5):
    /// `1.0` at every node but a separator, whose balance is of the GAS each
    /// stream displaces, `v·ρ_gas` with `v` the stream's volume per kilogram
    /// at the drum's pressure (`displaced_gas`).
    pub shares: [f64; 2],
}

/// A choking valve's slope at one iterate (M62.6c, docs/DESIGN.md §67.20):
/// `d ln ṁ / d P` [1/Pa] in each end's column through the jet's effective
/// resistance, `α_eff`, which the branch holds frozen. Choked, the flow stops
/// moving with the downstream pressure, where the frozen branch says it moves
/// as the √-law's — and a Newton step built on that is not a descent direction
/// for the recompiled residual. Newton adds `ṁ·k` to each column, the relief
/// slope's arrangement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChokeSlope {
    /// `∂ ln ṁ/∂P_src` [1/Pa] through `α_eff`.
    pub src: f64,
    /// `∂ ln ṁ/∂P_tgt` [1/Pa] through `α_eff`.
    pub tgt: f64,
}

/// A running pump whose inlet is partly vapour, at one iterate (M54,
/// docs/DESIGN.md §59): it delivers `(1 − M_H(α))·H(Q)`, its whole curve scaled
/// as M50's cavitating pump is, with `M_H` RELAP5's head multiplier
/// (`elements::two_phase_head_multiplier`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PumpTwoPhase {
    /// `α`, the vapour's share of the pump inlet's VOLUME [-], at the pump's own
    /// pressure: `1 − TwoPhaseDensity::liquid_volume_share`.
    pub void_fraction: f64,
    /// `M_H(α)` [-] in `[0, 1]`: the share of its head the vapour took.
    pub head_multiplier: f64,
    /// The pump's own share of the branch after the multiplier, `(α_p, β_p)`
    /// [Pa/(m³/s)², Pa]: `(1 − M_H)·ρ·g·a` and `−(1 − M_H)·ρ·g·h0`, `ρ` the
    /// inlet's mixture density. The pressure it makes at flow `Q` [m³/s] is
    /// `−(α_p·Q|Q| + β_p)`.
    pub pump_branch: QuadraticBranch,
}

/// The line flash a flow solve reads two-phase densities through (M53,
/// docs/DESIGN.md §58 fork 3): the model and the two property seams it needs,
/// borrowed from whichever solver holds them.
///
/// A view is made only by `OwnedLineFlash::view` or as `LIQUID`, and its fields
/// are this crate's (M56): outside it no view can carry one owner's memo beside
/// another's model, thermo or enthalpy. Inside it, rebuilding a view with the
/// memo kept and a seam swapped would break the memo's one assumption
/// (`DensityMemo`), and nothing here does.
#[derive(Clone, Copy)]
pub struct LineFlash<'a> {
    pub(crate) model: &'a dyn LineFlashModel,
    pub(crate) thermo: &'a dyn ThermoModel,
    pub(crate) enthalpy: &'a dyn EnthalpyModel,
    /// The densities these three have already answered (M56, docs/DESIGN.md
    /// §61), where the view is an `OwnedLineFlash`'s; `None` on `LIQUID`, which
    /// answers none.
    memo: Option<&'a RefCell<DensityMemo>>,
}

impl LineFlash<'static> {
    /// Every stream the liquid it was declared — what every caller before M53
    /// compiled against, and what the public entry points without a `_with`
    /// still mean. `NoLineFlash` never reads the two seams beside it.
    pub const LIQUID: LineFlash<'static> = LineFlash {
        model: &crate::line_flash::NoLineFlash,
        thermo: &crate::ConstantThermo,
        enthalpy: &crate::enthalpy::ConstantEnthalpy,
        memo: None,
    };
}

impl LineFlash<'_> {
    /// `LineFlashModel::density` through this view's memo (M56, docs/DESIGN.md
    /// §61): the answer already given for these exact inputs where there is
    /// one, else the model's, remembered. The same bits either way — the model
    /// is a function of its arguments and the memo is keyed on all of them that
    /// can change (`DensityMemo`).
    fn density(
        &self,
        slate: &Slate,
        composition: &Composition,
        liquid_equivalent: Kelvin,
        pressure: Pascal,
    ) -> Result<Option<TwoPhaseDensity>, SimError> {
        let answer = |model: &dyn LineFlashModel| {
            model.density(
                slate,
                composition,
                liquid_equivalent,
                pressure,
                self.thermo,
                self.enthalpy,
            )
        };
        let Some(memo) = self.memo else {
            return answer(self.model);
        };
        if self.model.carries_vapour() && composition.holds_gas_and_liquid(slate) {
            // Read off the stream's table (M92.4d, `DensityTable`), but in the
            // cell where a phase appears or vanishes: flashed, as below.
            let read = self.tabulated(memo, slate, composition, liquid_equivalent, pressure);
            if read.is_some() {
                return Ok(read);
            }
        }
        let key = DensityMemo::key(composition, liquid_equivalent, pressure);
        if let Some(found) = memo.borrow_mut().recall(slate, &key) {
            return Ok(found);
        }
        let density = answer(self.model)?;
        memo.borrow_mut().remember(key, density);
        Ok(density)
    }

    /// A stream of gas and liquid's density at `pressure` off its table (M92.4d,
    /// docs/DESIGN.md §89.10); `None` where the table does not answer.
    ///
    /// Off the coarsest grid whose cell round `pressure` holds one set of phases
    /// from end to end. Every coarse pressure is on the finer grids too, and
    /// every polynomial passes through its nodes, so the density has no step
    /// from cell to cell, from grid to grid, nor into a flashed one.
    fn tabulated(
        &self,
        memo: &RefCell<DensityMemo>,
        slate: &Slate,
        composition: &Composition,
        liquid_equivalent: Kelvin,
        pressure: Pascal,
    ) -> Option<TwoPhaseDensity> {
        let log_pressure = pressure.value().ln();
        if !log_pressure.is_finite() {
            return None;
        }
        let stream = memo.borrow_mut().open_table(
            slate,
            DensityMemo::stream_key(composition, liquid_equivalent),
        );
        TABLE_STEPS.iter().enumerate().find_map(|(grid, step)| {
            let node = |at: i64| -> Option<TableNode> {
                let place = (grid, at);
                if let Some(found) = memo.borrow().tables.node(stream, place) {
                    return found;
                }
                // A grid pressure the flash cannot answer is no node; the
                // question itself is then put to the flash, whose refusal is
                // the caller's.
                let pressure = Pascal((at as f64 * step).exp());
                let answered = self
                    .model
                    .density(
                        slate,
                        composition,
                        liquid_equivalent,
                        pressure,
                        self.thermo,
                        self.enthalpy,
                    )
                    .ok()
                    .flatten()
                    .map(|density| TableNode::new(density, pressure));
                memo.borrow_mut().tables.remember(stream, place, answered);
                answered
            };
            TableNode::read(node, log_pressure / step, pressure)
        })
    }
}

/// The spacings of a density table's pressures, in `ln P` (M92.4d): 0.8 % of the
/// pressure, 1.2 bar at 150; and two finer ones, 73 mbar and 4.6 mbar there, for
/// the cell in which a phase appears or vanishes. A separator's gas stands at
/// its dew point, so its whole outlet line lives in such a cell. Powers of two:
/// a coarse grid's pressures are the finer ones' to the bit.
const TABLE_STEPS: [f64; 3] = [1.0 / 128.0, 1.0 / 2048.0, 1.0 / 32768.0];

/// Which phases a stream holds at a table's pressure: a cubic is drawn only
/// through nodes that agree.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TablePhases {
    Liquid,
    Both,
    Vapour,
}

/// A stream of gas and liquid at one grid pressure, in three numbers that move
/// smoothly with `ln P` (the density itself does so less: the gas's volume goes
/// as `1/P`).
#[derive(Clone, Copy, Debug)]
struct TableNode {
    phases: TablePhases,
    /// `[P·v_gas, v_liquid, q]`: the vapour's volume per kilogram of the whole
    /// stream times the pressure [J/kg], the liquid's volume per kilogram of
    /// the whole [m³/kg], the vapour's share of the mass [-].
    values: [f64; 3],
}

impl TableNode {
    fn new(density: TwoPhaseDensity, pressure: Pascal) -> Self {
        let volume = 1.0 / density.mixture.value();
        let phases = if density.vapour.value() <= 0.0 {
            TablePhases::Liquid
        } else if density.liquid_volume_share <= 0.0 {
            TablePhases::Vapour
        } else {
            TablePhases::Both
        };
        Self {
            phases,
            values: [
                (1.0 - density.liquid_volume_share) * volume * pressure.value(),
                density.liquid_volume_share * volume,
                density.vapour.value() * volume,
            ],
        }
    }

    /// The density at `pressure`, which stands `position` steps up a grid of
    /// `node`s: through the first four round it that hold the same phases,
    /// centred on its cell, else reaching to one side. `None` where its own
    /// cell's ends do not agree, or no four do.
    fn read(
        node: impl Fn(i64) -> Option<Self>,
        position: f64,
        pressure: Pascal,
    ) -> Option<TwoPhaseDensity> {
        let cell = position.floor() as i64;
        let (left, right) = (node(cell)?, node(cell + 1)?);
        if left.phases != right.phases {
            return None;
        }
        [cell - 1, cell, cell - 2].into_iter().find_map(|first| {
            let mut nodes = [left; 4];
            for (at, slot) in (first..).zip(nodes.iter_mut()) {
                *slot = node(at).filter(|found| found.phases == left.phases)?;
            }
            Self::between(&nodes, position - first as f64, pressure)
        })
    }

    /// The density at `pressure`, `offset` steps past the first of four
    /// neighbouring nodes: Lagrange's cubic through each number. `None` where it
    /// leaves the numbers' own range, which the flash then answers.
    fn between(nodes: &[Self; 4], offset: f64, pressure: Pascal) -> Option<TwoPhaseDensity> {
        let (a, b, c, d) = (offset, offset - 1.0, offset - 2.0, offset - 3.0);
        let weights = [
            -b * c * d / 6.0,
            a * c * d / 2.0,
            -a * b * d / 2.0,
            a * b * c / 6.0,
        ];
        let read = |i: usize| -> f64 {
            nodes
                .iter()
                .zip(weights)
                .map(|(node, weight)| node.values[i] * weight)
                .sum()
        };
        let (gas, liquid, share) = match nodes[0].phases {
            TablePhases::Liquid => (0.0, read(1), 0.0),
            TablePhases::Both => (read(0) / pressure.value(), read(1), read(2)),
            TablePhases::Vapour => (read(0) / pressure.value(), 0.0, 1.0),
        };
        let volume = gas + liquid;
        let sound = gas >= 0.0 && liquid >= 0.0 && (0.0..=1.0).contains(&share);
        (sound && volume > 0.0 && volume.is_finite()).then_some(TwoPhaseDensity {
            mixture: KgPerM3(1.0 / volume),
            liquid_volume_share: liquid / volume,
            vapour: KgPerM3(share / volume),
        })
    }
}

/// A pressure of a density table: which of `TABLE_STEPS`, and how many of its
/// steps up.
type GridPlace = (usize, i64);

/// One stream's table: each grid pressure asked, and `None` where the flash had
/// no answer there.
type StreamTable = BTreeMap<GridPlace, Option<TableNode>>;

/// The tables of one solve's streams (M92.4d), found by
/// `DensityMemo::stream_key`.
#[derive(Default)]
struct DensityTables {
    /// Where in `tables` each stream's stands.
    streams: BTreeMap<Vec<u64>, usize>,
    tables: Vec<StreamTable>,
    /// Nodes held, over all of them.
    nodes: usize,
}

/// Nodes a stream's table may carry into the next solve: a stream that never
/// changes while its pressure wanders starts afresh past it.
const TABLE_CARRIED: usize = 256;

impl DensityTables {
    /// `stream`'s table, opened empty or with what `previous` held for it.
    fn open(&mut self, stream: Vec<u64>, previous: &mut Self) -> usize {
        if let Some(at) = self.streams.get(&stream) {
            return *at;
        }
        let carried = previous
            .streams
            .get(&stream)
            .map(|at| std::mem::take(&mut previous.tables[*at]))
            .filter(|table| table.len() <= TABLE_CARRIED)
            .unwrap_or_default();
        self.nodes += carried.len();
        self.tables.push(carried);
        let at = self.tables.len() - 1;
        self.streams.insert(stream, at);
        at
    }

    fn node(&self, table: usize, place: GridPlace) -> Option<Option<TableNode>> {
        self.tables[table].get(&place).copied()
    }

    fn remember(&mut self, table: usize, place: GridPlace, node: Option<TableNode>) {
        if self.nodes < DENSITY_MEMO_CAPACITY && self.tables[table].insert(place, node).is_none() {
            self.nodes += 1;
        }
    }
}

/// The two-phase densities a solver's line flash has answered (M56,
/// docs/DESIGN.md §61), so that a question asked again is not flashed again.
///
/// **Why it pays.** A density is an isenthalpic flash — a bisection whose every
/// step is an isothermal flash with a bisection of its own — and a solve asks
/// for the same one many times over: three per two-phase edge per compile (the
/// iterate and the density slope's two sides), every edge leaving one node at
/// that node's pressure, and the pump-inlet search re-reading its inflow's
/// upwind node, whose pressure it holds. Measured over 1 000 ticks on the game
/// solver: `flashing_rundown` asked 185 a tick, a third of them new within a
/// solve; `pump_gas_lock`, settled, 695 a tick and 6 052 new in the whole run.
///
/// **Why it moves no bit.** `LineFlashModel::density` is a function of its
/// arguments. The model, the thermo and the enthalpy are the owning
/// `OwnedLineFlash`'s, fixed for its life, and a view's fields are this
/// crate's, so outside it no other trio can read this memo (`LineFlash`); the
/// slate is compared on every
/// recall and a different one empties the memo; the rest — composition,
/// liquid-equivalent temperature, pressure — is the key, bit for bit. An `Err`
/// is never remembered, so it is raised again.
///
/// **Bounded by two solves.** Entries go to the current solve's map; at each
/// solve's start it becomes the previous one and the one before is dropped.
/// A recall from the previous map is copied into the current one, so a settled
/// plant — whose solves ask the same questions tick after tick — keeps them,
/// and a moving one forgets what it stopped asking. A map holds at most
/// `DENSITY_MEMO_CAPACITY` entries; past that the answer is computed and not
/// kept. Never iterated (rule 3): looked up, inserted, cleared.
#[derive(Default)]
pub struct DensityMemo {
    /// The slate the entries were answered on.
    slate: Option<Slate>,
    current: BTreeMap<Vec<u64>, Option<TwoPhaseDensity>>,
    previous: BTreeMap<Vec<u64>, Option<TwoPhaseDensity>>,
    /// The mixed streams' tables, kept for two solves as the answers are. A
    /// node is the model's own answer at a pressure fixed by the grid, so what
    /// a table reads does not depend on what was asked of it before.
    tables: DensityTables,
    previous_tables: DensityTables,
}

/// Entries one solve's map may hold (M56). Far above what a solve asks — at
/// most 122 new questions in one solve over the corpus — so it bounds the
/// memory of a solve that iterates to its cap rather than shaping any answer.
const DENSITY_MEMO_CAPACITY: usize = 4096;

impl DensityMemo {
    /// The key: every bit of the composition, the liquid-equivalent temperature
    /// and the pressure.
    fn key(composition: &Composition, liquid_equivalent: Kelvin, pressure: Pascal) -> Vec<u64> {
        let mut key = Self::stream_key(composition, liquid_equivalent);
        key.push(pressure.value().to_bits());
        key
    }

    /// The key without the pressure: one stream, whose table spans them.
    fn stream_key(composition: &Composition, liquid_equivalent: Kelvin) -> Vec<u64> {
        let mut key: Vec<u64> = composition
            .fractions()
            .iter()
            .map(|fraction| fraction.to_bits())
            .collect();
        key.push(liquid_equivalent.value().to_bits());
        key
    }

    /// Starts a solve: the current map becomes the previous one.
    fn begin_solve(&mut self) {
        self.previous = std::mem::take(&mut self.current);
        self.previous_tables = std::mem::take(&mut self.tables);
    }

    /// Empties everything where `slate` is not the one the entries were
    /// answered on; whether it was.
    fn on_slate(&mut self, slate: &Slate) -> bool {
        if self.slate.as_ref() == Some(slate) {
            return true;
        }
        *self = Self {
            slate: Some(slate.clone()),
            ..Self::default()
        };
        false
    }

    /// Where in `tables` the table of `stream` stands.
    fn open_table(&mut self, slate: &Slate, stream: Vec<u64>) -> usize {
        self.on_slate(slate);
        self.tables.open(stream, &mut self.previous_tables)
    }

    /// The answer already given for `key` on `slate`, if any.
    fn recall(&mut self, slate: &Slate, key: &[u64]) -> Option<Option<TwoPhaseDensity>> {
        if !self.on_slate(slate) {
            return None;
        }
        if let Some(found) = self.current.get(key) {
            return Some(*found);
        }
        let found = *self.previous.get(key)?;
        self.remember(key.to_vec(), found);
        Some(found)
    }

    fn remember(&mut self, key: Vec<u64>, density: Option<TwoPhaseDensity>) {
        if self.current.len() < DENSITY_MEMO_CAPACITY {
            self.current.insert(key, density);
        }
    }
}

/// A flow solver's own line flash (M53, docs/DESIGN.md §58 fork 3): the boxes
/// `LineFlash` borrows. The engine holds another instance of the same model
/// for its sweep; the loader builds both from one `[fidelity] line_flash`.
pub struct OwnedLineFlash {
    model: Box<dyn LineFlashModel>,
    thermo: Box<dyn ThermoModel>,
    enthalpy: Box<dyn EnthalpyModel>,
    /// What these three have answered (M56): private, with them, so that it
    /// can only ever hold their answers.
    memo: RefCell<DensityMemo>,
}

impl OwnedLineFlash {
    pub fn new(
        model: Box<dyn LineFlashModel>,
        thermo: Box<dyn ThermoModel>,
        enthalpy: Box<dyn EnthalpyModel>,
    ) -> Self {
        Self {
            model,
            thermo,
            enthalpy,
            memo: RefCell::default(),
        }
    }

    /// The borrowed view every compile reads.
    pub fn view(&self) -> LineFlash<'_> {
        LineFlash {
            model: self.model.as_ref(),
            thermo: self.thermo.as_ref(),
            enthalpy: self.enthalpy.as_ref(),
            memo: Some(&self.memo),
        }
    }

    /// Called at the start of every solve: the memo's last solve becomes its
    /// previous one (`DensityMemo`).
    pub fn begin_solve(&self) {
        self.memo.borrow_mut().begin_solve();
    }
}

impl Default for OwnedLineFlash {
    /// `LineFlash::LIQUID`, owned.
    fn default() -> Self {
        Self::new(
            Box::new(crate::line_flash::NoLineFlash),
            Box::new(crate::ConstantThermo),
            Box::new(crate::enthalpy::ConstantEnthalpy),
        )
    }
}

/// A two-phase edge's flow on either side of its upwind node's pressure (M53,
/// docs/DESIGN.md §58 fork 3): the branch recompiled at the density the stream
/// has `delta` above and below the iterate.
///
/// **Why the solvers need it — measured, not argued.** The density falls by an
/// order of magnitude within a fraction of a bar below the bubble pressure, and
/// a branch compiled at one iterate's density holds it frozen: Newton then
/// walks the bubble pressure as a fixed point on the density (50 iterations a
/// tick, its cap, on M53's spike) and the game solver cycles across it (two
/// states, 2 495 times each). With this slope in both, 9 and 13. It is M50's
/// `suction_share` arrangement, for the upwind node instead of the pump's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensitySlope {
    /// The node whose pressure moves the density: the edge's upwind end.
    pub upwind: NodeId,
    /// `(ρ, branch)` at the upwind pressure plus `delta`.
    pub above: (f64, QuadraticBranch),
    /// `(ρ, branch)` at the upwind pressure minus `delta`.
    pub below: (f64, QuadraticBranch),
    /// The half-width of the central difference [Pa].
    pub delta: f64,
    /// Set on a running pump's outlet (A26, docs/DESIGN.md §61.6): `share`
    /// then differentiates the branch's coefficients rather than its flows.
    pub pump: Option<PumpOutletSlope>,
}

/// A two-phase pump's outlet at the iterate (A26, docs/DESIGN.md §61.6): what
/// `DensitySlope::share` needs to differentiate it by the chain rule.
///
/// **Why not the flows' central difference — measured.** The pump is a lever:
/// on M54.1's plant at 120.9 °C into 3 bar, a pascal at its inlet moves its
/// head `β` by 27 through the vapour its suction offers, so ±100 Pa at the
/// inlet is ±2 700 Pa of drive across a branch that sits at zero flow — the
/// answer there, the disc behind it shut. The flows' secant over that span is
/// the √-law's, 10 to 50 times shallower than the slope at the iterate, and
/// Newton crawled 6.5% an iteration to its cap of 50. Differencing `α`, `β` and
/// the offered density instead and carrying them through the branch's own
/// analytic slope, as M50's `suction_share` does for a cavitating pump, is the
/// slope at the iterate: within the difference's own error of a 1e-3 Pa one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PumpOutletSlope {
    /// The density [kg/m³] the iterate's flow carries: the suction's offer
    /// forward, the discharge's backward.
    pub rho: f64,
    /// The iterate's branch.
    pub branch: QuadraticBranch,
    /// The density [kg/m³] the suction offers at the inlet's pressure plus
    /// `delta` — the liquid's where it does not boil there.
    pub offer_above: f64,
    /// The same at the inlet's pressure minus `delta`.
    pub offer_below: f64,
}

/// The half-width [Pa] of a density slope's central difference. Small against
/// the bar or so over which a flashing stream's density moves, large against
/// `eps_dp`; across the bubble pressure it straddles the kink, which is what
/// the spike needed (a one-sided difference there is zero on the liquid side).
pub const DENSITY_SLOPE_DELTA: f64 = 100.0;

impl DensitySlope {
    /// `∂ṁ/∂P_upwind` [kg/(s·Pa)] through the density alone, at drop `dp`.
    pub fn share(&self, dp: f64, eps: f64) -> f64 {
        if let Some(pump) = self.pump {
            // Chain rule through `ṁ = ρ·Q(dp; α, β)`, `Q = √(dp − β)/√α`
            // regularised (`QuadraticBranch::flow`), each coefficient's slope a
            // central difference over the two sides; `suction_share`'s form.
            let span = 2.0 * self.delta;
            let dalpha = (self.above.1.alpha - self.below.1.alpha) / span;
            let dbeta = (self.above.1.beta - self.below.1.beta) / span;
            let q = pump.branch.flow(dp, eps);
            let dq_ddp = pump.branch.flow_ddp(dp, eps);
            // Backward, the flow carries the discharge's liquid, which the
            // inlet's pressure does not move (`compile_edge_at`).
            let drho = if dp - pump.branch.beta >= 0.0 {
                (pump.offer_above - pump.offer_below) / span
            } else {
                0.0
            };
            return pump.rho * (-dq_ddp * dbeta - q * dalpha / (2.0 * pump.branch.alpha))
                + q * drho;
        }
        let (rho_above, above) = self.above;
        let (rho_below, below) = self.below;
        (rho_above * above.flow(dp, eps) - rho_below * below.flow(dp, eps)) / (2.0 * self.delta)
    }
}

/// A cavitating pump's outlet branch at one iterate (M50, docs/DESIGN.md §55).
///
/// The pump delivers `φ·H(Q)`, so the branch's pump share is `φ·ρ·g·a` in `α`
/// and `−φ·ρ·g·h0` in `β`, both frozen at the compile iterate's `φ`. The two
/// slopes are what that freezing hides: how `α` and `β` move with the pressure
/// at the pump's own node, through `φ(NPSHa)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PumpSuctionSlope {
    /// Net positive suction head available [m] at the iterate.
    pub npsh_available: f64,
    /// `φ`, the share of the curve's head delivered, in `[0, 1]`.
    pub head_fraction: f64,
    /// `∂α/∂P_src` [Pa/(m³/s)² per Pa].
    pub dalpha_dp: f64,
    /// `∂β/∂P_src` [Pa/Pa], never positive: more suction, more head.
    pub dbeta_dp: f64,
    /// `σ = NPSHa/NPSH3` at the iterate (dimensionless).
    pub sigma: f64,
    /// `dσ/dP_src` [1/Pa]: `1/(ρ·g·NPSH3)`.
    pub dsigma_dp: f64,
    /// The whole curve's shut-off head as a pressure, `ρ·g·h0` [Pa].
    pub shutoff_head: f64,
}

/// Where a check valve stands in its band (M49, docs/DESIGN.md §54).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckBand {
    /// Forward drive across the disc's branch, `S = dp − β` [Pa].
    pub drive: f64,
    /// Drive at full lift [Pa]; shut at `S ≤ 0`.
    pub full_open: f64,
}

impl CompiledEdge {
    /// What a kilogram through this edge counts as in `node`'s own balance,
    /// `node` being one of its ends (`shares`).
    pub fn share_at(&self, node: NodeId) -> f64 {
        if node == self.src {
            self.shares[0]
        } else {
            self.shares[1]
        }
    }

    /// The edge's conductance `dṁ/d(P_src − P_tgt)` [kg/(s·Pa)] at drop `dp`:
    /// the frozen branch's `ρ·dQ/ddp`, plus a check valve's opening share `ṁ·k`
    /// (docs/DESIGN.md §33). The ONE owner of that sum, read by Newton's
    /// assembly and by the game solver's node step, group step and grouping
    /// alike, so the two fidelities cannot differentiate a check valve two ways.
    ///
    /// The share is added only when nonzero, so every edge that is not a check
    /// valve inside its band returns `ρ·dQ/ddp` bit for bit. The game solver
    /// NEEDS it, which the relief term's history did not predict: a check valve
    /// sits inside its band in ordinary running, its opening moves with its
    /// own drop, and a node step on the frozen slope overshoots by the ratio of
    /// the two — about three on the M30 fixture, which diverged at tick 959.
    /// A choking valve's share of the slope of `node`'s balance [kg/(s·Pa)],
    /// signed as `conductance` is — `∂ṁ/∂P_src` at the source, `−∂ṁ/∂P_tgt` at
    /// the target — through the jet's frozen resistance (`ChokeSlope`, M62.6c,
    /// docs/DESIGN.md §67.20). `0.0` on every other edge and node. The game
    /// solver's node step reads it; Newton's assembly takes both columns.
    pub fn choke_share(&self, node: NodeId, dp: f64, eps: f64) -> f64 {
        let Some(choke) = self.choke else {
            return 0.0;
        };
        let mdot = self.rho * self.branch.flow(dp, eps);
        if node == self.src {
            mdot * choke.src
        } else if node == self.tgt {
            -mdot * choke.tgt
        } else {
            0.0
        }
    }

    pub fn conductance(&self, dp: f64, eps: f64) -> f64 {
        let frozen = self.rho * self.branch.flow_ddp(dp, eps);
        if self.check_opening_log_slope == 0.0 {
            return frozen;
        }
        let opening_share = self.rho * self.branch.flow(dp, eps) * self.check_opening_log_slope;
        if opening_share != 0.0 {
            frozen + opening_share
        } else {
            frozen
        }
    }

    /// The share of `∂ṁ/∂P_src` [kg/(s·Pa)] that a cavitating pump's head adds
    /// to the edge's `conductance` (M50, docs/DESIGN.md §55): the pump's head
    /// moves with the pressure at its own node, which is this edge's SOURCE
    /// alone, so — like a relief valve's opening — it belongs in the source's
    /// column only. `0.0` on every other edge.
    ///
    /// From `Q = s(dp − β)/√α`: `∂Q/∂β = −dQ/d(dp)` and `∂Q/∂α = −Q/(2α)`. The
    /// ONE owner of that sum, read by Newton's assembly and by the game solver's
    /// node step and group step alike: a pump in partial cavitation moves its
    /// flow many times harder with its suction than its frozen conductance says,
    /// and a node step without it overshoots, as a check valve's did (§33).
    /// The density slope's share of `∂ṁ/∂P` [kg/(s·Pa)] at `node`, or `0.0`
    /// when `node` is not this edge's two-phase upwind end (M53,
    /// docs/DESIGN.md §58 fork 3). Read by Newton's assembly and by the game
    /// solver's node and group steps alike, so the fidelities cannot
    /// differentiate a flashing edge two ways.
    pub fn density_share(&self, node: NodeId, dp: f64, eps: f64) -> f64 {
        match self.density_slope {
            Some(slope) if slope.upwind == node => slope.share(dp, eps),
            _ => 0.0,
        }
    }

    pub fn suction_share(&self, dp: f64, eps: f64) -> f64 {
        let Some(s) = self.pump_suction else {
            return 0.0;
        };
        if s.dalpha_dp == 0.0 && s.dbeta_dp == 0.0 {
            return 0.0;
        }
        let dq_ddp = self.branch.flow_ddp(dp, eps);
        let q = self.branch.flow(dp, eps);
        self.rho * (-dq_ddp * s.dbeta_dp - q * s.dalpha_dp / (2.0 * self.branch.alpha))
    }
}

/// Boundary classification of the graph's nodes for one solve: which nodes pin
/// pressure, which are free unknowns, and the deterministic cold-start seed.
///
/// The anchored set is NOT here, and that ordering is load-bearing since M5.2:
/// anchoring needs the compiled edges, compiling a gas edge needs a pressure to
/// evaluate ρ(P,T) at, and that pressure needs the cold seed. `prepare` owns
/// the resulting three-step order so neither solver can get it wrong.
#[derive(Clone)]
pub struct Classification {
    /// Pinned pressures [Pa] for fixed nodes (Source/Sink/Atmosphere, a WET
    /// Tank, a Column).
    pub fixed: BTreeMap<NodeId, f64>,
    /// Free node ids (Junction/Pump/Valve/Vessel, a STARVED Tank), ascending —
    /// deterministic order. A capacitive vessel is FREE: its pressure is an
    /// unknown the solve determines, it is simply an unknown with an equation of
    /// its own. So is a starved tank (M24, docs/DESIGN.md §28 fork 2).
    pub free: Vec<NodeId>,
    /// Free nodes carrying a term of their own in their own residual, ascending.
    /// A subset of `free`: a vessel's `(C, Pⁿ)`, or a starved tank's supply.
    pub capacitive: BTreeMap<NodeId, Capacitance>,
    /// Deterministic cold-start pressure seed: mean of the fixed pressures, or
    /// P_ATM when the network has no fixed node at all.
    ///
    /// A capacitive node never falls back to it — its own `Pⁿ` is a better cold
    /// start and always exists — which also keeps a closed gas system, where
    /// there are no fixed pressures to average, off a mean of an empty set.
    pub cold: f64,
}

/// Everything both solvers need before their first iteration, built in the one
/// order that is consistent (see `Classification`).
#[derive(Clone)]
pub struct Prepared {
    pub classes: Classification,
    /// Edges compiled at the seeded pressures. Both solvers RECOMPILE this each
    /// iteration (`compile_edges`) so a gas edge's frozen density coefficient
    /// tracks the pressure iterate; only `anchored` is computed once, from this
    /// first compile, so the anchored set cannot flap mid-solve.
    pub compiled: BTreeMap<EdgeId, CompiledEdge>,
    /// (Fixed ∪ capacitive) ∪ free-reachable-from-those-via-conducting-edges.
    /// Free nodes NOT in this set are floating (indeterminate pressure); their
    /// incident edges carry zero. A capacitive node is always in it, with or
    /// without a conducting path to a reservoir.
    pub anchored: BTreeSet<NodeId>,
    /// Seeded pressures: fixed pinned, free warm-started, else `Pⁿ` for a
    /// capacitive node and the cold mean for any other; floating free
    /// warm-started or at `P_ATM`.
    pub pressures: BTreeMap<NodeId, f64>,
}

/// Every Pump/Valve/Furnace/Cooler/HeatExchanger node must have one inlet and
/// one outlet edge — but for two different reasons, which is worth keeping straight:
///
/// - **Pump/Valve (F6):** a *hydraulic* constraint. Their characteristic folds
///   into the single outlet edge (`compile_edge`'s fold-at-source convention),
///   which is only well defined when there is exactly one of each.
/// - **Furnace/Cooler:** a *process* constraint. Their duty heats or cools "the
///   stream through it", and that phrase only names something with one defined
///   process stream. The mixing formula would happily average N inlets, so
///   nothing numerical forces this — it is rejected because a branched heater
///   means the scenario author meant something the model does not represent.
/// - **HeatExchanger:** the same process constraint, per SIDE. "The stream
///   through this side" is what the ΔT-effectiveness model transfers heat
///   between, and a branched side would leave `C_min` naming nothing definite.
/// - **Column:** the ONE unit that is not 1-in-1-out. It needs exactly one feed
///   (inlet) but exactly `draws.len()` outlets, one per draw. `ṁ_drawᵢ = splitᵢ
///   · ṁ_feed` names one definite feed stream to split; two feeds would leave
///   "the feed's boiling range" ambiguous, and a draw with no outlet edge would
///   silently drop `splitᵢ · ṁ_feed` and break mass conservation. A cascade
///   column with a steam inlet (M62.6, docs/DESIGN.md §67.18) has two inlets:
///   the steam enters its own stage and is never part of the feed.
pub fn validate_degrees(graph: &PlantGraph) -> Result<(), SimError> {
    for nid in graph.node_ids() {
        let node = graph.node(nid);
        let inc = graph.incident(nid);
        let n_in = inc.iter().filter(|(_, _, incoming)| *incoming).count();
        let n_out = inc.len() - n_in;
        let expected: Option<(usize, usize)> = match &node.kind {
            NodeKind::Pump { .. }
            | NodeKind::Valve { .. }
            // A relief valve is hydraulically a valve: its characteristic folds
            // into its single outlet edge, so exactly one of each is what makes
            // the fold well defined.
            | NodeKind::ReliefValve { .. }
            // So is a check valve, for the same reason.
            | NodeKind::CheckValve { .. }
            | NodeKind::Furnace { .. }
            | NodeKind::Cooler { .. }
            | NodeKind::WaterCooler { .. }
            | NodeKind::CoilCell { .. }
            // A reactor is the furnace's process constraint too: "the stream it
            // converts" names one definite feed, so it is 1-in-1-out.
            | NodeKind::Reactor { .. }
            // A catalyst bed is hydraulically a furnace too, and its residence
            // time is "the" feed's flow (docs/DESIGN.md §62.1).
            | NodeKind::BedReactor { .. }
            // A bed's hydrogen pass is hydraulically a furnace too (M59.1), and
            // a compressor folds into its one outlet as a pump does.
            | NodeKind::BedHydrogen { .. }
            | NodeKind::Compressor { .. }
            | NodeKind::HeatExchanger => Some((1, 1)),
            // One feed, one outlet per draw. The feed is stored INTO the column
            // and each draw OUT of it (the loader enforces the direction), so the
            // graph-direction in/out counts are exactly (1, N).
            // A pumparound loop adds a pipe out and one back (M72.2), a
            // relief its line's pipe out (M75.3.2).
            NodeKind::Column { draws, cascade, .. } => {
                let loops = cascade
                    .as_ref()
                    .map_or(0, |spec| spec.loops.iter().filter(|l| !l.line.is_empty()).count());
                let relief = usize::from(graph.column_relief(nid).is_some());
                // Its make-up gas's supply in (M94, §92), and its drum's vent
                // out, that gas's or its off-gas's (M95.1, §94).
                let gas = usize::from(graph.column_make_up_gas(nid).is_some());
                let vent = usize::from(graph.drum_vent(nid).is_some());
                Some((
                    1 + usize::from(cascade.as_ref().is_some_and(|spec| spec.steam.is_some()))
                        + loops
                        + gas,
                    draws.len() + loops + relief + vent,
                ))
            }
            _ => None,
        };
        if let Some((want_in, want_out)) = expected {
            if n_in != want_in || n_out != want_out {
                return Err(SimError::Numerical(format!(
                    "{} ({:?}) must have exactly {want_in} inlet + {want_out} outlet edge(s), \
                     has {n_in} in / {n_out} out",
                    node.name, nid
                )));
            }
        }
    }
    Ok(())
}

/// An all-vapour stream's `γ = cp/cv` [-] as an ideal gas: each member's
/// vapour heat capacity (its liquid's where it declares none) and `cv = cp −
/// R/M`, mass-weighted — what sizes a valve's or a hole's choke on a plant
/// that boils (`vapour_inlet`), and a column's relief (M75.3, docs/DESIGN.md
/// §80.5). Not checked here: a caller refuses a `γ` not above one.
pub(crate) fn vapour_gamma(slate: &Slate, composition: &Composition) -> f64 {
    let (mut cp, mut cv) = (0.0, 0.0);
    for (i, w) in composition.fractions().iter().enumerate() {
        let member = slate.get(i);
        let cp_vapour = member.cp_vapour.unwrap_or(member.cp).value();
        cp += w * cp_vapour;
        cv += w * (cp_vapour - R_GAS / member.molar_mass.value());
    }
    cp / cv
}

/// Pinned pressure for a fixed node, or None if the node is free.
pub fn fixed_pressure(node: &Node, slate: &Slate) -> Option<f64> {
    match &node.kind {
        NodeKind::Source { pressure, .. } => Some(pressure.value()),
        NodeKind::Sink { pressure, .. } => Some(pressure.value()),
        NodeKind::Atmosphere => Some(P_ATM.value()),
        // The density is `TankState`'s own (`TankState::density`) rather than
        // computed here, so the level this head is built on and the level a
        // control loop measures are the same number by construction (M8.2).
        //
        // A WET tank. One the solve would draw past empty is classified STARVED
        // instead, before this is asked (`classify`, M24, docs/DESIGN.md §28).
        NodeKind::Tank(t) => Some(t.bottom_pressure(slate).value()),
        // A column runs on pressure control: its operating pressure is pinned,
        // exactly like a Source/Sink/Tank, so the feed edge is an ordinary
        // pressure-driven edge into a fixed node and the draws (fixed→fixed) never
        // enter the Jacobian (DESIGN §5).
        // Its condenser's running pressure, where it declares one (M75.1,
        // docs/DESIGN.md §80.1): the last tick's, as every pin here.
        NodeKind::Column {
            pressure, cascade, ..
        } => {
            Some(refinery_core::graph::running_column_pressure(*pressure, cascade.as_ref()).value())
        }
        // Furnaces, coolers and reactors pin no pressure: all are hydraulically
        // pass-throughs, so they are free nodes whose pressure the network
        // determines. A reactor is hydraulically a furnace (DESIGN §5).
        //
        // A VESSEL is free too, and that is the point of it: a holdup that pinned
        // its pressure would be the rejected explicit scheme (DESIGN §3a fork 2).
        // Its inventory enters through `capacitance` instead, as a term in its own
        // residual — so it is an ANCHOR without being FIXED, which is a
        // distinction this file did not have to make before.
        NodeKind::Pump { .. }
        | NodeKind::Valve { .. }
        | NodeKind::ReliefValve { .. }
        | NodeKind::CheckValve { .. }
        | NodeKind::Junction
        | NodeKind::Furnace { .. }
        | NodeKind::Cooler { .. }
        | NodeKind::WaterCooler { .. }
        | NodeKind::CoilCell { .. }
        | NodeKind::Reactor { .. }
        | NodeKind::BedReactor { .. }
        | NodeKind::BedHydrogen { .. }
        | NodeKind::Compressor { .. }
        | NodeKind::Vessel(_)
        | NodeKind::Separator(_)
        | NodeKind::HeatExchanger => None,
    }
}

/// The capacitive state of a node that stores mass against pressure, or `None`
/// for every node that does not.
///
/// The counterpart of `fixed_pressure`, and the two are mutually exclusive by
/// construction: a node either pins a pressure, carries a capacitance, or is a
/// zero-volume algebraic junction. Together they are the three node classes
/// DESIGN §3a fork 2 unifies — `C → 0` is the junction, `C → ∞` the reservoir.
pub fn capacitance(node: &Node, slate: &Slate) -> Option<Capacitance> {
    match &node.kind {
        NodeKind::Vessel(vessel) => Some(Capacitance::Vessel {
            c: vessel.capacitance(slate),
            p_prev: vessel.pressure(slate).value(),
        }),
        // Its gas space's; what the streams bring counts by the gas it
        // displaces (`displaced_gas`, M92.3a, docs/DESIGN.md §89.5).
        NodeKind::Separator(drum) => Some(Capacitance::Vessel {
            c: drum.capacitance(),
            p_prev: drum.contents.pressure.value(),
        }),
        // A consuming hydrogen pass (M59.2, docs/DESIGN.md §64.11) at a rate
        // above zero. At zero — its first tick, or a bed that reacted nothing —
        // it is the plain zero-volume pass, term and all.
        NodeKind::BedHydrogen {
            consumption: Some(consumption),
            ..
        } if consumption.rate > 0.0 => Some(Capacitance::Consumed {
            rate: consumption.rate,
        }),
        _ => None,
    }
}

/// One free node's own term in its own mass balance.
///
/// Three forms: the second is M24's (docs/DESIGN.md §28 fork 2), the third
/// M59.2's (§64.11). All enter
/// the residual through `accumulation` and nowhere else, so the sites that
/// assemble a residual — Newton's `assemble`, the Simple sweep, its grading, its
/// group correction and its per-node trial — needed no second list to keep in
/// step: a starved tank is one more entry in `Classification::capacitive`.
#[derive(Debug, Clone, Copy)]
pub enum Capacitance {
    /// A capacitive vessel.
    Vessel {
        /// `C = dm/dP` [kg/Pa], exact at the vessel's start-of-tick `T` and `M̄`.
        c: f64,
        /// `Pⁿ` [Pa]: the pressure the START-OF-TICK inventory implies, `mⁿ/C`.
        ///
        /// A fact about the state, never a warm start and never the cold seed —
        /// the accumulation term measures `m(P) − mⁿ` from here, so seeding a
        /// vessel anywhere else would make the step integrate from a mass it
        /// never held.
        p_prev: f64,
    },
    /// A STARVED tank: one that would have been drawn past empty this tick, and
    /// is solved instead as a free node supplying everything it holds.
    ///
    /// **Not an anchor**, unlike a vessel: its term is a constant, so its
    /// equation says nothing about its own pressure. A starved tank with no
    /// other pressure reference in its subnetwork floats and its edges carry
    /// zero — which is right, because nothing is driving them (§28 gate 10).
    /// `base_anchors` is where that is decided.
    Starved {
        /// `m/dt` [kg/s] (`starved_supply`): the whole start-of-tick inventory,
        /// delivered over the tick.
        supply: f64,
        /// The bottom pressure [Pa] the tank would pin at while wet, `P_ATM +
        /// ρgh(m)`. Only a SEED, used when neither the previous pass nor the
        /// warm start has a value — it never reaches the residual.
        p_pinned: f64,
    },
    /// A hydrogen pass whose bed CONSUMES what flows through it (M59.2,
    /// docs/DESIGN.md §64.11): a sink `rate · P` at its own pressure.
    ///
    /// **Not an anchor**, like a starved tank: a sink proportional to the
    /// pressure would pin a node it alone held at zero, which is a pressure the
    /// plant does not determine. A pass is anchored through its loop's vessel.
    /// Linear in `P`, so it vanishes as the pass's pressure goes to zero — a
    /// starved loop has a solution (§64.6) — and its slope `−rate` only
    /// strengthens the node's diagonal, as a vessel's does.
    Consumed {
        /// `rate` [kg/(s·Pa)]: the last tick's demand over the pressure its
        /// reaction ran at (`HydrogenConsumption::rate`). Positive.
        rate: f64,
    },
}

/// The supply a starved tank delivers [kg/s]: its start-of-tick inventory over
/// one tick. The single expression the classification and the solve's report
/// share, so the rate the solve used and the rate it reports cannot differ.
pub fn starved_supply(tank: &TankState, dt: Seconds) -> f64 {
    tank.mass.value() / dt.value()
}

/// A free node's own term in its own residual [kg/s], and its derivative w.r.t.
/// that node's pressure.
///
/// **A vessel:** the accumulation term `−C·(P − Pⁿ)/dt` and its derivative `−C/dt`.
///
/// **A starved tank:** `+m/dt` and a slope of exactly zero. The supply is mass
/// ENTERING the network at that node — the sign follows the residual's
/// convention below — and it does not depend on the pressure, because a tank
/// that is empty by the end of the tick delivers what it held whatever its
/// pressure. The zero slope leaves the node's diagonal to its branches, so a
/// starved tank is conditioned exactly like a junction.
///
/// **A consuming hydrogen pass** (M59.2): `−rate·P` and `−rate`, mass leaving
/// the network at the pass in proportion to its pressure.
///
/// Lives HERE, in the shared file, rather than in either solver: it is the same
/// term in the same residual, and both fidelities must inherit it from one
/// definition or I5 stops meaning anything. Newton adds it to `R_i` and to the
/// Jacobian diagonal; the Simple sweep adds it to `imbalance` and to `g_sum`,
/// where `C/dt` is the diagonal preconditioning it already performs.
///
/// The sign follows the residual's convention, `R = Σ ṁ_in − Σ ṁ_out`: mass
/// accumulating in the vessel is mass that did NOT leave, so it subtracts. The
/// derivative is strictly negative, which is why a capacitive diagonal strictly
/// improves the conditioning of `J = −L` rather than merely preserving it.
#[inline]
pub fn accumulation(cap: &Capacitance, pressure: f64, dt: f64) -> (f64, f64) {
    match *cap {
        Capacitance::Vessel { c, p_prev } => (-c * (pressure - p_prev) / dt, -c / dt),
        Capacitance::Starved { supply, .. } => (supply, 0.0),
        // Mass LEAVING the network at the pass: it subtracts.
        Capacitance::Consumed { rate } => (-rate * pressure, -rate),
    }
}

/// The convergence test both fidelities stop on, per node:
///
/// ```text
/// |R_n|  <  tol_abs + tol_rel · scale_n
/// scale_n = max over node n's incident ACTIVE edges of |ṁ_e|   [kg/s]
/// ```
///
/// **The scale is the node's own traffic, not the network's** (M9.2, DESIGN §11).
/// Until M9.2 both solvers compared `‖R‖_∞` against `tol_abs + tol_rel·max_e|ṁ_e|`
/// over the WHOLE graph, so the error budget granted to any one node was set by
/// the largest pipe anywhere in the plant — a quantity with no relation to the
/// equation being graded. DESIGN §3 has specified "relative mass-imbalance per
/// node" since M1; this is the code catching up with it.
///
/// `scale_n ≤ throughput` for every node, so this criterion is **never looser**
/// than the one it replaces, at any node of any plant. The rejected alternative
/// is `Σ_e |ṁ_e|` — the textbook scaled residual — which is looser at any node
/// with more than one live edge and would have let some plants stop earlier than
/// they do today.
///
/// **A vessel's accumulation is deliberately NOT in the scale**, which sharpens
/// the exclusion `assemble` already documents for `throughput`: it is measured
/// against the network's mass flow, not added to it. Including `|−C·ΔP/dt|` would
/// hand `relief_blowdown` a bar twice as loose on the one node whose convergence
/// is driven by that very term.
///
/// The consequence to know: on a dead leg every incident flow is ~0, so the bar
/// collapses to `tol_abs`. That is the intended tightening — a shut branch is
/// exactly where the old rule was slackest.
///
/// **It is very nearly free, measured rather than predicted.** Across 6 000 ticks
/// of all fourteen shipped scenarios the worst iteration count per tick moves on
/// ONE plant, `tank_level_control`, from 3 to 4, and nowhere else; twelve of the
/// fourteen stay byte-identical. Nor does it push any generated plant into `Err`:
/// the reachability harnesses in `tests/invariants.rs` report identical
/// convergence counts either side of the change (chains 238/300, gas 202/205
/// Newton and 187/205 Simple, psv chains 196/400).
///
/// Returns `(‖R‖_∞ [kg/s], converged)`. The reported residual is unchanged: it is
/// still the worst absolute node imbalance, because that is what a diagnostic in
/// kg/s should say.
pub fn grade_nodes(
    residual_and_scale: impl IntoIterator<Item = (f64, f64)>,
    tol_abs: f64,
    tol_rel: f64,
) -> (f64, bool) {
    let mut worst = 0.0f64;
    let mut converged = true;
    for (residual, scale) in residual_and_scale {
        worst = worst.max(residual.abs());
        converged = converged && meets_node_bar(residual, scale, tol_abs, tol_rel);
    }
    (worst, converged)
}

/// One node's half of `grade_nodes`: does a residual `R_n` [kg/s] at a node whose
/// own traffic is `scale_n` [kg/s] meet the bar? Split out so that the game
/// fidelity's group correction (M21.1, DESIGN §25 fork 3) skips a group on
/// literally the test the solve stops on, rather than on a copy of it that could
/// drift — "no new constant" is only true if it is the same code.
pub fn meets_node_bar(residual: f64, scale: f64, tol_abs: f64, tol_rel: f64) -> bool {
    residual.abs() < tol_abs + tol_rel * scale
}

/// Compile one edge into its series branch. The device (if any) at the edge's
/// SOURCE node folds into this outlet edge, per the fold-at-source convention.
///
/// **The transport density is evaluated at the UPWIND node's STATE** — its
/// pressure iterate and its temperature (docs/DESIGN.md §3a). For a liquid this
/// is inert — `density_at` ignores both
/// arguments, so every pre-M5.2 network compiles to bit-identical numbers — but
/// for gas ρ = P·M̄/(R·T) and `P` is the unknown the solve is looking for.
/// Recompiling each iteration at the current iterate is frozen-coefficient
/// Newton: dρ/dP is omitted from the Jacobian, so convergence near the root is
/// linear rather than quadratic, but the fixed point reached is the *consistent*
/// one, which a previous-tick density would not be.
///
/// **Upwind is the higher-pressure endpoint**, and the convention is
/// well-conditioned rather than merely convenient: when the two endpoint
/// pressures are close enough for the flow DIRECTION to be in doubt, the two
/// candidate densities are correspondingly close, so the choice cannot matter
/// much exactly where it is hardest to make. It is exact whenever the branch's
/// `beta` is small against its drop — true for every gas line, where elevation
/// head ρ·g·Δz is ~1e-3 of a liquid's.
/// The stated exception is a PUMP folded into a gas edge, whose β = ρ·g·h0 can
/// make the higher-pressure endpoint the downstream one. No M5 plant has one: a
/// compressor is not a pump, and ΔP = ρ·g·H is the wrong law for a fluid whose
/// density changes through the machine. It is not guarded, because a guard no
/// scenario in this repo can exercise is a guard that cannot be falsified — it
/// un-defers with the first gas plant carrying a machine.
///
/// **The TEMPERATURE is the upwind node's too, not the pipe's stored one**, and
/// the distinction is not cosmetic. `pipe.stream.temperature` is the edge's
/// OUTLET (`graph::Pipe::stream`) — its inlet transformed by whatever heat the
/// pipe traded with ambient AND by its own frictional dissipation. In gas service
/// that last term is not a footnote: expanding an ideal gas across a branch
/// dissipates `Δp/ρ` per kilogram, i.e. `ΔT/T = (γ−1)/γ`, ~20% for a light gas at
/// any pressure ratio worth simulating. Reading it would compile the density of
/// the gas that has already been through the pipe rather than the gas entering
/// it, and — the reason this could not be left as an accepted lag — that offset
/// contains no `dt`. It does not shrink as the step shrinks, so it is a different
/// steady model, not a staleness.
///
/// Composition needs no such correction: `Engine::tick` step 3b writes each
/// stream's composition as its upwind node's, unchanged, because a pipe trades
/// heat and never mass. So the stored copy already IS the upwind value, one tick
/// stale — the same structural staleness §3 accepts for tank levels feeding the
/// quasi-steady solve, and unavoidable here because the solve opens the tick
/// before any node state is resolved.
///
/// **The zero-volume upwind node was the limitation this function used to state,
/// and M5.4 un-defers it** (docs/DESIGN.md §3a fork 6).
/// `energy::boundary_temperature` answers only for a node that HAS a temperature
/// of its own — Source, Sink, Atmosphere, Tank, and the capacitive vessel. A
/// zero-volume upwind node (junction, valve, pump, exchanger side) has none: its
/// temperature is the sweep's mix, which does not exist when the solve runs and
/// is not stored on the graph. Such an edge used to fall back to the pipe's
/// stored OUTLET temperature, which on `gas_line.toml` at steady state compiled
/// the relief line at its own outlet's **375.0 K** instead of the tee's
/// **297.3 K** — a 21% density error, and one containing no `dt`, so it was a
/// different steady model rather than a staleness.
///
/// It un-deferred here because `ρ₁` enters the ISA gas sizing equation under a
/// square root: 21% on ρ is ~10% on ṁ, and an ISA reference gate cannot be an
/// independent published anchor while the density it reads is 21% wrong.
///
/// The order of preference is therefore: the node's OWN temperature where it has
/// one (current, not lagged); else the PREVIOUS tick's resolved value from the
/// sweep (an honest staleness — it shrinks with `dt`); else the stored outlet,
/// which is now reachable only on tick 0, before any sweep has run.
pub fn compile_edge(
    graph: &PlantGraph,
    eid: EdgeId,
    slate: &Slate,
    previous_states: &NodeStates,
    pressures: &BTreeMap<NodeId, f64>,
) -> Result<CompiledEdge, SimError> {
    compile_edge_with(
        graph,
        eid,
        slate,
        previous_states,
        pressures,
        LineFlash::LIQUID,
    )
}

/// An edge the solve carries nothing on: a closed branch, whose flow the engine
/// writes.
fn closed_edge(src: NodeId, tgt: NodeId) -> CompiledEdge {
    CompiledEdge {
        src,
        tgt,
        branch: QuadraticBranch {
            alpha: f64::INFINITY,
            beta: 0.0,
        },
        rho: 1.0,
        conducts: false,
        relief_opening_log_slope: 0.0,
        check_opening_log_slope: 0.0,
        check_band: None,
        pump_suction: None,
        density_slope: None,
        heated_share: 1.0,
        pump_two_phase: None,
        compressor_liquid: None,
        choke: None,
        shares: [1.0; 2],
    }
}

/// A COLUMN DRAW as the solve sees it: closed (M91.7, docs/DESIGN.md §88.7).
/// Its flow is the column's split, not its pressure drop. Between a column and
/// a wet tank, both pinned, whatever it compiled to was dropped by
/// `edge_flows`; a tank run DRY is a free node, and a conducting draw fed it
/// from the column's pressure. The march of a draw line compiles its own pipes
/// (`compile_edge_at`): they carry the draw there.
fn closed_draw(graph: &PlantGraph, eid: EdgeId) -> Option<CompiledEdge> {
    is_column_draw_edge(graph, eid).then(|| {
        let (src, tgt) = graph.endpoints(eid);
        closed_edge(src, tgt)
    })
}

/// `compile_edge_with` without its density slope: what a line search's trial
/// reads, the flow alone (M92.4d, docs/DESIGN.md §89.10). The same density and
/// the same branch to the bit, for a third of the work on a line that boils.
pub(crate) fn compile_edge_flow(
    graph: &PlantGraph,
    eid: EdgeId,
    slate: &Slate,
    previous_states: &NodeStates,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
) -> Result<CompiledEdge, SimError> {
    if let Some(closed) = closed_draw(graph, eid) {
        return Ok(closed);
    }
    let upwind_node = density_upwind(graph, eid, pressures, flash);
    compile_edge_at(
        graph,
        eid,
        slate,
        previous_states,
        pressures,
        flash,
        upwind_node,
        None,
    )
}

/// `compile_edge` through a line flash (M53, docs/DESIGN.md §58 fork 3): a
/// stream that is partly vapour at its upwind node flows at its homogeneous
/// density, re-flashed at THIS iterate's pressure, and carries the slope of its
/// flow with that pressure. Under `LineFlash::LIQUID` it is `compile_edge` bit
/// for bit.
pub fn compile_edge_with(
    graph: &PlantGraph,
    eid: EdgeId,
    slate: &Slate,
    previous_states: &NodeStates,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
) -> Result<CompiledEdge, SimError> {
    if let Some(closed) = closed_draw(graph, eid) {
        return Ok(closed);
    }
    let upwind_node = density_upwind(graph, eid, pressures, flash);
    let mut compiled = compile_edge_at(
        graph,
        eid,
        slate,
        previous_states,
        pressures,
        flash,
        upwind_node,
        None,
    )?;
    if !compiled.conducts || !flash.model.carries_vapour() {
        return Ok(compiled);
    }
    // A boundary's pressure is no unknown of the solve, so a slope in its
    // column would be read by nobody; and the two extra compiles are not free.
    // A separator's IS an unknown.
    let upwind_kind = &graph.node(upwind_node).kind;
    if boundary_temperature(upwind_kind).is_some() && !matches!(upwind_kind, NodeKind::Separator(_))
    {
        return Ok(compiled);
    }
    let upwind = pressures[&upwind_node].max(RHO_EVAL_P_FLOOR);
    let delta = DENSITY_SLOPE_DELTA;
    let pump_outlet = is_two_phase_pump_outlet(graph, eid, flash);
    let side_density = |pressure: f64| {
        if pump_outlet {
            suction_offer(graph, slate, previous_states, upwind_node, pressure, flash)
                .map(|(_, offer)| offer)
        } else {
            two_phase_density(
                graph,
                slate,
                previous_states,
                eid,
                upwind_node,
                Pascal(pressure),
                flash,
            )
        }
    };
    let above_pressure = upwind + delta;
    let below_pressure = (upwind - delta).max(RHO_EVAL_P_FLOOR);
    let above = side_density(above_pressure)?;
    let below = side_density(below_pressure)?;
    if above.is_none() && below.is_none() {
        return Ok(compiled);
    }
    // Each side at its own density: two-phase where the stream boils there, the
    // liquid's own (the plain compile) where it does not — and for a pump's
    // outlet, its SUCTION's liquid, the stream the iterate's own compile falls
    // back to (`suction_offer`). The plain compile reads the discharge pipe's
    // carried liquid instead, a different stream: on a cold start its
    // placeholder, 680 kg/m³ against the suction's 700, which turned the slope's
    // sign at the bubble pressure and failed Newton's first tick (A26,
    // docs/DESIGN.md §61.6).
    let resolve = |pressure: f64,
                   density: Option<TwoPhaseDensity>|
     -> Result<Option<TwoPhaseDensity>, SimError> {
        Ok(match density {
            None if pump_outlet => {
                let (liquid, _) =
                    suction_offer(graph, slate, previous_states, upwind_node, pressure, flash)?;
                Some(TwoPhaseDensity {
                    mixture: KgPerM3(liquid),
                    liquid_volume_share: 1.0,
                    vapour: KgPerM3(0.0),
                })
            }
            density => density,
        })
    };
    let above = resolve(above_pressure, above)?;
    let below = resolve(below_pressure, below)?;
    let side = |density: Option<TwoPhaseDensity>| -> Result<(f64, QuadraticBranch), SimError> {
        let c = match density {
            Some(d) => compile_edge_at(
                graph,
                eid,
                slate,
                previous_states,
                pressures,
                flash,
                upwind_node,
                Some(d),
            )?,
            // The liquid's own density — with the plant's line flash still
            // reading the stream's state for what boils THROUGH the edge, a
            // valve's or a hole's jet (M62.6c, docs/DESIGN.md §67.20). Compiled
            // under `LineFlash::LIQUID` instead, the liquid side dropped the
            // jet with the density, and the difference read the jet's whole
            // choke as a density slope: 20 times the slope on a choking valve
            // whose inlet stands at its bubble pressure.
            None => compile_edge_at(
                graph,
                eid,
                slate,
                previous_states,
                pressures,
                flash,
                upwind_node,
                Some(TwoPhaseDensity {
                    mixture: KgPerM3(liquid_density(
                        graph,
                        slate,
                        previous_states,
                        eid,
                        upwind_node,
                        upwind,
                    )?),
                    liquid_volume_share: 1.0,
                    vapour: KgPerM3(0.0),
                }),
            )?,
        };
        Ok((c.rho, c.branch))
    };
    // A pump's outlet is differentiated through its coefficients, not its flows
    // (`PumpOutletSlope`): the offers each side's density came from.
    let pump = match (pump_outlet, above, below) {
        (true, Some(above), Some(below)) => Some(PumpOutletSlope {
            rho: compiled.rho,
            branch: compiled.branch,
            offer_above: above.mixture.value(),
            offer_below: below.mixture.value(),
        }),
        _ => None,
    };
    compiled.density_slope = Some(DensitySlope {
        upwind: upwind_node,
        above: side(above)?,
        below: side(below)?,
        delta,
        pump,
    });
    Ok(compiled)
}

/// The density a stream leaving `upwind_node` flows at under `pressure`, when it
/// is partly vapour there (M53, docs/DESIGN.md §58 fork 3); `None` when it is all
/// liquid, or when the node has no resolved state yet (tick 0: the edge's stored
/// composition is a placeholder, and a pure component's flash is a step).
///
/// A supply is flashed at its own declared state; every other node from the
/// liquid-equivalent temperature and composition the previous tick resolved.
fn two_phase_density(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    eid: EdgeId,
    upwind_node: NodeId,
    pressure: Pascal,
    flash: LineFlash<'_>,
) -> Result<Option<TwoPhaseDensity>, SimError> {
    let pipe = graph.pipe(eid);
    // Every edge of a plant whose model carries no vapour is liquid: answered
    // here, before a lookup, because this runs for every edge at every trial
    // pressure (measured: 10–18% of a liquid plant's tick without it).
    if !flash.model.carries_vapour() {
        return Ok(None);
    }
    let (composition, liquid_equivalent) = match &graph.node(upwind_node).kind {
        NodeKind::Source {
            temperature,
            pressure: declared,
            composition,
        } => {
            let share = flash.model.supply(
                slate,
                composition,
                *temperature,
                *declared,
                flash.thermo,
                flash.enthalpy,
            )?;
            (
                composition,
                share.map_or(*temperature, |s| s.liquid_equivalent),
            )
        }
        _ => {
            // A separator's, its nozzle's own (M92.3a, §89.5).
            if let NodeKind::Separator(drum) = &graph.node(upwind_node).kind {
                (
                    &drum.leaving(eid).composition,
                    drum.leaving_vapour(eid)
                        .map_or(drum.temperature, |s| s.liquid_equivalent),
                )
            } else {
                let liquid_equivalent = previous_states
                    .vapour
                    .get(&upwind_node)
                    .map(|s| s.liquid_equivalent)
                    .or_else(|| previous_states.temperature.get(&upwind_node).copied());
                let resolved = previous_states.composition.get(&upwind_node);
                match (resolved, liquid_equivalent) {
                    (Some(composition), Some(temperature)) => (composition, temperature),
                    // Not resolved yet: what the pipe carries, flashed at its
                    // stored temperature where it is gas and oil (M92.3a, docs/
                    // DESIGN.md §89.5). Read as one liquid, a separator's gas
                    // with its trace of oil weighed 40 t/m³ in a first solve.
                    (None, None) => {
                        let carried = carried_composition(graph, previous_states, eid);
                        if !carried.holds_gas_and_liquid(slate) {
                            return Ok(None);
                        }
                        (carried, pipe.stream.temperature)
                    }
                    (None, Some(temperature)) => (&pipe.stream.composition, temperature),
                    (Some(_), None) => return Ok(None),
                }
            }
        }
    };
    flash
        .density(slate, composition, liquid_equivalent, pressure)
        .map_err(|e| SimError::Numerical(format!("pipe {}: {e}", pipe.name)))
}

/// The condensed share [kg/kg] a stream of gas and oil may carry and still pass
/// a valve or a hole as a gas (M92.3a, docs/DESIGN.md §89.5): the engine's
/// choice.
///
/// The gas a separator sends out is exactly at its dew point, so a pressure a
/// few hundred pascals up condenses a haze of some 1e-7 of it. Read as "not all
/// vapour", that haze moved the valve from the gas's law to the two-phase
/// one, the pressure it then found evaporated it, and one tick's re-solves went
/// round for ever. A thousandth is far above what a drum's own pressure moves
/// (measured: 1.6e-7 over 0.2 bar) and adds a thousandth to the density.
const GAS_HAZE_SHARE: f64 = 1e-3;

/// The condensed share [kg/kg] at which such a stream has left the gas's law
/// for the two-phase one altogether (M91.7, docs/DESIGN.md §88.7): the engine's
/// choice. Between the two the flow is a blend of what each law passes, linear
/// in the share. Until then the one law became the other AT the haze, 5 % of a
/// valve's flow apart on the joined plant, and its recycle, whose own share the
/// flow moved, had no answer on the tick it stood there.
const TWO_PHASE_SHARE: f64 = 1e-2;

/// How much of a stream's flow through a valve or a hole is the gas's law, from
/// the vapour's share [kg/kg] of it: all of it to the haze, none from
/// `TWO_PHASE_SHARE` on.
fn gas_law_share(vapour: f64) -> f64 {
    ((vapour - (1.0 - TWO_PHASE_SHARE)) / (TWO_PHASE_SHARE - GAS_HAZE_SHARE)).clamp(0.0, 1.0)
}

/// What a valve or a hole passes of a stream part-way between a gas and a
/// two-phase one: `gas` of the flow by the first branch, the rest by the
/// second. Both answer the same drive by the √-law, so the blend does too.
fn blend_flows(gas: f64, as_gas: QuadraticBranch, two_phase: QuadraticBranch) -> QuadraticBranch {
    let conductance = gas / as_gas.alpha.sqrt() + (1.0 - gas) / two_phase.alpha.sqrt();
    QuadraticBranch {
        alpha: conductance.powi(-2),
        beta: as_gas.beta,
    }
}

/// An ALL-VAPOUR inlet on a plant whose line flash carries vapour (M63.3,
/// docs/DESIGN.md §68.3): `Some((γ, gas))`, the vapour's heat-capacity ratio and
/// how much of the flow is the gas's law (`gas_law_share`: all of it but for a
/// gas a little condensed), where
/// the stream reaches a valve or a hole from `upwind_node` all vapour — at a
/// supply by its own flash, elsewhere by the node's last resolved state — and
/// `None` otherwise (any liquid in it, for a gas `TWO_PHASE_SHARE` of it, no
/// resolved state yet, or a plant whose
/// line flash carries none). Through the valve or the hole it is then an ideal
/// gas, not Leung's two-phase jet.
///
/// `γ = Σ w·c_p,v / Σ w·(c_p,v − R/M)` over the stream's mass fractions, each
/// member's vapour capacity its declared `cp_vapour` (water's 2 000 J/(kg·K):
/// `γ = 1.30`, steam's own near 10 bar) or, undeclared, the `cp` its enthalpy
/// carries the vapour on.
fn vapour_inlet(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    eid: EdgeId,
    upwind_node: NodeId,
    flash: LineFlash<'_>,
) -> Result<Option<(f64, f64)>, SimError> {
    let pipe = graph.pipe(eid);
    if !flash.model.carries_vapour() {
        return Ok(None);
    }
    let (gas, composition) = match &graph.node(upwind_node).kind {
        NodeKind::Source {
            temperature,
            pressure,
            composition,
        } => {
            let share = flash.model.supply(
                slate,
                composition,
                *temperature,
                *pressure,
                flash.thermo,
                flash.enthalpy,
            )?;
            let all_vapour = share.is_some_and(|s| s.mass_fraction == 1.0);
            (if all_vapour { 1.0 } else { 0.0 }, composition)
        }
        NodeKind::Separator(drum) => (
            gas_law_share(drum.leaving(eid).gas_share),
            &drum.leaving(eid).composition,
        ),
        _ => {
            let composition = previous_states
                .composition
                .get(&upwind_node)
                .unwrap_or(&pipe.stream.composition);
            let vapour = previous_states
                .vapour
                .get(&upwind_node)
                .map_or(0.0, |share| share.mass_fraction);
            let gas = if vapour == 1.0 {
                1.0
            } else if composition.holds_gas_and_liquid(slate) {
                gas_law_share(vapour)
            } else {
                0.0
            };
            (gas, composition)
        }
    };
    if gas == 0.0 {
        return Ok(None);
    }
    let gamma = vapour_gamma(slate, composition);
    if !gamma.is_finite() || gamma <= 1.0 {
        return Err(SimError::Numerical(format!(
            "pipe '{}' carries an all-vapour stream whose cp/cv = {gamma:.4} is not above \
             1, so it has no choke to size a valve or a hole by",
            pipe.name
        )));
    }
    Ok(Some((gamma, gas)))
}

/// Leung's inlet for a hole on a boiling plant (M62.4d, docs/DESIGN.md
/// §67.15): `(η_s, ω)`, where its stream starts to boil as a share of its
/// upwind pressure and the ω equation of state's parameter from two line
/// flashes, `ω = (v₉/v_s − 1)/(P_s/P₉ − 1)`, `P₉ = 0.9·P_s` — at the upwind
/// pressure itself for a stream already boiling there (`η_s = 1`), at its
/// bubble pressure for a subcooled one. `None` where the stream stays liquid
/// to the downstream (its bubble pressure at or below it), or has no resolved
/// state yet: the orifice is then Torricelli's.
fn flashing_inlet(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    eid: EdgeId,
    upwind_node: NodeId,
    (p_up, p_down): (f64, f64),
    flash: LineFlash<'_>,
) -> Result<Option<(f64, f64)>, SimError> {
    let pipe = graph.pipe(eid);
    let (composition, liquid_equivalent) = match &graph.node(upwind_node).kind {
        NodeKind::Source {
            temperature,
            pressure,
            composition,
        } => {
            let share = flash.model.supply(
                slate,
                composition,
                *temperature,
                *pressure,
                flash.thermo,
                flash.enthalpy,
            )?;
            (
                composition,
                share.map_or(*temperature, |s| s.liquid_equivalent),
            )
        }
        _ => {
            // A separator's, its nozzle's own (M92.3a, §89.5).
            if let NodeKind::Separator(drum) = &graph.node(upwind_node).kind {
                (
                    &drum.leaving(eid).composition,
                    drum.leaving_vapour(eid)
                        .map_or(drum.temperature, |s| s.liquid_equivalent),
                )
            } else {
                let liquid_equivalent = previous_states
                    .vapour
                    .get(&upwind_node)
                    .map(|s| s.liquid_equivalent)
                    .or_else(|| previous_states.temperature.get(&upwind_node).copied());
                let Some(liquid_equivalent) = liquid_equivalent else {
                    return Ok(None);
                };
                let composition = previous_states
                    .composition
                    .get(&upwind_node)
                    .unwrap_or(&pipe.stream.composition);
                (composition, liquid_equivalent)
            }
        }
    };
    // The specific volume [m³/kg] the stream has at `pressure`.
    let volume = |pressure: f64| -> Result<f64, SimError> {
        let at = Pascal(pressure.max(RHO_EVAL_P_FLOOR));
        Ok(
            match flash.density(slate, composition, liquid_equivalent, at)? {
                Some(two_phase) => 1.0 / two_phase.mixture.value(),
                None => {
                    1.0 / composition
                        .density_at(slate, at, liquid_equivalent)?
                        .value()
                }
            },
        )
    };
    let boiling = flash
        .density(
            slate,
            composition,
            liquid_equivalent,
            Pascal(p_up.max(RHO_EVAL_P_FLOOR)),
        )?
        .is_some();
    let saturation = if boiling {
        p_up
    } else {
        let bubble = flash
            .thermo
            .bubble_pressure(slate, composition, liquid_equivalent)?
            .value();
        if bubble <= p_down {
            return Ok(None);
        }
        bubble.min(p_up)
    };
    let omega =
        ((volume(0.9 * saturation)? / volume(saturation)? - 1.0) / (1.0 / 0.9 - 1.0)).max(0.0);
    if !omega.is_finite() {
        return Err(SimError::Numerical(format!(
            "leak orifice on pipe '{}': its jet's ω is not finite at {saturation:e} Pa",
            pipe.name
        )));
    }
    Ok(Some((saturation / p_up, omega)))
}

/// The node an edge's branch is characterised at: the end at the higher
/// pressure — except a running pump's outlet in a plant with a line flash, which
/// is ALWAYS characterised at the pump, its inlet (M54, docs/DESIGN.md §59).
///
/// A pump raises the pressure along its own edge, so the higher-pressure end of
/// its outlet is its DISCHARGE, where the stream is liquid again: read there, a
/// pump with a third of its inlet's mass in vapour delivered its whole liquid
/// head (measured, M54's probe). Its push and its friction are its inlet's. Which
/// end's stream the flow CARRIES is a separate question, answered by the flow's
/// own direction in `compile_edge_at` (`is_two_phase_pump_outlet`).
///
/// Two rules were tried for the whole edge and both failed, measured: the drive
/// judged at each trial at the inlet's density contradicted itself near zero
/// flow (backwards at the mixture's density, forwards at the discharge's) and
/// flipped mid-solve; last tick's direction, fixed, carried backward flow at the
/// inlet's bubbly density and sent Newton into a vacuum. On every plant without a
/// line flash this is the pressure rule bit for bit.
fn density_upwind(
    graph: &PlantGraph,
    eid: EdgeId,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
) -> NodeId {
    let (src, tgt) = graph.endpoints(eid);
    if is_two_phase_pump_outlet(graph, eid, flash) {
        return src;
    }
    // A compressor's branch is characterised at its SUCTION, its own node,
    // whichever end is higher (M59.1, docs/DESIGN.md §64.3): its discharge is
    // the higher-pressure end exactly when it works, and `ṁ = ρ₁·Q` is
    // quoted at the inlet. `compile_edge`'s stated exception, un-deferred.
    if matches!(graph.node(src).kind, NodeKind::Compressor { .. }) {
        return src;
    }
    if pressures[&src] >= pressures[&tgt] {
        src
    } else {
        tgt
    }
}

/// The `cp/cv` [-] of the gas a compressor's head is polytropic in, above 1
/// (docs/DESIGN.md §64.3).
fn compressor_gamma(
    graph: &PlantGraph,
    machine: NodeId,
    gas: &Composition,
    slate: &Slate,
) -> Result<f64, SimError> {
    let gamma = gas.mixture_cp(slate).value() / gas.mixture_cv(slate).value();
    if !gamma.is_finite() || gamma <= 1.0 {
        return Err(SimError::Numerical(format!(
            "compressor '{}' ({machine:?}) carries a gas whose cp/cv = {gamma:.4} is \
             not above 1",
            graph.node(machine).name
        )));
    }
    Ok(gamma)
}

/// Whether `eid` leaves a RUNNING pump on a plant with a line flash, or a
/// running compressor liquid can reach (M92.4b, docs/DESIGN.md §89.8): the edge
/// whose branch is characterised at the pump's inlet (`density_upwind`) and
/// whose push follows the vapour there (M54, docs/DESIGN.md §59).
fn is_two_phase_pump_outlet(graph: &PlantGraph, eid: EdgeId, flash: LineFlash<'_>) -> bool {
    flash.model.carries_vapour()
        && matches!(
            graph.node(graph.endpoints(eid).0).kind,
            NodeKind::Pump { on: true, .. }
                | NodeKind::Compressor {
                    on: true,
                    liquid: Some(_),
                    ..
                }
        )
}

/// A running pump on a plant with a line flash whose INLET node the solvers
/// solve inside each iterate instead of stepping it (M54, docs/DESIGN.md §59):
/// the node, the one edge into it and the one edge out of it (a pump has exactly
/// one of each, `validate_degrees`).
///
/// **Why the node is solved, not stepped — measured.** A pump drawing its inlet
/// below the bubble pressure moves a stream whose density falls with the
/// pressure it pulls, and whose head RELAP5's multiplier takes within a few
/// hundred pascals. With its neighbours held, the node's balance falls from +79
/// to −5 kg/s within 200 Pa (M54's probe): neither solver could step across it,
/// Newton from any start, with the push even held fixed. The balance is
/// monotone in the node's own pressure — no turning point, one sign change, on
/// the same probe from the pressure floor to above boiling — so a bracket finds
/// its root every time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PumpInlet {
    /// The pump's own node: its inlet, whose pressure is solved.
    pub node: NodeId,
    /// The edge INTO the pump.
    pub inflow: EdgeId,
    /// The pump's outlet edge, its branch.
    pub outflow: EdgeId,
}

/// Every pump whose inlet is solved inside the iterate (`PumpInlet`), ascending
/// by node; empty on every plant without a line flash. `active` names the
/// solve's unknowns: a pump that is not one (a floating node) is left alone.
pub fn pump_inlets(
    graph: &PlantGraph,
    flash: LineFlash<'_>,
    active: impl Fn(NodeId) -> bool,
) -> Vec<PumpInlet> {
    if !flash.model.carries_vapour() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for node in graph.node_ids() {
        if !matches!(graph.node(node).kind, NodeKind::Pump { on: true, .. }) || !active(node) {
            continue;
        }
        let incident = graph.incident(node);
        let inflow = incident.iter().find(|(_, _, incoming)| *incoming);
        let outflow = incident.iter().find(|(_, _, incoming)| !*incoming);
        if let (Some(&(inflow, _, _)), Some(&(outflow, _, _))) = (inflow, outflow) {
            out.push(PumpInlet {
                node,
                inflow,
                outflow,
            });
        }
    }
    out
}

/// Iterations of the inlet's Illinois search: a fixed cap, so a solve is a fixed
/// worst-case cost. Illinois converges superlinearly; the probe's falls take a
/// few dozen.
const PUMP_INLET_ITERATIONS: u32 = 200;

/// The warm bracket's first step away from the held pressure [Pa] (M56.2,
/// docs/DESIGN.md §61.5): the regularised square-root law's own width
/// (`eps_dp`, 1 Pa), the smallest move that changes a branch's flow law.
const PUMP_INLET_FIRST_STEP_PA: f64 = 1.0;

/// The warm bracket's growth per step: 8 spans 1 Pa to the cold bracket's
/// hundred kilopascals in six steps, and the measured moves of a tick (a few
/// hundred pascals) in four.
const PUMP_INLET_GROWTH: f64 = 8.0;

/// Solve a pump's inlet pressure (`PumpInlet`) in `pressures`, its neighbours
/// held: the root of the node's balance `ṁ_in − ṁ_out` [kg/s], bracketed and
/// then closed by the Illinois variant of regula falsi (Dowell & Jarratt, BIT
/// 11, 1971) to `tol_kg_s`.
///
/// **The bracket is grown outward from the pressure the node holds** (M56.2,
/// docs/DESIGN.md §61.5): a step of `PUMP_INLET_FIRST_STEP_PA` toward the root
/// (the balance falls as the pressure rises), growing by `PUMP_INLET_GROWTH`,
/// never past the cold bracket's own ends. Where that finds no sign change — the root beyond
/// the neighbours' pressures, or a balance that is not finite — the cold
/// bracket is taken: the pressure floor, and the first pressure above the
/// neighbours' at which the balance is not positive. Started cold every time,
/// the search took 41 trials on the gas-lock story's dying pump, about 230
/// times a tick; warm, 13.
///
/// `Ok(false)`, with `pressures` unchanged, when the balance has no root with
/// the neighbours held: still negative at the pressure floor (the pump would
/// take more than its inlet line passes at any pressure), or still positive far
/// above them. The caller then steps the node like any other for this iterate.
/// Found once, on the first tick of a plant whose supply already boils, while
/// the pump still read its own node's state; since it reads its suction
/// (`suction_offer`) no run reaches it — none of M54's probe's cold starts and
/// moves on either fidelity, into either destination.
#[allow(clippy::too_many_arguments)] // one argument per input the balance reads
pub fn solve_pump_inlet(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    flash: LineFlash<'_>,
    inlet: PumpInlet,
    pressures: &mut BTreeMap<NodeId, f64>,
    eps: f64,
    tol_kg_s: f64,
) -> Result<bool, SimError> {
    let held = pressures[&inlet.node];
    let (upstream, _) = graph.endpoints(inlet.inflow);
    let (_, downstream) = graph.endpoints(inlet.outflow);
    let ceiling = pressures[&upstream]
        .max(pressures[&downstream])
        .max(held)
        .max(P_ATM.value());
    let root = inlet_root(held, ceiling, tol_kg_s, |p| {
        pressures.insert(inlet.node, p);
        let into = edge_mass_flow(
            graph,
            inlet.inflow,
            slate,
            previous_states,
            pressures,
            flash,
            eps,
        )?;
        let out = edge_mass_flow(
            graph,
            inlet.outflow,
            slate,
            previous_states,
            pressures,
            flash,
            eps,
        )?;
        Ok(into - out)
    })?;
    pressures.insert(inlet.node, root.unwrap_or(held));
    Ok(root.is_some())
}

/// The root [Pa] of a pump inlet's `balance` [kg/s] (`solve_pump_inlet`), a
/// function falling with the pressure, searched from `held` [Pa] inside
/// `[RHO_EVAL_P_FLOOR, ceiling]` and past `ceiling` by doubling; `None` where it
/// has none. Split from the plant so its tests can hand it a balance of their
/// own and count what it asks (`pump_inlet_search_tests`).
fn inlet_root(
    held: f64,
    ceiling: f64,
    tol_kg_s: f64,
    mut balance: impl FnMut(f64) -> Result<f64, SimError>,
) -> Result<Option<f64>, SimError> {
    // The warm bracket, grown from `held` toward the root inside
    // `[RHO_EVAL_P_FLOOR, ceiling]`: `(lo, b_lo, hi, b_hi)` with `b_lo > 0 ≥ b_hi`.
    let mut warm = None;
    let b_held = if held.is_finite() && held > RHO_EVAL_P_FLOOR {
        balance(held)?
    } else {
        f64::NAN
    };
    // A held pressure that already meets `tol_kg_s` is NOT kept: it is
    // bracketed and closed like any other. Kept, a node with no flow stays on
    // whichever side of its root the last solve's noise left it, and the
    // engine's re-solve of a tick (§60) never settled on M54.1's pump plant
    // moved to 125 °C into 3 bar — the zero-volume nodes' densities moving 3.8×
    // of themselves after 30 re-solves. It saved 0.2 trials a search.
    if b_held.is_finite() {
        let rising = b_held > 0.0;
        let mut step = PUMP_INLET_FIRST_STEP_PA;
        let mut near = (held, b_held);
        loop {
            let next = if rising {
                (near.0 + step).min(ceiling)
            } else {
                (near.0 - step).max(RHO_EVAL_P_FLOOR)
            };
            if next == near.0 {
                break;
            }
            let b_next = balance(next)?;
            if !b_next.is_finite() {
                break;
            }
            if rising && b_next <= 0.0 {
                warm = Some((near.0, near.1, next, b_next));
                break;
            }
            if !rising && b_next > 0.0 {
                warm = Some((next, b_next, near.0, near.1));
                break;
            }
            near = (next, b_next);
            step *= PUMP_INLET_GROWTH;
        }
    }

    // The cold bracket, where the warm one found no sign change.
    let (mut lo, mut b_lo, mut hi, mut b_hi) = match warm {
        Some(bracket) => bracket,
        None => {
            let mut lo = RHO_EVAL_P_FLOOR;
            let mut b_lo = balance(lo)?;
            if b_lo <= 0.0 {
                return Ok(None);
            }
            let mut hi = ceiling;
            let mut b_hi = balance(hi)?;
            let mut doublings = 0;
            while b_hi > 0.0 {
                doublings += 1;
                if doublings > 60 {
                    return Ok(None);
                }
                lo = hi;
                b_lo = b_hi;
                hi *= 2.0;
                b_hi = balance(hi)?;
            }
            (lo, b_lo, hi, b_hi)
        }
    };
    if !(b_lo.is_finite() && b_hi.is_finite()) {
        return Ok(None);
    }
    // Illinois: regula falsi, halving the retained end's value whenever the same
    // end is kept twice, so the bracket closes from both sides.
    let mut side = 0i8;
    let mut root = hi;
    let mut b_root = b_hi;
    for _ in 0..PUMP_INLET_ITERATIONS {
        if b_root.abs() <= tol_kg_s || hi - lo <= 4.0 * f64::EPSILON * hi {
            break;
        }
        root = (lo * b_hi - hi * b_lo) / (b_hi - b_lo);
        if !(root > lo && root < hi) {
            root = 0.5 * (lo + hi);
        }
        b_root = balance(root)?;
        if b_root > 0.0 {
            lo = root;
            b_lo = b_root;
            if side == -1 {
                b_hi *= 0.5;
            }
            side = -1;
        } else {
            hi = root;
            b_hi = b_root;
            if side == 1 {
                b_lo *= 0.5;
            }
            side = 1;
        }
    }
    Ok(Some(root))
}

/// The mass flow [kg/s] an edge carries at `pressures`, in graph direction:
/// its branch at the stream `density_upwind` reads, without the density slope's
/// two extra compiles — what `solve_pump_inlet`'s balance evaluates.
fn edge_mass_flow(
    graph: &PlantGraph,
    eid: EdgeId,
    slate: &Slate,
    previous_states: &NodeStates,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
    eps: f64,
) -> Result<f64, SimError> {
    let upwind = density_upwind(graph, eid, pressures, flash);
    let c = compile_edge_at(
        graph,
        eid,
        slate,
        previous_states,
        pressures,
        flash,
        upwind,
        None,
    )?;
    if !c.conducts {
        return Ok(0.0);
    }
    let dp = pressures[&c.src] - pressures[&c.tgt];
    Ok(c.rho * c.branch.flow(dp, eps))
}

/// What a pump's SUCTION offers at `pressure` [Pa], the pump's own: the stream on
/// its one inflow, from the node at that edge's far end, re-flashed at the pump's
/// pressure (M54, docs/DESIGN.md §59). Its liquid density [kg/m³] and, where it
/// is partly vapour there, its two-phase state.
///
/// **Not the pump node's own last-tick state.** That state is whatever last
/// passed through it — forward the suction's stream, backward the discharge's —
/// and read with a tick's lag it made a plant with no steady state alternate: at
/// 125 °C into a 3 bar destination a forward tick filled the pump with the
/// boiling supply, the next tick's pump was dead and the line ran back full of
/// the destination's liquid, which re-primed the pump for the tick after —
/// +2.10 and −2.13 kg/s, every other tick, on both fidelities. Read from its
/// suction, a pump the supply has killed stays dead while its line runs back,
/// which is what the lock (§59, M54.2) and the check valve assume.
///
/// Leaves out the friction heat of the inflow pipe, which the node's own mix
/// carries — a few hundred watts on M54's plant. A zero-volume node on the
/// suction side carries the lag one node further up (ledger row B52).
fn suction_offer(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    pump: NodeId,
    pressure: f64,
    flash: LineFlash<'_>,
) -> Result<(f64, Option<TwoPhaseDensity>), SimError> {
    let pressure = pressure.max(RHO_EVAL_P_FLOOR);
    let Some((inflow, upstream, _)) = graph
        .incident(pump)
        .into_iter()
        .find(|(_, _, incoming)| *incoming)
    else {
        return Err(SimError::Numerical(format!(
            "internal: pump '{}' has no inflow to draw from",
            graph.node(pump).name
        )));
    };
    // A pump on a draw line draws the DRAW, a liquid at its stage — not the
    // column's mixed feed (M62.4b, docs/DESIGN.md §67.13).
    if let Some((composition, temperature)) = drawn_state(graph, previous_states, inflow) {
        return state_densities(slate, composition, temperature, Pascal(pressure), flash);
    }
    let offer = two_phase_density(
        graph,
        slate,
        previous_states,
        inflow,
        upstream,
        Pascal(pressure),
        flash,
    )?;
    // A compressor's suction pipe that oil ran back through still offers what
    // stands at its supply end: weighed as the oil it last carried, clean gas
    // gave the machine no head and it never started (M92.4b, docs/DESIGN.md
    // §89.8).
    if matches!(graph.node(pump).kind, NodeKind::Compressor { .. }) {
        let offered = composition_from(graph, previous_states, inflow, upstream);
        if !offered.holds_gas_and_liquid(slate) {
            let temperature = boundary_temperature(&graph.node(upstream).kind)
                .or_else(|| previous_states.temperature.get(&upstream).copied())
                .unwrap_or(graph.pipe(inflow).stream.temperature);
            let density = offered.density_at(slate, Pascal(pressure), temperature)?;
            return Ok((density.value(), offer));
        }
    }
    let liquid = liquid_density(graph, slate, previous_states, inflow, upstream, pressure)?;
    Ok((liquid, offer))
}

/// The state a draw line's FIRST pipe carries (M62.4b, docs/DESIGN.md §67.13):
/// the draw's composition and temperature from the previous tick's
/// separation — a liquid at its stage — or, before any, the pipe's stored
/// stream. `None` on every pipe that is not a draw line's first.
fn drawn_state<'a>(
    graph: &'a PlantGraph,
    previous_states: &'a NodeStates,
    edge: EdgeId,
) -> Option<(&'a Composition, Kelvin)> {
    // A pumparound loop's first pipe draws its stage's liquid (M72.2,
    // docs/DESIGN.md §77.2), from the previous separation as a draw's.
    if let Some((column, index)) = graph.loop_draw(edge) {
        let pipe = graph.pipe(edge);
        return Some(
            match previous_states
                .column_separation
                .get(&column)
                .and_then(|separation| separation.loops.get(index))
            {
                Some(run) => (&run.drawn, run.drawn_temperature),
                None => (&pipe.stream.composition, pipe.stream.temperature),
            },
        );
    }
    let (column, index, _) = graph
        .draw_lines()
        .into_iter()
        .find(|(_, _, line)| line.first() == Some(&edge))?;
    let pipe = graph.pipe(edge);
    Some(
        match previous_states
            .column_separation
            .get(&column)
            .and_then(|separation| separation.draws.get(index))
        {
            Some(draw) => (&draw.composition, draw.temperature),
            None => (&pipe.stream.composition, pipe.stream.temperature),
        },
    )
}

/// The liquid density [kg/m³] of a stream of `composition` at `temperature` (a
/// liquid-equivalent) under `pressure`, and its two-phase density where it
/// boils there — `suction_offer`'s pair, for a stated state.
fn state_densities(
    slate: &Slate,
    composition: &Composition,
    temperature: Kelvin,
    pressure: Pascal,
    flash: LineFlash<'_>,
) -> Result<(f64, Option<TwoPhaseDensity>), SimError> {
    let offer = flash.density(slate, composition, temperature, pressure)?;
    let liquid = composition
        .density_at(slate, pressure, temperature)?
        .value();
    Ok((liquid, offer))
}

/// The composition `eid` carries this tick (M55.0, docs/DESIGN.md §60.0): its
/// stored stream's — what last flowed, from the end it last flowed from
/// (`energy::upwind_end`), so the density cannot jump as a trial pressure
/// turns the drive across zero — but that end's composition NOW: a supply's or
/// a reservoir's own, a tank's or a vessel's inventory, a zero-volume node's
/// state as the solve was handed it; the stored copy itself only where none
/// was. Before M55 the stored copy was read, which a line flowed at for its
/// first tick — `Stream::stagnant`'s placeholder, the slate's first component —
/// and for one tick after its upwind composition moved.
///
/// A tank holding free water sends its bottom layer out, water first (M62.3,
/// docs/DESIGN.md §67.3): its outlets flow at the layer the last sweep drew
/// (`NodeStates::tank_draw`) — over the last tick's flows, which on the
/// tick the water runs out is a lag of one tick in the density alone; the
/// books read the sweep's own draw, never this.
fn carried_composition<'a>(
    graph: &'a PlantGraph,
    previous_states: &'a NodeStates,
    eid: EdgeId,
) -> &'a Composition {
    let node = upwind_end(graph, eid, graph.pipe(eid).stream.mass_flow.value());
    composition_from(graph, previous_states, eid, node)
}

/// What `eid` carries when it draws from `node`, one of its ends, whichever way
/// it last flowed.
fn composition_from<'a>(
    graph: &'a PlantGraph,
    previous_states: &'a NodeStates,
    eid: EdgeId,
    node: NodeId,
) -> &'a Composition {
    match &graph.node(node).kind {
        NodeKind::Source { composition, .. } | NodeKind::Sink { composition, .. } => composition,
        NodeKind::Tank(tank) => previous_states
            .tank_draw
            .get(&node)
            .unwrap_or(&tank.composition),
        NodeKind::Vessel(vessel) => &vessel.composition,
        NodeKind::Separator(drum) => &drum.leaving(eid).composition,
        _ => previous_states
            .composition
            .get(&node)
            .unwrap_or(&graph.pipe(eid).stream.composition),
    }
}

/// The liquid density [kg/m³] a stream leaving `node` flows at under `pressure`
/// [Pa]: at the node's own temperature where it has one, else the previous
/// tick's resolved value, else the pipe's stored outlet (see `compile_edge`);
/// at the composition the pipe carries (`carried_composition`).
///
/// **A pipe that last carried gas and oil the other way is read at `node`'s own
/// composition** (M92.3b, docs/DESIGN.md §89.6). What it carries is picked by
/// the last tick's direction; a trial that turns it round has a boundary's pure
/// gas entering, and that gas weighed as the oily one it pushes back, all as one
/// liquid, came to 48 t/m³: a flow seventy times too large the moment a
/// recycle line reversed, and Newton found no way past it.
fn liquid_density(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    eid: EdgeId,
    node: NodeId,
    pressure: f64,
) -> Result<f64, SimError> {
    let pipe = graph.pipe(eid);
    let temperature = boundary_temperature(&graph.node(node).kind)
        .or_else(|| previous_states.temperature.get(&node).copied())
        .unwrap_or(pipe.stream.temperature);
    let mut composition = carried_composition(graph, previous_states, eid);
    if composition.holds_gas_and_liquid(slate) {
        composition = match &graph.node(node).kind {
            NodeKind::Source { composition, .. } | NodeKind::Sink { composition, .. } => {
                composition
            }
            NodeKind::Separator(drum) => &drum.leaving(eid).composition,
            _ => previous_states
                .composition
                .get(&node)
                .unwrap_or(composition),
        };
    }
    // A stream of gas and liquid (M92.1, docs/DESIGN.md §89.1) as one liquid,
    // its gas dissolved: the density it is read at before it has a flashed
    // state, as a boiling line's liquid is (M53).
    if composition.holds_gas_and_liquid(slate) {
        return Ok(composition.condensed_density(slate).value());
    }
    Ok(composition
        .density_at(slate, Pascal(pressure), temperature)
        .map_err(|e| SimError::Numerical(format!("pipe {} ({eid:?}): {e}", pipe.name)))?
        .value())
}

/// The body of `compile_edge_with`: one compile at one density, its stream read
/// at `upwind_node` (`density_upwind`). `two_phase_override` replaces the
/// two-phase state the iterate gives, which is how the density slope compiles
/// its two sides.
#[allow(clippy::too_many_arguments)] // one argument per input the compile reads
fn compile_edge_at(
    graph: &PlantGraph,
    eid: EdgeId,
    slate: &Slate,
    previous_states: &NodeStates,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
    upwind_node: NodeId,
    two_phase_override: Option<TwoPhaseDensity>,
) -> Result<CompiledEdge, SimError> {
    let (src, tgt) = graph.endpoints(eid);
    let pipe = graph.pipe(eid);
    // A BOIL-OFF VENT compiles to a closed branch and returns before anything
    // else is read — above the density lookup on purpose, because a vent has no
    // hydraulics at all and must not be able to fail on a property it does not
    // use. `alpha = +∞` is what `conducts` already reads as closed, so the vent
    // contributes nothing to any node's residual, nothing to the throughput and
    // nothing to the per-node scale `grade_nodes` stops on. Its flow is written
    // by `Engine::tick` from the holdup's enthalpy balance (docs/DESIGN.md §14).
    // A tank's OVERFLOW is the same kind of edge (M23, §27 fork 3): its flow is
    // whatever stood above the brim at the end of the tick, written by the engine.
    if pipe.leak.is_engine_written() {
        return Ok(closed_edge(src, tgt));
    }
    let upwind = pressures[&upwind_node].max(RHO_EVAL_P_FLOOR);
    // A running pump's outlet on a flashing plant is characterised by what its
    // SUCTION offers, at the pump's pressure (M54, docs/DESIGN.md §59).
    let (rho, two_phase) = if let Some(given) = two_phase_override {
        // A side of the density slope: its density is given, and nothing below
        // reads the iterate's (M92.4d).
        (given.mixture.value(), Some(given))
    } else if is_two_phase_pump_outlet(graph, eid, flash) {
        suction_offer(graph, slate, previous_states, src, upwind, flash)?
    } else {
        (
            liquid_density(graph, slate, previous_states, eid, upwind_node, upwind)?,
            // A stream partly vapour at its upwind node flows at its homogeneous
            // density there, at this iterate's pressure (M53, docs/DESIGN.md §58
            // fork 3). Absent under `NoLineFlash`, which leaves `rho` the bits it
            // was.
            two_phase_density(
                graph,
                slate,
                previous_states,
                eid,
                upwind_node,
                Pascal(upwind),
                flash,
            )?,
        )
    };
    let heated_share = two_phase.map_or(1.0, |d| d.liquid_volume_share);
    let rho = two_phase.map_or(rho, |d| d.mixture.value());

    // A LEAK ORIFICE compiles to its own characteristic and nothing else, and
    // returns here rather than falling through: it has no pipe geometry to
    // resist with, no elevation to offset by, and no device at its source to
    // fold in (its source is the junction the loader split the pipe at). The
    // early return is what makes `beta = 0` structural — see
    // `QuadraticBranch::orifice` for what depends on that, and
    // `finalize`'s back-feed refusal for who.
    if let LeakRole::Orifice { area } = pipe.leak {
        let mut branch = QuadraticBranch::orifice(area.value(), ORIFICE_CD, rho);
        // In GAS service the hole is the isentropic nozzle law (M37,
        // docs/DESIGN.md §41): a hole venting a pressurised gas line to
        // atmosphere chokes above a drop of about half its absolute pressure, and
        // Torricelli there would overpredict exactly the number a leak exists to
        // report — the reason M6 refused it, here and at load, until now. The
        // branch keeps `beta = 0` and the sign of `dp`, so the back-feed refusal
        // below is unchanged; a dormant hole is returned closed before `γ` is
        // read.
        // A stream of gas AND liquid is not a gas here (M92.2b, docs/DESIGN.md
        // §89.3): it takes the two-flash jet below, as a boiling one does.
        let mixed = pipe.stream.composition.holds_gas_and_liquid(slate);
        if !mixed && pipe.stream.composition.phase(slate)? == Phase::Gas {
            let comp = &pipe.stream.composition;
            let gamma = comp.mixture_cp(slate).value() / comp.mixture_cv(slate).value();
            if !gamma.is_finite() || gamma <= 1.0 {
                return Err(SimError::Numerical(format!(
                    "leak orifice '{}' ({eid:?}) carries a gas whose cp/cv = {gamma:.4} \
                     is not above 1, so it has no choke to size the hole by",
                    pipe.name
                )));
            }
            let dp = pressures[&src] - pressures[&tgt];
            branch = gas_orifice(branch, dp, upwind, gamma);
            if branch.alpha.is_nan() || branch.alpha <= 0.0 {
                return Err(SimError::Numerical(format!(
                    "leak orifice '{}' ({eid:?}) compiled to a resistance of {:e} in gas \
                     service (γ = {gamma:.4}, upstream {upwind:e} Pa)",
                    pipe.name, branch.alpha
                )));
            }
        } else if flash.model.carries_vapour() && branch.alpha.is_finite() {
            // On a plant whose line flash carries vapour an open hole is Leung's
            // ω jet (M62.4d, docs/DESIGN.md §67.15) wherever its stream boils
            // through it: choked as a boiling jet chokes. A stream that stays
            // liquid to the downstream keeps Torricelli bit for bit.
            //
            // A stream of hydrogen and oil (M92.2b, docs/DESIGN.md §89.3)
            // takes the same jet, its ω from the same two flashes of the
            // mixture (the gas member's law in them), and always as a stream
            // already releasing vapour at its upwind pressure (`η_s = 1`):
            // the mixed flash answers a density there even with every bit of
            // its gas dissolved, so ω then comes out from what the 10 % drop
            // releases, and zero — Torricelli, the most a hole passes — where
            // it releases nothing.
            //
            // A stream that reaches the hole ALL VAPOUR (steam) is an ideal gas
            // through it, the isentropic nozzle a gas hole is (M63.3,
            // docs/DESIGN.md §68.3): the ω jet on two isenthalpic flashes took
            // it as an isothermal gas, 9 % short (ledger row B67).
            let downwind = if upwind_node == src { tgt } else { src };
            let vapour = vapour_inlet(graph, slate, previous_states, eid, upwind_node, flash)?;
            let mut as_gas = None;
            if let Some((gamma, gas)) = vapour {
                let dp = pressures[&src] - pressures[&tgt];
                let nozzle = gas_orifice(branch, dp, upwind, gamma);
                if gas == 1.0 {
                    branch = nozzle;
                }
                as_gas = Some((gas, nozzle));
                if !branch.alpha.is_finite() || branch.alpha <= 0.0 {
                    return Err(SimError::Numerical(format!(
                        "leak orifice '{}' ({eid:?}) compiled to a resistance of {:e} on \
                         an all-vapour stream (γ = {gamma:.4}, upstream {upwind:e} Pa)",
                        pipe.name, branch.alpha
                    )));
                }
            }
            let part = as_gas.filter(|(gas, _)| *gas < 1.0);
            let two_phase = if as_gas.is_none() || part.is_some() {
                flashing_inlet(
                    graph,
                    slate,
                    previous_states,
                    eid,
                    upwind_node,
                    (upwind, pressures[&downwind]),
                    flash,
                )?
            } else {
                None
            };
            if let Some((eta_s, omega)) = two_phase {
                let dp = pressures[&src] - pressures[&tgt];
                branch = flashing_orifice(branch, dp, upwind, eta_s, omega);
                if !branch.alpha.is_finite() || branch.alpha <= 0.0 {
                    return Err(SimError::Numerical(format!(
                        "leak orifice '{}' ({eid:?}) compiled to a resistance of {:e} as a \
                         boiling jet (η_s = {eta_s:.6}, ω = {omega:.4}, upstream {upwind:e} Pa)",
                        pipe.name, branch.alpha
                    )));
                }
            }
            if let Some((gas, nozzle)) = part {
                branch = blend_flows(gas, nozzle, branch);
            }
        }
        debug_assert_eq!(branch.beta, 0.0, "an orifice branch must carry no offset");
        let conducts = branch.alpha.is_finite() && branch.alpha > 0.0;
        return Ok(CompiledEdge {
            src,
            tgt,
            branch,
            rho,
            conducts,
            relief_opening_log_slope: 0.0,
            check_opening_log_slope: 0.0,
            check_band: None,
            pump_suction: None,
            density_slope: None,
            heated_share: 1.0,
            pump_two_phase: None,
            compressor_liquid: None,
            choke: None,
            shares: [1.0; 2],
        });
    }

    // Darcy–Weisbach resistance; a valid pipe always contributes k > 0, which
    // keeps α_tot > 0 so the closed-form inverse never divides by zero.
    let k = pipe_resistance(
        pipe.friction_factor,
        pipe.length.value(),
        pipe.diameter.value(),
        rho,
    );
    if !k.is_finite() || k <= 0.0 {
        return Err(SimError::Numerical(format!(
            "pipe {} ({eid:?}) has non-positive resistance k={k:.3e} (bad length/diameter/friction/ρ)",
            pipe.name
        )));
    }
    // Static head β = ρ·g·Δz (Δz = downstream − upstream elevation).
    let elev_head = rho * G * pipe.elevation_change.value();
    let dp = pressures[&src] - pressures[&tgt];
    let mut branch = QuadraticBranch::pipe(k, elev_head);
    let pipe_alpha = branch.alpha;
    // A relief valve's `(snapped opening, d opening / d P_src)`, for the log slope
    // below. Stays `None` on every other edge.
    let mut relief: Option<(f64, f64)> = None;
    // A check valve's `(snapped opening, d opening / dS)`, likewise.
    let mut check: Option<(f64, f64)> = None;
    let mut check_band: Option<CheckBand> = None;
    let mut pump_suction: Option<PumpSuctionSlope> = None;
    // A choking valve's slope through its jet (M62.6c), likewise.
    let mut choke: Option<ChokeSlope> = None;
    let mut pump_two_phase: Option<PumpTwoPhase> = None;
    let mut compressor_liquid: Option<f64> = None;

    match &graph.node(src).kind {
        NodeKind::Pump {
            h0,
            a,
            on,
            suction,
            gas_locked,
            gas_pocket,
            ..
        } => {
            let h0_eff = if *on { h0.value() } else { 0.0 };
            match suction {
                // A cavitating pump delivers `φ·H(Q)` (M50, docs/DESIGN.md §55):
                // its whole curve scaled, so the head is down 3% at NPSH3 at
                // EVERY flow, which is how NPSH3 is measured — at constant flow.
                // `NPSHa` reads the pump's OWN node: its suction while the flow
                // runs forward. In reverse that node is the pump's outlet, and
                // this fidelity does not refuse reverse flow through a pump
                // (`pump_pressure_rise`), so it is read there all the same — the
                // relief spring's convention, a pressure at the device itself.
                // An off pump has no head to lose and skips it.
                Some(PumpSuction {
                    npsh_required,
                    bubble_pressure: Some(bubble),
                }) if *on => {
                    let rho_g = rho * G;
                    let npsh_available = (pressures[&src] - bubble.value()) / rho_g;
                    let sigma = npsh_available / npsh_required.value();
                    let head_fraction = cavitation_head_fraction(sigma);
                    let dsigma_dp = 1.0 / (rho_g * npsh_required.value());
                    let dphi_dp = cavitation_head_fraction_dsigma(sigma) * dsigma_dp;
                    let pump = QuadraticBranch::pump(h0_eff, *a, rho, G);
                    branch = branch.in_series(QuadraticBranch {
                        alpha: head_fraction * pump.alpha,
                        beta: head_fraction * pump.beta,
                    });
                    pump_suction = Some(PumpSuctionSlope {
                        npsh_available,
                        head_fraction,
                        dalpha_dp: dphi_dp * pump.alpha,
                        dbeta_dp: dphi_dp * pump.beta,
                        sigma,
                        dsigma_dp,
                        shutoff_head: -pump.beta,
                    });
                }
                _ => {
                    // A stopped pump is a locked rotor's resistance (C35,
                    // docs/DESIGN.md §84), its direction the one the edge last
                    // ran — fixed for the solve, so the branch stays one smooth
                    // law within it; a reversal takes the reverse side a tick
                    // later, as a line's stored flow does.
                    let pump = if *on {
                        QuadraticBranch::pump(h0_eff, *a, rho, G)
                    } else {
                        let forward = pipe.stream.mass_flow.value() >= 0.0;
                        QuadraticBranch::stopped_pump(*a, rho, G, forward)
                    };
                    // A running pump whose inlet is partly vapour delivers
                    // `(1 − M_H(α))·H(Q)` (M54, docs/DESIGN.md §59): RELAP5's
                    // multiplier on the vapour's share of its inlet's volume,
                    // its whole curve scaled as M50's cavitating pump is. Its
                    // inlet is its own node at its own pressure — the stream this
                    // branch carries whenever `density_upwind` read the pump.
                    let inlet = if is_two_phase_pump_outlet(graph, eid, flash) {
                        two_phase
                    } else {
                        None
                    };
                    // A gas-locked pump makes no head at all, whatever its suction
                    // offers now (M54, docs/DESIGN.md §59.2): the table's fully
                    // degraded point, held until a person vents it. Short of that,
                    // the gas its eye has collected takes its share of the push
                    // the suction leaves (M55.1, §60.1) — a number the engine
                    // moved between ticks, fixed for this solve.
                    let pocket = 1.0 - *gas_pocket;
                    let push = |head_multiplier: f64| {
                        if *gas_locked {
                            0.0
                        } else {
                            (1.0 - head_multiplier) * pocket
                        }
                    };
                    match inlet {
                        Some(d) => {
                            let void_fraction = 1.0 - d.liquid_volume_share;
                            let head_multiplier = two_phase_head_multiplier(void_fraction);
                            let pump_branch = QuadraticBranch {
                                alpha: push(head_multiplier) * pump.alpha,
                                beta: push(head_multiplier) * pump.beta,
                            };
                            branch = branch.in_series(pump_branch);
                            pump_two_phase = Some(PumpTwoPhase {
                                void_fraction,
                                head_multiplier,
                                pump_branch,
                            });
                        }
                        None if *gas_locked && *on => {}
                        None if *gas_pocket > 0.0 && *on => {
                            branch = branch.in_series(QuadraticBranch {
                                alpha: push(0.0) * pump.alpha,
                                beta: push(0.0) * pump.beta,
                            })
                        }
                        None => branch = branch.in_series(pump),
                    }
                }
            }
        }
        // A compressor folds as a pump does, its head a polytropic one in J/kg
        // read at the suction density `rho` (this edge's upwind is its own
        // node, `density_upwind`), corrected for compressibility at the shutoff
        // head (M59.1, docs/DESIGN.md §64.3). Gas only, refused at load; the
        // engine's own guard here (rule 5), since γ is read off the stream.
        NodeKind::Compressor {
            head,
            a,
            polytropic_efficiency,
            on,
            liquid: None,
        } => {
            let comp = &pipe.stream.composition;
            if comp.phase(slate)? != Phase::Gas {
                return Err(SimError::Numerical(format!(
                    "compressor '{}' ({src:?}) is fed a stream that is not a gas: its head \
                     is a polytropic one (docs/DESIGN.md §64.3)",
                    graph.node(src).name
                )));
            }
            let gamma = compressor_gamma(graph, src, comp, slate)?;
            let head_eff = if *on { head.value() } else { 0.0 };
            // σ = (k−1)/k = (γ−1)/(γ·η_p): the polytropic exponent from the
            // isentropic one and the efficiency.
            let sigma = (gamma - 1.0) / (gamma * polytropic_efficiency);
            let multiplier = compressor_multiplier(head_eff, rho / upwind, sigma);
            branch = branch.in_series(QuadraticBranch::compressor(head_eff, *a, rho, multiplier));
        }
        // On a plant whose streams hold gas and liquid, oil may ride in with
        // the gas (M92.4b, docs/DESIGN.md §89.8). The head raises the pressure
        // of the GAS alone: its own mass per volume drawn, `q·ρ`, where a dry
        // machine reads `ρ`. The liquid gains no pressure from the impeller and
        // costs its share of the curve's droop, so more of it always means less
        // rise, down to none for a stream all liquid. A damaged machine loses that
        // share of its push and keeps its whole droop, so one worn out resists
        // as a stopped one does.
        NodeKind::Compressor {
            head,
            a,
            polytropic_efficiency,
            on,
            liquid: Some(guard),
        } => {
            // What its suction line offers, as `rho` and `two_phase` above are
            // (`suction_offer`), not what last passed through the machine.
            let comp = graph
                .incident(src)
                .into_iter()
                .find(|(_, _, incoming)| *incoming)
                .map_or(&pipe.stream.composition, |(inflow, upstream, _)| {
                    composition_from(graph, previous_states, inflow, upstream)
                });
            let (liquid_share, vapour) = match two_phase {
                Some(d) => (d.liquid_volume_share, d.vapour.value()),
                None if comp.holds_gas_and_liquid(slate) || comp.phase(slate)? == Phase::Liquid => {
                    (1.0, 0.0)
                }
                None => (0.0, rho),
            };
            let head_eff = if *on { head.value() } else { 0.0 };
            let multiplier = if vapour > 0.0 && liquid_share < 1.0 {
                let gas = comp.gas_part(slate);
                // A vapour with no declared gas in it has no cp/cv the slate
                // knows: the incompressible fan law, the multiplier's own limit.
                match gas {
                    Some(gas) => {
                        let gamma = compressor_gamma(graph, src, &gas, slate)?;
                        let sigma = (gamma - 1.0) / (gamma * polytropic_efficiency);
                        let gas_density = vapour / (1.0 - liquid_share);
                        compressor_multiplier(head_eff, gas_density / upwind, sigma)
                    }
                    None => 1.0,
                }
            } else {
                1.0
            };
            let droop = QuadraticBranch::compressor(0.0, *a, rho, multiplier);
            let push = QuadraticBranch::compressor(head_eff, 0.0, vapour, multiplier);
            branch = branch.in_series(QuadraticBranch {
                alpha: droop.alpha,
                beta: (1.0 - guard.damage) * push.beta,
            });
            compressor_liquid = on.then_some(liquid_share);
        }
        // A relief valve IS a valve here — same coefficient, same ISA gas law,
        // same fold — and differs only in where `opening` comes from: the plant
        // state rather than an operator setpoint (DESIGN §3a fork 5). Sharing one
        // arm is what guarantees the two cannot drift apart in the element
        // physics, which is the same reason `Cooler` shares `heat_load` with
        // `Furnace` rather than owning a second copy of it.
        //
        // **The pressure the SPRING senses is not the pressure the GAS LAW uses**,
        // and the two are deliberately different reads. A PSV's spring is loaded
        // by the pressure at its own inlet flange — the node's own pressure,
        // whichever way the flow happens to run — while `x` needs the upwind
        // THERMODYNAMIC state. They coincide whenever the valve is relieving,
        // which is the only regime it is designed for; they differ under the
        // reverse flow this fidelity does not refuse.
        kind @ (NodeKind::Valve { .. } | NodeKind::ReliefValve { .. }) => {
            let (cv_max, opening, x_t) = match kind {
                NodeKind::Valve {
                    cv_max,
                    opening,
                    x_t,
                } => (cv_max, *opening, x_t),
                // A LIFTED pop valve is at full lift whatever its inlet reads,
                // and its opening has no slope (M48, docs/DESIGN.md §53 fork 2);
                // the latch itself moves only between ticks.
                NodeKind::ReliefValve {
                    blowdown: Some(Blowdown { lifted: true, .. }),
                    cv_max,
                    x_t,
                    ..
                } => (cv_max, 1.0, x_t),
                NodeKind::ReliefValve {
                    cv_max,
                    set_pressure,
                    accumulation,
                    x_t,
                    ..
                } => (
                    cv_max,
                    relief_opening(pressures[&src], set_pressure.value(), accumulation.value()),
                    x_t,
                ),
                _ => unreachable!("outer pattern admits only the two valve kinds"),
            };
            let opening = &opening;
            let op = if *opening < OPEN_EPS { 0.0 } else { *opening };
            match kind {
                NodeKind::ReliefValve {
                    blowdown: Some(Blowdown { lifted: true, .. }),
                    ..
                } => relief = Some((op, 0.0)),
                NodeKind::ReliefValve {
                    set_pressure,
                    accumulation,
                    ..
                } => {
                    relief = Some((
                        op,
                        relief_opening_slope(
                            pressures[&src],
                            set_pressure.value(),
                            accumulation.value(),
                        ),
                    ));
                }
                _ => {}
            }
            let rho_rel = rho / RHO_WATER_REF;
            let liquid = QuadraticBranch::valve(*cv_max, op, rho_rel);
            let downwind = if upwind_node == src { tgt } else { src };
            (branch, choke) = fold_valve(
                graph,
                src,
                eid,
                slate,
                previous_states,
                upwind_node,
                (branch, liquid),
                *x_t,
                (dp, upwind, pressures[&downwind]),
                flash,
            )?;
        }
        // A check valve is a valve whose opening is read off the FORWARD DRIVE
        // across this branch, `S = dp − β` with `β` the outlet pipe's static head
        // (M30, docs/DESIGN.md §33). `flow` has the sign of `S`, so "shut at
        // `S ≤ 0`" is exactly "would run backwards": reverse flow is zero by
        // `α = +∞`, not by a threshold.
        //
        // In gas service the valve that opening sets is folded exactly as a
        // `Valve`'s is (M31, §34): the opening comes first, from the drive, and
        // the fold splits the drive between valve and pipe afterwards, so nothing
        // is circular. The disc still reads the whole branch's drive rather than
        // the valve's own share the fold computes (row E26, gas or liquid).
        NodeKind::CheckValve {
            cv_max,
            full_open,
            x_t,
        } => {
            let drive = dp - branch.beta;
            let opening = check_opening(drive, full_open.value());
            let op = if opening < OPEN_EPS { 0.0 } else { opening };
            check = Some((op, check_opening_slope(drive, full_open.value())));
            check_band = Some(CheckBand {
                drive,
                full_open: full_open.value(),
            });
            let rho_rel = rho / RHO_WATER_REF;
            let liquid = QuadraticBranch::valve(*cv_max, op, rho_rel);
            let downwind = if upwind_node == src { tgt } else { src };
            (branch, choke) = fold_valve(
                graph,
                src,
                eid,
                slate,
                previous_states,
                upwind_node,
                (branch, liquid),
                *x_t,
                (dp, upwind, pressures[&downwind]),
                flash,
            )?;
        }
        _ => {}
    }

    // A two-phase pump's branch is its inlet's; the stream its flow CARRIES is
    // whichever end it comes from (M54, docs/DESIGN.md §59). Forward, the inlet's
    // — already `rho`. Backward (a pump too weak to hold its discharge), the
    // discharge's, so a dead pump's line runs back full of the liquid behind it
    // rather than of its own inlet's bubbles. At zero drive both carry nothing,
    // so the mass flow is continuous; its slope jumps by the two densities' ratio.
    let (rho, heated_share) =
        if is_two_phase_pump_outlet(graph, eid, flash) && dp - branch.beta < 0.0 {
            let outlet_pressure = pressures[&tgt].max(RHO_EVAL_P_FLOOR);
            match two_phase_density(
                graph,
                slate,
                previous_states,
                eid,
                tgt,
                Pascal(outlet_pressure),
                flash,
            )? {
                Some(d) => (d.mixture.value(), d.liquid_volume_share),
                None => (
                    liquid_density(graph, slate, previous_states, eid, tgt, outlet_pressure)?,
                    1.0,
                ),
            }
        } else {
            (rho, heated_share)
        };
    let conducts = branch.alpha.is_finite() && branch.alpha > 0.0;
    let relief_opening_log_slope = match relief {
        Some((op, slope)) => opening_log_slope(graph, src, pipe_alpha, branch.alpha, op, slope)?,
        None => 0.0,
    };
    let check_opening_log_slope = match check {
        Some((op, slope)) => opening_log_slope(graph, src, pipe_alpha, branch.alpha, op, slope)?,
        None => 0.0,
    };
    Ok(CompiledEdge {
        src,
        tgt,
        branch,
        rho,
        conducts,
        relief_opening_log_slope,
        check_opening_log_slope,
        check_band,
        pump_suction,
        density_slope: None,
        heated_share,
        pump_two_phase,
        compressor_liquid,
        choke,
        shares: [
            displaced_gas(graph, eid, slate, previous_states, flash, src, upwind_node)?,
            displaced_gas(graph, eid, slate, previous_states, flash, tgt, upwind_node)?,
        ],
    })
}

/// The shares (`CompiledEdge::shares`) of every edge at a separator were each to
/// flow the way its pipe is declared, and nothing on a plant with none (M92.3a,
/// docs/DESIGN.md §89.5): what the game solver weighs its groups by, the same
/// whichever way an iterate happens to flow.
pub(crate) fn declared_shares(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    flash: LineFlash<'_>,
) -> Result<BTreeMap<EdgeId, [f64; 2]>, SimError> {
    let mut shares = BTreeMap::new();
    for nid in graph.node_ids() {
        if !matches!(graph.node(nid).kind, NodeKind::Separator(_)) {
            continue;
        }
        for (eid, _, _) in graph.incident(nid) {
            let (src, tgt) = graph.endpoints(eid);
            let at = |end| displaced_gas(graph, eid, slate, previous_states, flash, end, src);
            shares.insert(eid, [at(src)?, at(tgt)?]);
        }
    }
    Ok(shares)
}

/// What a kilogram crossing `end`'s boundary along `eid` counts as in `end`'s
/// own balance (M92.3a, docs/DESIGN.md §89.5): `1.0` everywhere but at a
/// separator.
///
/// A separator's pressure is set by the VOLUME its streams bring, not their
/// mass: `Σ v_e·ṁ_e·dt = (V_gas/P)·ΔP`, a rigid drum's volume balance with its
/// liquid incompressible and its gas ideal. Times the gas's density, the right
/// side is the capacitance term every vessel has, `C·ΔP` with `C = V_gas·M̄/
/// (R·T)`, and each stream counts by the gas it displaces, `v·ρ_gas`: one for
/// the gas leaving the top, `ρ_gas/ρ_liquid` (about 1 %) for the liquid
/// leaving the bottom, between them for a feed of both, read at the density
/// it has at the drum's own pressure. Fixed over the tick, as the vessel's
/// capacitance is.
fn displaced_gas(
    graph: &PlantGraph,
    eid: EdgeId,
    slate: &Slate,
    previous_states: &NodeStates,
    flash: LineFlash<'_>,
    end: NodeId,
    upwind_node: NodeId,
) -> Result<f64, SimError> {
    let NodeKind::Separator(drum) = &graph.node(end).kind else {
        return Ok(1.0);
    };
    let gas = drum.contents.gas.density.value();
    if upwind_node == end {
        return Ok(gas / drum.leaving(eid).density.value());
    }
    let at = drum.contents.pressure;
    let density =
        match two_phase_density(graph, slate, previous_states, eid, upwind_node, at, flash)? {
            Some(mixed) => mixed.mixture.value(),
            None => liquid_density(graph, slate, previous_states, eid, upwind_node, at.value())?,
        };
    Ok(gas / density)
}

/// A control or check valve composed with the pipe it discharges through, and
/// its `ChokeSlope` where its law chokes — one owner for both arms of
/// `compile_edge` (M63.3, docs/DESIGN.md §68.3):
///
/// - **All vapour on a plant that boils** (`vapour_inlet`): an ideal gas
///   through the valve, `fold_vapour_valve` — the ISA gas law on the valve's
///   declared `x_t`, or an ideal nozzle without one. On such a plant `x_t` is
///   read here, and for a stream of a declared gas, which only
///   `"equilibrium_with_gases"` admits there (M92.1), in gas service below.
/// - **Otherwise** `fold_gas_service`: the ISA fold in gas service, the liquid
///   fold in liquid service, and a valve whose stream boils across it
///   (`valve_flashing`, dormant behind its gate, ledger row B63) Leung's jet.
#[allow(clippy::too_many_arguments)]
fn fold_valve(
    graph: &PlantGraph,
    src: NodeId,
    eid: EdgeId,
    slate: &Slate,
    previous_states: &NodeStates,
    upwind_node: NodeId,
    (branch, liquid): (QuadraticBranch, QuadraticBranch),
    x_t: Option<f64>,
    (dp, upwind, downwind_pressure): (f64, f64, f64),
    flash: LineFlash<'_>,
) -> Result<(QuadraticBranch, Option<ChokeSlope>), SimError> {
    let pipe = graph.pipe(eid);
    let upwind_is_src = upwind_node == src;
    let mut as_gas = None;
    if let Some((gamma, gas)) =
        vapour_inlet(graph, slate, previous_states, eid, upwind_node, flash)?
    {
        if let Some(x_t) = x_t {
            let x_choke = specific_heat_ratio_factor(gamma) * x_t;
            if !x_choke.is_finite() || x_choke <= 0.0 {
                return Err(SimError::Numerical(format!(
                    "valve '{}' has a non-positive critical pressure-drop ratio \
                     F_k·x_T = {x_choke:.3e} on its vapour (γ = {gamma:.4}, x_T = {x_t})",
                    graph.node(src).name
                )));
            }
        }
        let folded = fold_vapour_valve(branch, liquid, dp, upwind, gamma, x_t);
        let fold =
            |dp: f64, at: f64| Ok(fold_vapour_valve(branch, liquid, dp, at, gamma, x_t).alpha);
        let choke = choke_slope(dp, upwind, upwind_is_src, fold, folded)?;
        if gas == 1.0 {
            return Ok((folded, choke));
        }
        as_gas = Some((gas, folded, choke));
    }
    // A gas a little condensed passes some of its flow as the gas and the rest
    // as the two-phase stream (`gas_law_share`), the slopes in those parts.
    let blend = |folded: QuadraticBranch, choke: Option<ChokeSlope>| {
        let Some((gas, gas_folded, gas_choke)) = as_gas else {
            return (folded, choke);
        };
        let whole = blend_flows(gas, gas_folded, folded);
        let part = gas * (whole.alpha / gas_folded.alpha).sqrt();
        if !part.is_finite() {
            return (whole, None);
        }
        let none = ChokeSlope { src: 0.0, tgt: 0.0 };
        let (g, l) = (gas_choke.unwrap_or(none), choke.unwrap_or(none));
        let slope = ChokeSlope {
            src: part * g.src + (1.0 - part) * l.src,
            tgt: part * g.tgt + (1.0 - part) * l.tgt,
        };
        (whole, (slope != none).then_some(slope))
    };
    // On a plant that boils, `x_t` is the vapour's alone — except for a stream
    // of a declared gas, which only `"equilibrium_with_gases"` admits beside a
    // boiling line (M92.1, docs/DESIGN.md §89.1): that valve is in gas service
    // as on any plant.
    let composition = &pipe.stream.composition;
    let gas_service =
        !composition.holds_gas_and_liquid(slate) && composition.phase(slate)? == Phase::Gas;
    let gas_x_t = if flash.model.carries_vapour() && !gas_service {
        None
    } else {
        x_t
    };
    let flashing = valve_flashing(
        graph,
        slate,
        previous_states,
        eid,
        upwind_node,
        (upwind, downwind_pressure),
        flash,
        gas_x_t.is_some(),
    )?;
    let folded = fold_gas_service(
        graph, src, pipe, slate, branch, liquid, gas_x_t, dp, upwind, flashing,
    )?;
    if flashing.is_none() {
        return Ok(blend(folded, None));
    }
    // The inlet's `(η_s, ω)` move with its pressure: read afresh at each side
    // of the difference.
    let fold = |dp: f64, at: f64| -> Result<f64, SimError> {
        Ok(
            match valve_flashing(
                graph,
                slate,
                previous_states,
                eid,
                upwind_node,
                (at, downwind_pressure),
                flash,
                false,
            )? {
                Some((eta, omega)) => fold_flashing_valve(branch, liquid, dp, at, eta, omega).alpha,
                None => branch.in_series(liquid).alpha,
            },
        )
    };
    let choke = choke_slope(dp, upwind, upwind_is_src, fold, folded)?;
    Ok(blend(folded, choke))
}

/// A choking valve's `ChokeSlope` at the iterate (M62.6c, docs/DESIGN.md
/// §67.20): `α_eff` refolded by `fold(dp, p_inlet)` with each end's pressure
/// moved by `±DENSITY_SLOPE_DELTA` — the drop with it, and the inlet's pressure
/// where that end is upwind (a boiling inlet's `(η_s, ω)` read afresh there:
/// near its bubble pressure ω moves fast with it) — and `∂ ln Q/∂α = −1/(2α)`
/// at the frozen branch. The inlet's DENSITY is not moved here: `DensitySlope` carries
/// that share. `None` where the fold left the liquid branch (no jet to move).
fn choke_slope(
    dp: f64,
    p_up: f64,
    upwind_is_src: bool,
    fold: impl Fn(f64, f64) -> Result<f64, SimError>,
    folded: QuadraticBranch,
) -> Result<Option<ChokeSlope>, SimError> {
    if !folded.alpha.is_finite() || folded.alpha <= 0.0 {
        return Ok(None);
    }
    let delta = DENSITY_SLOPE_DELTA;
    let alpha_at = |dp: f64, at: f64| fold(dp, at.max(RHO_EVAL_P_FLOOR));
    let (src_up, tgt_up) = if upwind_is_src {
        (delta, 0.0)
    } else {
        (0.0, delta)
    };
    let d_src = (alpha_at(dp + delta, p_up + src_up)? - alpha_at(dp - delta, p_up - src_up)?)
        / (2.0 * delta);
    let d_tgt = (alpha_at(dp - delta, p_up + tgt_up)? - alpha_at(dp + delta, p_up - tgt_up)?)
        / (2.0 * delta);
    let k = -1.0 / (2.0 * folded.alpha);
    let slope = ChokeSlope {
        src: k * d_src,
        tgt: k * d_tgt,
    };
    Ok(
        (slope.src.is_finite() && slope.tgt.is_finite() && (slope.src != 0.0 || slope.tgt != 0.0))
            .then_some(slope),
    )
}

/// Compose a valve of any kind with the pipe it discharges through: in closed
/// form in liquid service, through the ISA compressible fold in gas service.
///
/// **One owner for all three valve kinds** (M31, docs/DESIGN.md §34). The
/// relief valve shares `Valve`'s arm for exactly this reason — two copies of the
/// element physics can drift apart — and the check valve, which has its own arm
/// because its opening reads a different quantity, reaches the same law here
/// rather than through a copy of it.
///
/// `x_t = Some`: gas service. `p_up` is the UPWIND node's pressure, deliberately
/// not `src`'s — the fold-at-source convention puts `src` at the valve, and it
/// is the valve's inlet only while the flow runs forward. In reverse the inlet is
/// `tgt`, and `x` is taken from `|dp − β|` against whichever end is upwind so the
/// branch stays odd about `β` (DESIGN §3a fork 6). `ρ` needs no such care: it is
/// already the upwind value by construction.
///
/// `x_t = None`: for a LIQUID stream that is correct and the branch is
/// bit-identical to pre-M5.4. For a GAS stream it is the silent wrong number
/// M5.4 exists to refuse — the incompressible law on a compressible fluid,
/// finite, deterministic, mass-conserving and overpredicting exactly where a
/// relief is read. The loader already refuses that pairing
/// (`require_gas_valve_x_t`, off M5.2's topological analysis), so this is a
/// SECOND door on the same correspondence — and it exists because the loader is
/// not the only way in: the invariant proptests build a `PlantGraph` directly
/// and never call `build_engine`.
///
/// `flashing = Some((η_s, ω))`: liquid service whose stream boils across the
/// valve (`valve_flashing`, M62.6b, docs/DESIGN.md §67.19) — Leung's ω jet on
/// the valve's share of the drop, `fold_flashing_valve`. `None` keeps the
/// liquid fold bit for bit.
#[allow(clippy::too_many_arguments)]
fn fold_gas_service(
    graph: &PlantGraph,
    src: NodeId,
    pipe: &Pipe,
    slate: &Slate,
    branch: QuadraticBranch,
    liquid: QuadraticBranch,
    x_t: Option<f64>,
    dp: f64,
    upwind: f64,
    flashing: Option<(f64, f64)>,
) -> Result<QuadraticBranch, SimError> {
    match x_t {
        Some(x_t) => {
            let comp = &pipe.stream.composition;
            let gamma = comp.mixture_cp(slate).value() / comp.mixture_cv(slate).value();
            let x_choke = specific_heat_ratio_factor(gamma) * x_t;
            if !x_choke.is_finite() || x_choke <= 0.0 {
                return Err(SimError::Numerical(format!(
                    "valve '{}' has a non-positive critical pressure-drop ratio \
                     F_k·x_T = {x_choke:.3e} (γ = {gamma:.4}, x_T = {x_t})",
                    graph.node(src).name
                )));
            }
            Ok(fold_gas_valve(
                branch,
                liquid,
                dp,
                upwind,
                x_choke,
                CHOKE_BLEND,
            ))
        }
        None => {
            // A stream of gas and liquid takes the liquid law at its mixture's
            // density, as a boiling liquid does (M53 fork 4; M92.1,
            // docs/DESIGN.md §89.1): its choke is B63's, open.
            let composition = &pipe.stream.composition;
            if !composition.holds_gas_and_liquid(slate) && composition.phase(slate)? == Phase::Gas {
                return Err(SimError::Numerical(format!(
                    "valve '{}' carries a gas-phase stream but has no x_T, so the \
                     incompressible sizing law would be applied to a compressible \
                     fluid (docs/DESIGN.md §3a fork 4)",
                    graph.node(src).name
                )));
            }
            Ok(match flashing {
                None => branch.in_series(liquid),
                Some((eta_s, omega)) => {
                    fold_flashing_valve(branch, liquid, dp, upwind, eta_s, omega)
                }
            })
        }
    }
}

/// A valve's boiling inlet (M62.6b, docs/DESIGN.md §67.19): `(η_s, ω)` for a
/// stream that arrives at the valve ALL VAPOUR — superheated or saturated
/// steam — read as the burst hole reads its inlet (`flashing_inlet`), from the
/// valve's upwind state to the far end of its branch. `None`, and the liquid
/// fold bit for bit: off a plant whose line flash carries vapour, in gas
/// service (the ISA fold's), before the valve has a resolved state (its first
/// tick), and on a stream with any liquid in it — part-liquid flow through a
/// valve chokes too, but needs the solve smoothed where it starts to boil in
/// the valve, and is M62.6c's.
///
/// **Since M63.3 never reached on an all-vapour stream**: `fold_valve` sends
/// steam to the ideal gas law (`vapour_inlet`, docs/DESIGN.md §68.3) before it
/// asks here, so with today's gate this answers `None` on every live path —
/// the ω valve kept, dormant, for part-liquid choking (ledger row B63), whose
/// gate widening opens it to a stream with liquid in it.
#[allow(clippy::too_many_arguments)]
fn valve_flashing(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    eid: EdgeId,
    upwind_node: NodeId,
    (p_up, p_down): (f64, f64),
    flash: LineFlash<'_>,
    gas_service: bool,
) -> Result<Option<(f64, f64)>, SimError> {
    if gas_service || !flash.model.carries_vapour() {
        return Ok(None);
    }
    let all_vapour = leaving_vapour(graph, &previous_states.vapour, upwind_node, eid)
        .is_some_and(|share| share.mass_fraction == 1.0);
    if !all_vapour {
        return Ok(None);
    }
    // The jet is read from where its rounded onset starts — half a band short
    // of the stream's bubble pressure reaching the far end — so a valve whose
    // drop stands in the band does not jump from the liquid law to the rounded
    // flux as the far end crosses that pressure (M62.6c, §67.20). Short of the
    // band the fold IS the liquid law, so reading it early moves nothing.
    flashing_inlet(
        graph,
        slate,
        previous_states,
        eid,
        upwind_node,
        (p_up, p_down - FLASHING_ONSET_BAND * p_up),
        flash,
    )
}

/// A pressure-actuated valve's `d ln ṁ` through its opening [1/Pa], per pascal of
/// whatever the opening reads: `P_src` for a relief valve (M26, docs/DESIGN.md
/// §30), the branch's forward drive for a check valve (M30, §33).
///
/// `ṁ ∝ α_tot^(−½)` with `α_tot = α_pipe + α_v` and `α_v ∝ op^(−2)`, so
/// `∂ln ṁ/∂op = (α_v/α_tot)/op`, times the opening's own slope `dop/dP_src`.
/// Exact for a liquid valve, which composes in closed form. For a gas valve
/// `α_v` is the fold's effective resistance `α_v·(x/x_s)/Y²`, and holding that
/// ratio fixed while the opening moves is an approximation — 1.208e-5 against a
/// centred difference's 1.214e-5 at the twin plant's lift. It changes how fast
/// Newton converges and never where: the line search and the stopping rule both
/// read the true residual.
///
/// `0.0` outside the band (the slope is exactly zero there) and when the opening
/// snapped shut, where the expression is `0·∞/0`. A non-finite result anywhere
/// else is an `Err` rather than a quiet zero (rule 5): a NaN here would reach
/// the LU and be reported as a singular Jacobian, which is the wrong diagnosis.
fn opening_log_slope(
    graph: &PlantGraph,
    src: NodeId,
    pipe_alpha: f64,
    total_alpha: f64,
    opening: f64,
    opening_slope: f64,
) -> Result<f64, SimError> {
    if opening == 0.0 || opening_slope == 0.0 {
        return Ok(0.0);
    }
    // Ohm's law for resistances in series: the valve's share of the total.
    let log_slope = (total_alpha - pipe_alpha) / total_alpha / opening * opening_slope;
    if !log_slope.is_finite() {
        return Err(SimError::Numerical(format!(
            "valve '{}' has a non-finite opening slope d ln ṁ/dP = {log_slope:e} \
             (opening {opening:e}, d opening/dP = {opening_slope:e} 1/Pa, \
             α_pipe = {pipe_alpha:e}, α_total = {total_alpha:e})",
            graph.node(src).name
        )));
    }
    Ok(log_slope)
}

/// Compile every edge's series branch (pipe ∘ device-at-source), keyed by edge,
/// at the given pressure iterate. Called once per solver iteration since M5.2 —
/// see `compile_edge` for why, and why an all-liquid network is unaffected.
pub fn compile_edges(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    pressures: &BTreeMap<NodeId, f64>,
) -> Result<BTreeMap<EdgeId, CompiledEdge>, SimError> {
    compile_edges_with(graph, slate, previous_states, pressures, LineFlash::LIQUID)
}

/// `compile_edges` through a line flash — see `compile_edge_with`.
pub fn compile_edges_with(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
) -> Result<BTreeMap<EdgeId, CompiledEdge>, SimError> {
    let mut compiled = BTreeMap::new();
    for eid in graph.edge_ids() {
        compiled.insert(
            eid,
            compile_edge_with(graph, eid, slate, previous_states, pressures, flash)?,
        );
    }
    Ok(compiled)
}

/// The shared solve prologue: classify, seed, compile, anchor, pin floating —
/// in the one order that is self-consistent, and identical for both fidelities.
///
/// The anchored set comes from the SEED compile, which is exact for every
/// element whose `conducts` is constant through a solve and stale for one whose
/// opening the answer decides. `solve_with_active_anchoring` is what corrects
/// that, by re-running this with an override (M8.0, DESIGN §3c); a direct call
/// here is still the first pass and still classifies from the seed.
pub fn prepare(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    warm_start: &BTreeMap<NodeId, f64>,
) -> Result<Prepared, SimError> {
    prepare_anchored(
        graph,
        slate,
        previous_states,
        warm_start,
        None,
        None,
        &BTreeMap::new(),
        LineFlash::LIQUID,
        &DrawLinePins::default(),
    )
}

/// `prepare`, with the anchored set optionally SUPPLIED rather than derived.
///
/// `Some(set)` is how a later active-set pass runs under the classification the
/// previous pass's ANSWER implies instead of the one its own seed implies. The
/// floating pins below follow the override, so a node that has just become
/// anchored stops being parked and one that has just stopped being anchored
/// starts (DESIGN §3c).
///
/// `previous_pass` carries that pass's pressures, and it feeds the free-node
/// SEED only — never the floating pin. The two look like one thing while there
/// is a single pass and are not: seeding an unknown is a path to an answer, so
/// the nearest available start wins, while a floating node's value is what gets
/// REPORTED for a pressure the plant does not determine. A mid-solve iterate is
/// a fine path and a meaningless report, so the pin keeps reading `warm_start` —
/// the value the node last had while it was determinate, else atmospheric, which
/// is the pre-M8.0 convention untouched.
///
/// `starved` maps each tank this pass solves as STARVED to its supply [kg/s]
/// (`starved_supply`). It is empty on every pass of a tick that starves nothing,
/// and then this is exactly the pre-M24 prologue (docs/DESIGN.md §28 fork 3).
#[allow(clippy::too_many_arguments)] // one argument per input a pass is prepared from
pub fn prepare_anchored(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    warm_start: &BTreeMap<NodeId, f64>,
    previous_pass: Option<&BTreeMap<NodeId, f64>>,
    anchored_override: Option<&BTreeSet<NodeId>>,
    starved: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
    pins: &DrawLinePins,
) -> Result<Prepared, SimError> {
    let classes = classify(graph, slate, starved, pins);

    // Seed every free node before compiling, because a gas edge's density is
    // evaluated at a node pressure. Floating nodes are re-pinned below, once
    // there is an anchored set to tell them apart; the intermediate value
    // reaches only `conducts`, which is sign-of-alpha and cannot differ, and the
    // edges it reaches are inert either way.
    let mut pressures = classes.fixed.clone();
    for &nid in &classes.free {
        // A capacitive node falls back to its OWN `Pⁿ`, never to the cold mean:
        // a 10 bar vessel started at the mean of a 10 bar header and a 0 bar
        // flare would begin its first step somewhere its own mass never was.
        //
        // The warm start still wins where there is one, and that ordering is
        // MEASURED rather than reasoned. `Pⁿ` looks like the more principled
        // seed — it is a fact about the inventory rather than a guess — but the
        // two are not competing on principle: the seed cannot move the answer at
        // all, because `Pⁿ` reaches the residual through `Capacitance`
        // independently of where the iterate starts. It is purely a path, so the
        // question is only which path is shorter, and the previous tick's `P*`
        // is nearer this tick's than `Pⁿ` is — they differ by exactly the
        // accumulation the solve is about to add back. Measured on
        // `knockout_drum` over 200 ticks: 172 Newton iterations for the rule
        // below, 277 for `Pⁿ` unconditionally, 168 for a cold-mean fallback that
        // happens to suit this plant (its two reservoirs bracket the answer) and
        // would not suit a lone vessel. A blowdown to vacuum is 400 under all
        // three. Nothing in the suite can tell any of them apart on the ANSWER,
        // which is the honest statement of what this line is worth.
        let seed = previous_pass
            .and_then(|p| p.get(&nid))
            .or_else(|| warm_start.get(&nid))
            .copied()
            .unwrap_or_else(|| match classes.capacitive.get(&nid) {
                Some(Capacitance::Vessel { p_prev, .. }) => *p_prev,
                // Reachable only when a starved pass has no previous pass to
                // seed from, which the driver never runs: the pass that starves
                // a tank always follows the pass that found it over-drawn. Its
                // pinned pressure is the nearest thing it has to a history.
                Some(Capacitance::Starved { p_pinned, .. }) => *p_pinned,
                // A pass has no pressure of its own to start from: the cold
                // mean, as it had before it consumed.
                Some(Capacitance::Consumed { .. }) | None => classes.cold,
            });
        pressures.insert(nid, seed);
    }

    let compiled = compile_edges_with(graph, slate, previous_states, &pressures, flash)?;
    let anchored = match anchored_override {
        Some(a) => a.clone(),
        None => anchored_set(graph, &compiled, &base_anchors(&classes)),
    };

    // A floating free node's pressure is indeterminate and its edges are inert,
    // so it is parked at its warm-start value or at P_ATM rather than at the
    // cold seed, which means nothing for it.
    for &nid in &classes.free {
        if !anchored.contains(&nid) {
            let seed = warm_start.get(&nid).copied().unwrap_or(P_ATM.value());
            pressures.insert(nid, seed);
        }
    }

    Ok(Prepared {
        classes,
        compiled,
        anchored,
        pressures,
    })
}

/// Classify nodes into fixed/free and compute the cold-start seed.
/// Deterministic: node ids iterate ascending, `free` is ascending, and the seed
/// is a pure function of the pinned pressures.
///
/// A tank in `starved` (mapped to its supply [kg/s]) is FREE, with that supply
/// as its own term, instead of pinned (docs/DESIGN.md §28 fork 2). Any other key
/// is ignored: only a tank can starve, and the driver only ever names tanks.
pub fn classify(
    graph: &PlantGraph,
    slate: &Slate,
    starved: &BTreeMap<NodeId, f64>,
    pins: &DrawLinePins,
) -> Classification {
    let mut fixed: BTreeMap<NodeId, f64> = BTreeMap::new();
    let mut free: Vec<NodeId> = Vec::new();
    let mut capacitive: BTreeMap<NodeId, Capacitance> = BTreeMap::new();
    let (mut fixed_sum, mut fixed_cnt) = (0.0, 0usize);
    for nid in graph.node_ids() {
        let starved_tank = match (&graph.node(nid).kind, starved.get(&nid)) {
            (NodeKind::Tank(tank), Some(&supply)) => Some(Capacitance::Starved {
                supply,
                p_pinned: tank.bottom_pressure(slate).value(),
            }),
            _ => None,
        };
        // A draw line's node is pinned where its line stands (M62.4b,
        // docs/DESIGN.md §67.13): every edge at it is prescribed, so it has no
        // equation of its own in the solve.
        let line_pin = pins.pressure.get(&nid).copied();
        if let Some(cap) = starved_tank {
            free.push(nid);
            capacitive.insert(nid, cap);
        } else if let Some(p) = line_pin.or_else(|| fixed_pressure(graph.node(nid), slate)) {
            fixed.insert(nid, p);
            fixed_sum += p;
            fixed_cnt += 1;
        } else {
            free.push(nid);
            if let Some(cap) = capacitance(graph.node(nid), slate) {
                capacitive.insert(nid, cap);
            }
        }
    }
    // Cold start for nodes without a warm-start value (uniqueness makes the
    // seed affect only the iterate path, never the answer).
    let cold = if fixed_cnt > 0 {
        fixed_sum / fixed_cnt as f64
    } else {
        P_ATM.value()
    };
    Classification {
        fixed,
        free,
        capacitive,
        cold,
    }
}

/// The nodes that anchor a pressure with no reference to anything outside
/// themselves: the pinned ones AND the capacitive vessels. A vessel's own
/// equation determines its pressure, so it needs no conducting path to a
/// reservoir (DESIGN §3a fork 2) — which is what makes a closed gas system well
/// posed.
///
/// **A starved tank is NOT an anchor** (M24, docs/DESIGN.md §28 fork 2). Its term
/// is a constant supply, so its equation says nothing about its own pressure; it
/// is anchored only if a conducting path reaches something that is. Counting it
/// here would hand a dry tank with nowhere to send its supply an equation with no
/// solution.
///
/// Its own function because the active-set loop recomputes `anchored_set` from a
/// later iterate and must hand it the SAME anchors the seed pass used. Deriving
/// them twice from two copies of this expression is how the two would drift.
pub fn base_anchors(classes: &Classification) -> BTreeSet<NodeId> {
    let mut anchors: BTreeSet<NodeId> = classes.fixed.keys().copied().collect();
    anchors.extend(
        classes
            .capacitive
            .iter()
            .filter(|(_, cap)| matches!(cap, Capacitance::Vessel { .. }))
            .map(|(nid, _)| *nid),
    );
    anchors
}

/// Nodes reachable from any ANCHOR through conducting edges (undirected).
/// Free nodes NOT in this set are floating (indeterminate pressure).
///
/// `anchors` is the pinned nodes plus the capacitive ones. Capacitance anchors
/// because a vessel's residual determines its own pressure with no reference to
/// anything outside it — the `C·(P − Pⁿ)/dt` term is an equation in `P` alone —
/// so "reachable from a pressure reference" is no longer the same question as
/// "reachable from a FIXED node" (DESIGN §3a fork 2).
pub fn anchored_set(
    graph: &PlantGraph,
    compiled: &BTreeMap<EdgeId, CompiledEdge>,
    anchors: &BTreeSet<NodeId>,
) -> BTreeSet<NodeId> {
    let mut adj: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for eid in graph.edge_ids() {
        let c = &compiled[&eid];
        if c.conducts {
            adj.entry(c.src).or_default().push(c.tgt);
            adj.entry(c.tgt).or_default().push(c.src);
        }
    }
    let mut anchored = anchors.clone();
    let mut stack: Vec<NodeId> = anchors.iter().copied().collect();
    while let Some(n) = stack.pop() {
        if let Some(neigh) = adj.get(&n) {
            for &m in neigh {
                if anchored.insert(m) {
                    stack.push(m);
                }
            }
        }
    }
    anchored
}

/// How many classifications one solve may run through before the loop gives up
/// on the plant settling. A cycle is caught by REPETITION rather than by this cap
/// (see `solve_with_active_anchoring`), so this bounds only the strictly *growing*
/// case — a chain of never-before-seen sets, which in practice is bounded by the
/// number of pressure-actuated elements in the plant.
pub const MAX_ANCHOR_PASSES: usize = 8;

/// How far [Pa] a dead end may still move between two re-stands and count as
/// standing (M47, docs/DESIGN.md §52). At zero flow both solvers' branches are
/// regularised linear over `eps_dp = 1 Pa`, so a stretch this far off carries
/// about 1e-9 kg/s on A22's chain, two orders under the agreement gate's root
/// bound of 1e-7 kg/s.
const DEAD_END_STANDING_TOL: f64 = 1e-6;

/// How many times a dead end is re-stood from its own recompile before the tie
/// gives up on it (M47, §52). A gas column converges in two or three; the cap
/// only bounds a column that would not.
const MAX_DEAD_END_RESTANDS: usize = 8;

/// What one fidelity's own iteration returns to the active-set driver: its
/// result, and the pressure iterate it ended on.
///
/// The iterate is returned **whether or not the pass converged**, and that is the
/// point of the type. The plant this loop exists for is the one whose pass fails
/// — a dead leg behind a relief that shuts on the way to the answer leaves a zero
/// residual row and a singular Jacobian — and the iterate at the moment of
/// failure is exactly what reveals the relief has shut (DESIGN §3c, fork 2b).
pub struct AnchorPass {
    pub result: Result<HydraulicSolution, SimError>,
    pub pressures: BTreeMap<NodeId, f64>,
}

/// The active-set loop over the anchoring classification, shared by both
/// fidelities (M8.0, DESIGN §3c). Un-defers M5's FINDING 2.
///
/// One `pass` is a whole fidelity solve under a FIXED classification, so the
/// unknown set — and with it the dimension of Newton's Jacobian and the index set
/// its line search compares merits over — cannot move underneath it. Between
/// passes the edges are recompiled at the pressures the pass ended on and the
/// anchored set is recomputed from those; a pass whose set is already a fixed
/// point returns verbatim, which is every plant with no pressure-actuated element
/// in it, at pass one, bit for bit as before this loop existed.
///
/// **The warm start is committed HERE and nowhere else.** A pass may converge
/// under a classification the loop then rejects, and writing the warm start
/// inside the pass would leak that rejected classification's pressures into the
/// next tick — a cross-tick coupling that did not exist while the set was frozen.
/// The rule is one rule about the loop ("the final accepted pass, and only if it
/// converged"), not two rules in two solvers free to drift apart.
///
/// # The second active set: starved tanks (M24, docs/DESIGN.md §28 fork 3)
///
/// A tank is pinned at its hydrostatic bottom pressure while it holds liquid,
/// and a pinned node supplies whatever its edges draw — so a tank drawn faster
/// than it holds would deliver mass it does not have, and the engine's clamp
/// used to book that overdraw as nothing (B29: 200 149 kg created on
/// `tank_flow_control` over 30 000 ticks). Each pass is therefore classified by
/// a PAIR, (anchored set, starved set), in ONE loop with ONE pass budget:
///
/// - **Every solve starts all-wet.** No starvation state is carried between
///   ticks, so a plant on which no tank starves runs the same passes with the
///   same arithmetic as before this set existed.
/// - **Wet → starved** when a CONVERGED pass's net pressure-driven outflow from
///   the tank satisfies `q_out·dt > m`, strictly. The starved tank is then a
///   free node supplying `m/dt` (`Capacitance::Starved`).
/// - **Starved → wet** when a converged pass puts the starved tank's pressure
///   above the pressure it would pin at while wet, `P_ATM + ρgh(m)`.
/// - **A repeat that differs only in the starved set is ACCEPTED as the more
///   starved pass**, not refused. The network's net outflow from a tank falls as
///   the tank's pressure rises, so the pair has one answer, and a repeat can
///   only be the boundary itself inside the solver's tolerance —
///   `tank_overfill_trip`'s drained tank past tick 12 000 is that population. If
///   the pass the repeat surfaced on is the LESS starved one (possible with two
///   tanks), the union of the two sets is run once more with recovery frozen,
///   because the pass that cannot create mass is the one to keep. A repeat that
///   moves the anchored set is still `AnchoringUnsettled`, unchanged.
///
/// **"Anchoring settled" is judged against THIS pass's anchors**, and the next
/// pass's anchored set is built from the NEXT classification's. The two differ
/// exactly when the starved set moves, because a starved tank stops being an
/// anchor (`base_anchors`). Judging the first against the second would read a
/// plain starve-then-recover as an anchoring change.
///
/// The accepted solution carries its starved tanks (supply and own residual)
/// and each vessel's own residual, computed HERE from the accepted pass — before
/// `Engine::tick` overwrites the draw and vent flows it reports as zero — so the
/// engine's empty-holdup clamp is bounded per holdup rather than by the plant's
/// worst node (§28 fork 5).
///
/// **Reported cost understates a starved tick**: `SolveDiagnostics` is the
/// accepted pass's, so the wet pass that found the overdraw is not counted.
pub fn solve_with_active_anchoring<F>(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    warm_start: &mut BTreeMap<NodeId, f64>,
    dt: Seconds,
    pass: F,
) -> Result<HydraulicSolution, SimError>
where
    F: FnMut(Prepared) -> AnchorPass,
{
    solve_with_active_anchoring_with(
        graph,
        slate,
        previous_states,
        warm_start,
        dt,
        LineFlash::LIQUID,
        pass,
    )
}

/// `solve_with_active_anchoring` through a line flash (M53, docs/DESIGN.md §58
/// fork 3) — every compile the driver makes reads densities through `flash`.
pub fn solve_with_active_anchoring_with<F>(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    warm_start: &mut BTreeMap<NodeId, f64>,
    dt: Seconds,
    flash: LineFlash<'_>,
    pass: F,
) -> Result<HydraulicSolution, SimError>
where
    F: FnMut(Prepared) -> AnchorPass,
{
    let pins = march_draw_lines(graph, slate, previous_states, flash)?;
    let mut solution = solve_anchored_passes(
        graph,
        slate,
        previous_states,
        warm_start,
        dt,
        flash,
        &pins,
        pass,
    )?;
    // A line pump's two-phase state is the march's (M62.4b, docs/DESIGN.md
    // §67.13): the solve's own flow on its outlet is the draw guard's zero.
    solution.pump_two_phase.extend(pins.pump_two_phase);
    // And what a short loop line delivers (M72.3, §77.13).
    solution.loop_delivered = pins.loop_delivered;
    // And what a short draw line delivers (M86.2, §84.2).
    solution.draw_delivered = pins.draw_delivered;
    // And what a closed tank's gas valves pass (M99, §99).
    solution
        .edge_mass_flow
        .extend(gas_space_flows(graph, slate, dt));
    Ok(solution)
}

/// The body of `solve_with_active_anchoring_with`, under the draw lines' pins.
#[allow(clippy::too_many_arguments)] // the driver's inputs and the pins
fn solve_anchored_passes<F>(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    warm_start: &mut BTreeMap<NodeId, f64>,
    dt: Seconds,
    flash: LineFlash<'_>,
    pins: &DrawLinePins,
    mut pass: F,
) -> Result<HydraulicSolution, SimError>
where
    F: FnMut(Prepared) -> AnchorPass,
{
    let mut previous_pass: Option<BTreeMap<NodeId, f64>> = None;
    let mut override_set: Option<BTreeSet<NodeId>> = None;
    let mut starved: BTreeSet<NodeId> = BTreeSet::new();
    // Set once a starvation-only repeat surfaced on the less starved of its two
    // passes: from then on a tank may starve but not recover, so the loop can
    // only grow toward the pass that cannot create mass.
    let mut recovery_frozen = false;
    // Every classification this solve has run, in order. A REPEAT onto one that
    // has converged is a cycle and is terminal: the plant has two
    // self-consistent answers, and picking the later one would be choosing
    // between them by iteration parity.
    let mut seen: Vec<(BTreeSet<NodeId>, BTreeSet<NodeId>)> = Vec::new();
    // The classifications whose pass CONVERGED. Two answers need two converged
    // passes: a repeat onto a classification only ever run as a failed pass is
    // re-run once rather than refused (M46, docs/DESIGN.md §51).
    let mut converged: Vec<(BTreeSet<NodeId>, BTreeSet<NodeId>)> = Vec::new();
    // The refusal such a re-run postponed. A re-run that fails returns it
    // unchanged, so a plant the re-run cannot answer is refused exactly as
    // before; one that converges joins `converged`, so it is never re-run twice.
    let mut postponed: Option<SimError> = None;

    for _ in 0..MAX_ANCHOR_PASSES {
        let supplies = starved_supplies(graph, &starved, dt);
        let prep = prepare_anchored(
            graph,
            slate,
            previous_states,
            warm_start,
            previous_pass.as_ref(),
            override_set.as_ref(),
            &supplies,
            flash,
            pins,
        )?;
        // Taken before the pass consumes `prep`: the free list for the warm-start
        // commit, the anchors so the reclassification below runs against the
        // SAME base set this pass was built from, and the own terms for the
        // holdups' residuals.
        let used = prep.anchored.clone();
        let free = prep.classes.free.clone();
        let anchors = base_anchors(&prep.classes);
        let capacitive = prep.classes.capacitive.clone();
        // What conducted in the compile this pass's classification came from:
        // a dead end's tie is judged in the classification that fills it, and
        // on Newton's road to the repeat that is this one (M45.0, §50).
        let conducting: BTreeSet<EdgeId> = prep
            .compiled
            .iter()
            .filter(|(_, c)| c.conducts)
            .map(|(&eid, _)| eid)
            .collect();
        seen.push((used.clone(), starved.clone()));

        let AnchorPass {
            mut result,
            mut pressures,
        } = pass(prep);

        // A re-run gets this one pass; failing, it is refused as it was before
        // M46, not walked on toward the cap and a different refusal.
        if let Some(refusal) = postponed.take() {
            if result.is_err() {
                return Err(refusal);
            }
        }
        if result.is_ok() {
            converged.push((used.clone(), starved.clone()));
        }

        // A pass that failed BECAUSE its iterate went non-finite is the one case
        // the iterate cannot be reclassified from: the resulting set would be an
        // artefact of NaN, and an arbitrary retry is worse than an honest
        // failure. Simple has exactly such a path; Newton's two give-up paths
        // discard the bad trial and keep a finite incumbent.
        if pressures.values().any(|p| !p.is_finite()) {
            return result;
        }
        let compiled = match compile_edges(graph, slate, previous_states, &pressures) {
            Ok(c) => c,
            // The pass already compiled at these pressures, so this is reachable
            // only from a diverged iterate — whose own error is the better
            // answer, and is what `and` keeps.
            Err(e) => return result.and(Err(e)),
        };
        let next = anchored_set(graph, &compiled, &anchors);
        // Starvation, like anchoring, is reclassified only from a pass that
        // CONVERGED: a failed pass ended on a mid-flight iterate, and the flows
        // it implies are not an answer to test an inventory against.
        let mut next_starved = match &result {
            Ok(solution) => {
                reclassify_starved(graph, slate, solution, &starved, dt, recovery_frozen)
            }
            Err(_) => starved.clone(),
        };

        // The warm start is committed once, from the pass that is kept, and only
        // if it converged — the pre-M24 rule, now with one more reason a pass
        // can be discarded.
        let accept = |result: &mut Result<HydraulicSolution, SimError>,
                      warm_start: &mut BTreeMap<NodeId, f64>,
                      pressures: &BTreeMap<NodeId, f64>| {
            if let Ok(solution) = result {
                for &nid in &free {
                    if let Some(&p) = pressures.get(&nid) {
                        warm_start.insert(nid, p);
                    }
                }
                report_holdups(graph, solution, &supplies, &capacitive, pressures, dt);
            }
        };

        if next == used && next_starved == starved {
            accept(&mut result, warm_start, &pressures);
            return result;
        }
        // The anchored set the NEXT pass runs under, from the next
        // classification's own anchors. Identical to `next` whenever the starved
        // set is unchanged, which is every pass of every plant that starves
        // nothing — so that path is the pre-M24 loop to the bit.
        let mut next_override = if next_starved == starved {
            next.clone()
        } else {
            next_anchored_set(graph, slate, &compiled, &next_starved, dt, pins)
        };
        // A repeat is a CYCLE only when the pass that produced it CONVERGED, and
        // that qualifier is a correction the code made to this slice's own design
        // note. A converged pass under `used` whose answer implies a `next` the
        // solve has already run is a genuine alternation: both states are
        // self-consistent, and choosing between them by iteration parity is the
        // thing being refused. A pass that FAILED ended on a mid-flight iterate,
        // which is not an answer — the classification it implies is a guess, and
        // repeating a guess is not evidence of anything. Those keep iterating,
        // from the new seed, with the cap as the backstop.
        //
        // Measured before the qualifier existed: 13 of 21 repeats followed a
        // failed pass, so refusing on all of them would have refused mostly on
        // guesses (ROADMAP M8.0).
        //
        // The same holds of the classification the repeat lands ON, and M46
        // added that half: one only ever run as a failed pass has not been an
        // answer either, so it is re-run once below rather than refused.
        if result.is_ok() && seen.contains(&(next_override.clone(), next_starved.clone())) {
            // A dead end's tie is not chatter (M45.0, docs/DESIGN.md §50): this
            // pass is kept, with the stretch standing where its one way in
            // leaves it at zero drive. Judged in the classification that FILLS
            // the stretch: this pass's on Newton's road, the next one's on the
            // game solver's.
            if next != used && next_starved == starved {
                let tie = dead_end_ties(
                    graph,
                    slate,
                    previous_states,
                    (&used, &conducting),
                    &next_override,
                    &capacitive,
                    &compiled,
                    &pressures,
                    flash,
                );
                match tie {
                    Some(Tie::Stands(dead_ends)) => {
                        if let Ok(solution) = &mut result {
                            for dead_end in &dead_ends {
                                settle_dead_end(graph, dead_end, &mut pressures, solution);
                            }
                        }
                        accept(&mut result, warm_start, &pressures);
                        return result;
                    }
                    // A broken column is refused, never re-run (§50 fork 5): a
                    // re-run that converged would report a negative absolute
                    // pressure as an answer.
                    Some(Tie::BelowVacuum) => return Err(chatter(graph, &used, &next_override)),
                    None => {}
                }
            }
            if next != used {
                let refusal = chatter(graph, &used, &next_override);
                // Chatter is two ANSWERS. If the classification this pass points
                // back to has only ever been run as a failed pass, it has not
                // been one yet: run it again, from this pass's answer, once
                // (M46, docs/DESIGN.md §51). Two reliefs in series is the plant:
                // Newton's cold pass, everything anchored, fails with the second
                // relief still shut; the next pass converges and points
                // straight back at it.
                if converged.contains(&(next_override.clone(), next_starved.clone())) {
                    return Err(refusal);
                }
                postponed = Some(refusal);
            } else {
                // A starvation-only repeat: the boundary itself, inside the
                // solver's tolerance (§28 fork 3). Keep the pass that cannot
                // create mass — this one, if it is the more starved of the two.
                if next_starved.is_subset(&starved) {
                    accept(&mut result, warm_start, &pressures);
                    return result;
                }
                recovery_frozen = true;
                next_starved = starved.union(&next_starved).copied().collect();
                next_override = next_anchored_set(graph, slate, &compiled, &next_starved, dt, pins);
            }
        }
        previous_pass = Some(pressures);
        override_set = Some(next_override);
        starved = next_starved;
    }
    Err(SimError::AnchoringUnsettled {
        cycled: false,
        detail: format!(
            "still producing new classifications after {MAX_ANCHOR_PASSES} passes — unlike \
             the cycling case there is no repeat to name, so this is a plant whose anchoring \
             keeps growing rather than one alternating between two answers \
             (docs/DESIGN.md §3c)"
        ),
    })
}

/// A relief's opening [0..1] at its own node's pressure `p` [Pa]: full lift
/// while a pop valve is lifted, its curve otherwise. `None` for any other kind.
fn relief_opening_at(kind: &NodeKind, p: f64) -> Option<f64> {
    match kind {
        NodeKind::ReliefValve {
            blowdown: Some(Blowdown { lifted: true, .. }),
            ..
        } => Some(1.0),
        NodeKind::ReliefValve {
            set_pressure,
            accumulation,
            ..
        } => Some(relief_opening(
            p,
            set_pressure.value(),
            accumulation.value(),
        )),
        _ => None,
    }
}

/// Every relief's open-or-shut state at `pressures`, `true` when open. A relief
/// with no pressure there — before the first solve — reads shut.
fn relief_states(graph: &PlantGraph, pressures: &BTreeMap<NodeId, f64>) -> BTreeMap<NodeId, bool> {
    graph
        .node_ids()
        .filter_map(|nid| {
            let kind = &graph.node(nid).kind;
            relief_opening_at(kind, 0.0)?;
            // A column's relief opens on the column's pressure solve, never
            // on the network's (M75.3.2, docs/DESIGN.md §80.6).
            if graph.relief_valve_column(nid).is_some() || graph.gas_valve_owner(nid).is_some() {
                return None;
            }
            let open = pressures
                .get(&nid)
                .and_then(|&p| relief_opening_at(kind, p))
                .is_some_and(|opening| opening > 0.0);
            Some((nid, open))
        })
        .collect()
}

/// A relief keeps its last answer where the plant has two (M48.1,
/// docs/DESIGN.md §53, ledger row A22): "start shut, stay as was".
///
/// `solve` is one fidelity's whole solve on the graph it is handed. It runs
/// first on the plant as it is (A). Each relief's REMEMBERED state is read off
/// `warm_start` — the last accepted answer's pressures, so tick 1 remembers every
/// relief shut. A relief A puts in the other state has FLIPPED; with none, A is
/// returned untouched, which is every tick of every plant whose reliefs only
/// lift and reseat on their own inlet.
///
/// Otherwise the solve is repeated (B) on a hydraulic copy of the plant with each
/// flipped relief held where it was — a plain valve at opening 0 or 1 — from the
/// warm start A began with. B is kept when every held relief's own opening at
/// B's pressure agrees with how it was held: then the held valve compiled to the
/// branch the relief itself would have, and B is an exact root of the real
/// plant, chosen for its history. A held relief that disagrees is released and B
/// re-run. A relief that opened because its inlet rose past set always
/// disagrees — held shut, its inlet is no lower — so it is released and A
/// stands; what B keeps is a relief whose own opening put its inlet where it is.
///
/// When B cannot be kept, A is returned with A's own warm start.
pub fn solve_remembering_reliefs<F>(
    graph: &PlantGraph,
    warm_start: &mut BTreeMap<NodeId, f64>,
    mut solve: F,
) -> Result<HydraulicSolution, SimError>
where
    F: FnMut(&PlantGraph, &mut BTreeMap<NodeId, f64>) -> Result<HydraulicSolution, SimError>,
{
    let remembered = relief_states(graph, warm_start);
    if remembered.is_empty() {
        return solve(graph, warm_start);
    }
    let seed = warm_start.clone();
    let answer = solve(graph, warm_start)?;
    let pressures: BTreeMap<NodeId, f64> = answer
        .node_pressure
        .iter()
        .map(|(&nid, p)| (nid, p.value()))
        .collect();
    let mut held: BTreeMap<NodeId, bool> = relief_states(graph, &pressures)
        .into_iter()
        .filter(|(nid, open)| remembered[nid] != *open)
        .map(|(nid, open)| (nid, !open))
        .collect();
    if held.is_empty() {
        return Ok(answer);
    }
    let answer_warm_start = std::mem::replace(warm_start, seed.clone());
    while !held.is_empty() {
        let mut copy = graph.hydraulic_copy();
        for (&nid, &open) in &held {
            let NodeKind::ReliefValve { cv_max, x_t, .. } = graph.node(nid).kind else {
                unreachable!("only reliefs are held")
            };
            copy.node_mut(nid).kind = NodeKind::Valve {
                cv_max,
                opening: if open { 1.0 } else { 0.0 },
                x_t,
            };
        }
        let Ok(kept) = solve(&copy, warm_start) else {
            break;
        };
        let disagree: Vec<NodeId> = held
            .iter()
            .filter(|&(&nid, &open)| {
                let opening = kept
                    .node_pressure
                    .get(&nid)
                    .and_then(|p| relief_opening_at(&graph.node(nid).kind, p.value()));
                opening != Some(if open { 1.0 } else { 0.0 })
            })
            .map(|(&nid, _)| nid)
            .collect();
        if disagree.is_empty() {
            return Ok(kept);
        }
        for nid in disagree {
            held.remove(&nid);
        }
        *warm_start = seed.clone();
    }
    *warm_start = answer_warm_start;
    Ok(answer)
}

/// The level [m] under which a tank has only its last drops to give (M98.2,
/// docs/DESIGN.md §98): a hundredth of a millimetre, which no pump draws on. The
/// engine's choice.
const LAST_DROPS_M: f64 = 1e-5;

/// A pump whose tank has nothing left to give sends nothing, where the solve
/// with it running gives up (M98.2, docs/DESIGN.md §98).
///
/// The balance of such a tank is a flow of nothing through a running pump and a
/// check valve that stands a hair off its seat or a hair on it: the anchoring
/// alternates between the two, or the descent ends on the disc's flat side. The
/// flows are the same either way, none, so `solve` is run again on a hydraulic
/// copy of the plant with each such pump (`pumps_on_last_drops`) a shut valve.
/// The drops stay in the tank, so no mass is made or lost, and what comes in
/// over the tick leaves in the next ones.
///
/// The refusal stands, unchanged, where no pump is on its last drops or the
/// copy is refused too. A plant that solves never comes here.
///
/// Such a tank publishes the pressure it stands at wet, its surface's: the copy
/// may call it starved over a rounding error, and leave it at a stale one.
///
/// `held` is the solver's memory of the tanks it holds and what was in each, and
/// a tank with the same in it is held at once. Without it the re-solves of one
/// tick may hold the drops and send them by turns, and never settle; and every tick
/// after would make the attempt that failed. What comes in ends it.
pub fn solve_holding_last_drops<F>(
    graph: &PlantGraph,
    slate: &Slate,
    warm_start: &mut BTreeMap<NodeId, f64>,
    held: &mut BTreeMap<NodeId, f64>,
    mut solve: F,
) -> Result<HydraulicSolution, SimError>
where
    F: FnMut(&PlantGraph, &mut BTreeMap<NodeId, f64>) -> Result<HydraulicSolution, SimError>,
{
    let in_tank = |nid: NodeId| match &graph.node(nid).kind {
        NodeKind::Tank(tank) => tank.mass.value(),
        _ => f64::NAN,
    };
    held.retain(|&tank, &mut mass| in_tank(tank) == mass);
    if !held.is_empty() {
        let mut pumps = pumps_on_last_drops(graph, slate);
        pumps.retain(|tank, _| held.contains_key(tank));
        if !pumps.is_empty() {
            if let Ok(solution) = solve_held(graph, slate, warm_start, &pumps, &mut solve) {
                return Ok(solution);
            }
        }
        held.clear();
    }
    // A refused solve leaves the warm start as it found it (`accept`).
    let refusal = match solve(graph, warm_start) {
        Err(e @ (SimError::AnchoringUnsettled { .. } | SimError::SolverDiverged { .. })) => e,
        answered => return answered,
    };
    let pumps = pumps_on_last_drops(graph, slate);
    if pumps.is_empty() {
        return Err(refusal);
    }
    let solution = solve_held(graph, slate, warm_start, &pumps, &mut solve).map_err(|_| refusal)?;
    held.extend(pumps.keys().map(|&tank| (tank, in_tank(tank))));
    Ok(solution)
}

/// `solve` on a copy of the plant with every pump in `pumps` a shut valve, each
/// tank they draw on at its surface's pressure (`solve_holding_last_drops`).
fn solve_held<F>(
    graph: &PlantGraph,
    slate: &Slate,
    warm_start: &mut BTreeMap<NodeId, f64>,
    pumps: &BTreeMap<NodeId, BTreeSet<NodeId>>,
    solve: &mut F,
) -> Result<HydraulicSolution, SimError>
where
    F: FnMut(&PlantGraph, &mut BTreeMap<NodeId, f64>) -> Result<HydraulicSolution, SimError>,
{
    let mut copy = graph.hydraulic_copy();
    for &pump in pumps.values().flatten() {
        copy.node_mut(pump).kind = NodeKind::Valve {
            cv_max: 1.0,
            opening: 0.0,
            x_t: None,
        };
    }
    let mut solution = solve(&copy, warm_start)?;
    for &tank in pumps.keys() {
        if let Some(p) = fixed_pressure(graph.node(tank), slate) {
            solution.node_pressure.insert(tank, Pascal(p));
            // Where a later tick leaves it floating, too.
            warm_start.insert(tank, p);
        }
    }
    Ok(solution)
}

/// Each tank with less than `LAST_DROPS_M` of liquid in it that feeds a running
/// pump, straight or through junctions, and those pumps.
fn pumps_on_last_drops(graph: &PlantGraph, slate: &Slate) -> BTreeMap<NodeId, BTreeSet<NodeId>> {
    let mut held = BTreeMap::new();
    for nid in graph.node_ids() {
        match &graph.node(nid).kind {
            NodeKind::Tank(tank) if tank.level(slate).value() < LAST_DROPS_M => {}
            _ => continue,
        }
        let mut pumps = BTreeSet::new();
        let mut seen = BTreeSet::from([nid]);
        let mut stack = vec![nid];
        while let Some(at) = stack.pop() {
            for (_, other, incoming) in graph.incident(at) {
                if incoming || !seen.insert(other) {
                    continue;
                }
                match graph.node(other).kind {
                    NodeKind::Pump { on: true, .. } => {
                        pumps.insert(other);
                    }
                    NodeKind::Junction => stack.push(other),
                    _ => {}
                }
            }
        }
        if !pumps.is_empty() {
            held.insert(nid, pumps);
        }
    }
    held
}

/// The refusal of a repeat between the anchored sets `used` and `next`: the
/// plant alternates between two answers (docs/DESIGN.md §3c).
fn chatter(graph: &PlantGraph, used: &BTreeSet<NodeId>, next: &BTreeSet<NodeId>) -> SimError {
    SimError::AnchoringUnsettled {
        cycled: true,
        detail: format!(
            "{} has been anchored before in this tick, so the plant has two \
             self-consistent answers and the element(s) at {} are chattering — a \
             relief whose own discharge re-seats it. A relief's last state picks \
             between two answers only once a solve has found one, which this one \
             has not; a pop valve's reseat below its set is `blowdown_bar` \
             (docs/DESIGN.md §3c, §53)",
            describe_nodes(graph, next),
            describe_nodes(graph, &symmetric_difference(used, next)),
        ),
    }
}

/// A stretch of line closed at its far end, and where each of its nodes
/// stands at zero drive (M45.0, docs/DESIGN.md §50).
struct DeadEnd {
    stretch: BTreeSet<NodeId>,
    /// Each node of the stretch's pressure [Pa], see `dead_end_tie`.
    standing: BTreeMap<NodeId, f64>,
}

/// A repeat `dead_end_tie` has a verdict on.
enum Tie {
    /// Dead ends, each standing where its one way in leaves it: answered.
    Stands(Vec<DeadEnd>),
    /// A dead end that would stand at or below vacuum — a broken column. Refused,
    /// and never re-run (M46, docs/DESIGN.md §50 fork 5, §51).
    BelowVacuum,
}

/// Whether a repeat between this pass's anchored set and the `next` its answer
/// implies is a tie of DEAD ENDS alone (`dead_end_tie`), and where each stands.
///
/// The nodes only one of the two anchors fall into stretches, those its
/// conducting edges join, and each stretch is judged by itself in the
/// classification that FILLS it (M91.7, docs/DESIGN.md §88.7): this pass's for
/// one the next leaves floating, the next one's for one it fills. A plant shut
/// in has one behind each of its discs, and they need not fill and empty in
/// step. Until then the difference was read as ONE stretch, in one direction.
///
/// `None` — the driver's to judge — if any is no dead end, or if two of them
/// touch: each stands on what lies outside it, which must not be another's
/// unsettled pressure.
#[allow(clippy::too_many_arguments)]
fn dead_end_ties(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    (used, conducted): (&BTreeSet<NodeId>, &BTreeSet<EdgeId>),
    next: &BTreeSet<NodeId>,
    capacitive: &BTreeMap<NodeId, Capacitance>,
    compiled: &BTreeMap<EdgeId, CompiledEdge>,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
) -> Option<Tie> {
    let conducts_now = |eid: EdgeId| conducted.contains(&eid);
    let conducts_next = |eid: EdgeId| compiled[&eid].conducts;
    // The anchor that fills a stretch, the one that leaves it floating, and the
    // edges that conduct where it is filled.
    type Way<'a> = (
        &'a BTreeSet<NodeId>,
        &'a BTreeSet<NodeId>,
        &'a dyn Fn(EdgeId) -> bool,
    );
    let ways: [Way<'_>; 2] = [(used, next, &conducts_now), (next, used, &conducts_next)];
    let mut stretches = Vec::new();
    for (filled, floating, conducts) in ways {
        let mut left: BTreeSet<NodeId> = filled.difference(floating).copied().collect();
        while let Some(first) = left.pop_first() {
            let mut stretch = BTreeSet::from([first]);
            let mut stack = vec![first];
            while let Some(nid) = stack.pop() {
                for (eid, other, _) in graph.incident(nid) {
                    if conducts(eid) && left.remove(&other) {
                        stretch.insert(other);
                        stack.push(other);
                    }
                }
            }
            stretches.push((stretch, conducts));
        }
    }
    let stretch_of = |nid: NodeId| stretches.iter().position(|(s, _)| s.contains(&nid));
    let touch = graph.edge_ids().any(|eid| {
        let (a, b) = graph.endpoints(eid);
        matches!((stretch_of(a), stretch_of(b)), (Some(a), Some(b)) if a != b)
    });
    if touch {
        return None;
    }
    let mut dead_ends = Vec::new();
    for (stretch, conducts) in &stretches {
        match dead_end_tie(
            graph,
            slate,
            previous_states,
            stretch,
            capacitive,
            conducts,
            compiled,
            pressures,
            flash,
        )? {
            Tie::Stands(found) => dead_ends.extend(found),
            Tie::BelowVacuum => return Some(Tie::BelowVacuum),
        }
    }
    Some(Tie::Stands(dead_ends))
}

/// Whether a `stretch` that one of two anchored sets fills and the other leaves
/// floating is a DEAD END rather than chatter (M45.0, docs/DESIGN.md §50), and
/// if so where it stands.
///
/// It is a stretch of line with no inventory in
/// it — no vessel, no starved tank, nothing with a term of its own — joined to
/// the rest of the plant, in the compile that fills it, by exactly ONE
/// conducting edge. Mass balance forces that edge's flow to zero, and with it
/// every flow in the stretch, so the two classifications are one answer for
/// every flow in the plant. What they disagree on is the stretch's pressure,
/// and neither has it: floating, it is parked at a stale value; filled, the
/// element on the way in shuts on the way to the answer and leaves it wherever
/// the iterate was (8.99 bar behind a 5 bar header on the first fixture, and a
/// negative absolute pressure on the second).
///
/// The case it exists for is a pump started against its shut discharge valve
/// with a check valve between them: filled, the stretch stands at the pump's
/// pressure and the disc's forward drive is zero, so it shuts; floating, the
/// stretch is parked below the pump's pressure, so it opens.
///
/// **Where it stands.** The liquid the element lets in or out moves until the
/// drive across it is zero, and no further. At zero flow a branch's drop is its
/// offset alone, `P_src − P_tgt = β` (`QuadraticBranch`: static head plus any
/// pump jump), so each node of the stretch is reached from the one outside it
/// by subtracting `β` along each edge followed forward and adding it along each
/// followed backward. `compiled` is the compile at the kept pass's pressures,
/// and stands the stretch first; a gas column's head moves with its pressure,
/// so the stretch is then re-stood from its own recompile until it stops moving
/// (M47, docs/DESIGN.md §52), and the offsets kept are the ones read where it
/// stands.
///
/// **Then the stretch must stay a dead end where it stands**: every OTHER edge
/// across its boundary, recompiled at those pressures, still conducts nothing.
/// A relief chain whose second valve was shut only because the stretch was
/// parked low, and lifts once it is filled, fails it, and is no dead end: the
/// driver then judges it as any other repeat (M46, §51). The way in is not
/// asked: it sits at zero drive by construction, where a disc is shut to within
/// a rounding and a relief that senses only its own inlet may stand open
/// passing nothing.
///
/// **Nor below vacuum.** A stretch rising far enough above a low-pressure way
/// in would stand at a negative absolute pressure, which is a column that has
/// broken rather than a dead end: `Tie::BelowVacuum`, which the driver refuses
/// outright rather than re-running.
///
/// `conducts_in_filled` answers for the compile the filled set came from: the
/// pass's own on Newton's road to the repeat, the recompile on the game
/// solver's (the two reach it from opposite ends).
#[allow(clippy::too_many_arguments)]
fn dead_end_tie(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    stretch: &BTreeSet<NodeId>,
    capacitive: &BTreeMap<NodeId, Capacitance>,
    conducts_in_filled: impl Fn(EdgeId) -> bool,
    compiled: &BTreeMap<EdgeId, CompiledEdge>,
    pressures: &BTreeMap<NodeId, f64>,
    flash: LineFlash<'_>,
) -> Option<Tie> {
    if stretch.iter().any(|nid| capacitive.contains_key(nid)) {
        return None;
    }
    let crosses = |eid: EdgeId| {
        let (src, tgt) = graph.endpoints(eid);
        stretch.contains(&src) != stretch.contains(&tgt)
    };
    let mut ways_in = graph
        .edge_ids()
        .filter(|&eid| crosses(eid) && conducts_in_filled(eid));
    let way_in = ways_in.next()?;
    if ways_in.next().is_some() {
        return None;
    }

    let (src, tgt) = graph.endpoints(way_in);
    let stand = |offsets: &BTreeMap<EdgeId, CompiledEdge>| {
        let beta = offsets[&way_in].branch.beta;
        let (first, at_first) = if stretch.contains(&tgt) {
            (tgt, pressures[&src] - beta)
        } else {
            (src, pressures[&tgt] + beta)
        };
        let mut standing: BTreeMap<NodeId, f64> = BTreeMap::new();
        standing.insert(first, at_first);
        let mut stack = vec![first];
        while let Some(nid) = stack.pop() {
            let here = standing[&nid];
            for (eid, other, incoming) in graph.incident(nid) {
                if !stretch.contains(&other)
                    || standing.contains_key(&other)
                    || !conducts_in_filled(eid)
                {
                    continue;
                }
                let beta = offsets[&eid].branch.beta;
                standing.insert(other, if incoming { here + beta } else { here - beta });
                stack.push(other);
            }
        }
        standing
    };

    // The offsets are read where the stretch STANDS, not where the kept pass
    // left it (M47, docs/DESIGN.md §52): a gas column's head moves with its
    // pressure, so the stretch is re-stood from its own recompile until it
    // stops moving. Each pass shrinks the error by about `g·|Δz|·dρ/dP`, 3e-4
    // on A22's 3.8 m drop, and a liquid's density does not move at all, so the
    // first recompile already agrees and the stretch stands where it did.
    let mut standing = stand(compiled);
    let mut restands = 0;
    let recompiled = loop {
        // A stretch standing at or below vacuum is a column the liquid cannot
        // hold up: not a state this rule can name, so the tie is refused as before.
        if standing.values().any(|&p| p <= 0.0) {
            return Some(Tie::BelowVacuum);
        }
        let mut settled = pressures.clone();
        settled.extend(standing.iter().map(|(&nid, &p)| (nid, p)));
        let recompiled = compile_edges_with(graph, slate, previous_states, &settled, flash).ok()?;
        let restood = stand(&recompiled);
        let moved = standing
            .iter()
            .map(|(nid, p)| (restood[nid] - p).abs())
            .fold(0.0, f64::max);
        if moved <= DEAD_END_STANDING_TOL {
            break recompiled;
        }
        // Still moving after the cap: not a column this rule can stand, so the
        // driver judges the repeat as any other.
        if restands == MAX_DEAD_END_RESTANDS {
            return None;
        }
        restands += 1;
        standing = restood;
    };
    let still_closed = graph
        .edge_ids()
        .filter(|&eid| eid != way_in && crosses(eid))
        .all(|eid| !recompiled[&eid].conducts);
    still_closed.then(|| {
        Tie::Stands(vec![DeadEnd {
            stretch: stretch.clone(),
            standing,
        }])
    })
}

/// Stand a dead end where `dead_end_tie` found it, with nothing flowing in it
/// (M45.0, docs/DESIGN.md §50): every edge with an end in the stretch carries
/// exactly zero and dissipates nothing. The ones that did not conduct already
/// did; the way in and the stretch's own pipes close to the solver's tolerance
/// in the pass, and this is the answer that tolerance stood for.
fn settle_dead_end(
    graph: &PlantGraph,
    dead_end: &DeadEnd,
    pressures: &mut BTreeMap<NodeId, f64>,
    solution: &mut HydraulicSolution,
) {
    for (&nid, &p) in &dead_end.standing {
        pressures.insert(nid, p);
        solution.node_pressure.insert(nid, Pascal(p));
    }
    for eid in graph.edge_ids() {
        let (a, b) = graph.endpoints(eid);
        if dead_end.stretch.contains(&a) || dead_end.stretch.contains(&b) {
            solution.edge_mass_flow.insert(eid, 0.0);
            solution.edge_dissipation.insert(eid, Watt::ZERO);
        }
    }
}

/// Each tank in `starved` mapped to its supply [kg/s], through the one
/// expression the report shares (`starved_supply`).
fn starved_supplies(
    graph: &PlantGraph,
    starved: &BTreeSet<NodeId>,
    dt: Seconds,
) -> BTreeMap<NodeId, f64> {
    starved
        .iter()
        .filter_map(|&nid| match &graph.node(nid).kind {
            NodeKind::Tank(tank) => Some((nid, starved_supply(tank, dt))),
            _ => None,
        })
        .collect()
}

/// The anchored set a pass under `starved` starts from: reachability from THAT
/// classification's anchors over the edges compiled at the last pass's
/// pressures. Edges do not depend on the classification, only on pressures, so
/// only the anchors move.
fn next_anchored_set(
    graph: &PlantGraph,
    slate: &Slate,
    compiled: &BTreeMap<EdgeId, CompiledEdge>,
    starved: &BTreeSet<NodeId>,
    dt: Seconds,
    pins: &DrawLinePins,
) -> BTreeSet<NodeId> {
    let classes = classify(graph, slate, &starved_supplies(graph, starved, dt), pins);
    anchored_set(graph, compiled, &base_anchors(&classes))
}

/// Net mass flow OUT of `node` [kg/s] over its incident edges, in the solve's own
/// flows. Column draws and boil-off vents are zero there (`edge_flows`), so this
/// is the pressure-driven net outflow — the quantity a tank's inventory must
/// cover. Self-loops carry nothing anywhere and are skipped.
fn net_outflow(graph: &PlantGraph, edge_mass_flow: &BTreeMap<EdgeId, f64>, node: NodeId) -> f64 {
    let mut out = 0.0;
    for (eid, other, incoming) in graph.incident(node) {
        if other == node {
            continue;
        }
        let flow = edge_mass_flow.get(&eid).copied().unwrap_or(0.0);
        out += if incoming { -flow } else { flow };
    }
    out
}

/// The starved set a converged pass implies (docs/DESIGN.md §28 fork 3).
///
/// A wet tank starves when `q_out·dt > m`, strictly — the rule the prototype
/// ran, and the one under which a wet tank can over-draw by rounding only. A
/// starved tank recovers when the solve puts it above the pressure it would pin
/// at while wet: the network is then pushing into it rather than pulling out of
/// it, and a pinned tank is the right model again. `recovery_frozen` suppresses
/// the second rule (see the driver).
fn reclassify_starved(
    graph: &PlantGraph,
    slate: &Slate,
    solution: &HydraulicSolution,
    starved: &BTreeSet<NodeId>,
    dt: Seconds,
    recovery_frozen: bool,
) -> BTreeSet<NodeId> {
    let mut next = BTreeSet::new();
    for nid in graph.node_ids() {
        let NodeKind::Tank(tank) = &graph.node(nid).kind else {
            continue;
        };
        if starved.contains(&nid) {
            let recovers = !recovery_frozen
                && solution
                    .node_pressure
                    .get(&nid)
                    .is_some_and(|p| p.value() > tank.bottom_pressure(slate).value());
            if !recovers {
                next.insert(nid);
            }
        } else if net_outflow(graph, &solution.edge_mass_flow, nid) * dt.value() > tank.mass.value()
        {
            next.insert(nid);
        }
    }
    next
}

/// Attach the accepted pass's per-holdup report to its solution: each starved
/// tank's supply and own residual, and each vessel's own residual (§28 fork 5).
///
/// Both residuals are `R = (own term) + Σ ṁ_in − Σ ṁ_out` at the solution the
/// solve returns — the residual convention of `accumulation`. They are the
/// node's OWN, not `SolveDiagnostics::residual`, which is the plant's worst.
fn report_holdups(
    graph: &PlantGraph,
    solution: &mut HydraulicSolution,
    supplies: &BTreeMap<NodeId, f64>,
    capacitive: &BTreeMap<NodeId, Capacitance>,
    pressures: &BTreeMap<NodeId, f64>,
    dt: Seconds,
) {
    for (&nid, cap) in capacitive {
        let net_out = net_outflow(graph, &solution.edge_mass_flow, nid);
        match cap {
            Capacitance::Starved { supply, .. } => {
                debug_assert_eq!(supplies.get(&nid), Some(supply));
                solution.starved.insert(
                    nid,
                    StarvedTank {
                        supply: KgPerSec(*supply),
                        residual: KgPerSec(supply - net_out),
                    },
                );
            }
            Capacitance::Vessel { .. } => {
                // A separator's balance is of the gas its streams displace, not
                // their mass: it has no mass residual to report (M92.3a).
                if matches!(graph.node(nid).kind, NodeKind::Separator(_)) {
                    continue;
                }
                if let Some(&p) = pressures.get(&nid) {
                    let term = accumulation(cap, p, dt.value()).0;
                    solution
                        .vessel_residual
                        .insert(nid, KgPerSec(term - net_out));
                }
            }
            // A pass's consumption is booked by the sweep, from the flows
            // (`energy::PassConsumption`): nothing to report here.
            Capacitance::Consumed { .. } => {}
        }
    }
}

/// Nodes in one set or the other but not both, for a diagnostic.
fn symmetric_difference(a: &BTreeSet<NodeId>, b: &BTreeSet<NodeId>) -> BTreeSet<NodeId> {
    a.symmetric_difference(b).copied().collect()
}

/// Node ids rendered by NAME for an error message — ascending, so the text is
/// deterministic like everything else the solve produces.
fn describe_nodes(graph: &PlantGraph, nodes: &BTreeSet<NodeId>) -> String {
    if nodes.is_empty() {
        return "{}".to_string();
    }
    let names: Vec<&str> = nodes
        .iter()
        .map(|&nid| graph.node(nid).name.as_str())
        .collect();
    format!("{{{}}}", names.join(", "))
}

/// What one solve reports per edge: the signed mass flow, the power friction
/// dissipates into the stream, and the largest flow magnitude anywhere.
pub struct EdgeResults {
    /// Mass flow [kg/s] in graph direction (positive = source → target).
    pub mass_flow: BTreeMap<EdgeId, f64>,
    /// Friction power [W] into the stream, always ≥ 0. See `edge_flows`.
    pub dissipation: BTreeMap<EdgeId, Watt>,
    /// `max |ṁ|` over all edges [kg/s] — the scale the relative convergence
    /// tolerance is measured against.
    pub throughput: f64,
    /// Each cavitating pump's suction, read off the compile that carried the
    /// flows above (M50, docs/DESIGN.md §55). See
    /// `HydraulicSolution::pump_suction`.
    pub pump_suction: BTreeMap<NodeId, PumpSuctionState>,
    /// Each running pump in two-phase service, read off the same compile (M54,
    /// docs/DESIGN.md §59). See `HydraulicSolution::pump_two_phase`.
    pub pump_two_phase: BTreeMap<NodeId, PumpTwoPhaseState>,
    /// What each running compressor drew, read off the same compile (M92.4b,
    /// docs/DESIGN.md §89.8). See `HydraulicSolution::compressor_suction`.
    pub compressor_suction: BTreeMap<NodeId, CompressorSuctionState>,
}

/// Mass flow (kg/s) and frictional dissipation (W) per edge in graph direction;
/// inert edges (either endpoint unanchored) report 0 for both.
///
/// **The dissipation rule needs no new parameter** (docs/DESIGN.md §3a).
/// `QuadraticBranch` already separates the two kinds of pressure term along
/// exactly the physical line: `α·Q|Q|` is friction — pipe wall, valve trim, pump
/// curve droop — and becomes heat in the fluid, while `β` is elevation head
/// (reversible potential) and the pump's pressure jump (shaft work in). So the
/// dissipated power on a branch is
///
/// ```text
/// Φ = α·Q|Q| · Q   [W]
/// ```
///
/// which is ≥ 0 for either flow direction because `α ≥ 0` and `Q|Q|·Q = |Q|³`.
/// It is computed HERE, where `α` and `Q` are both already in hand, rather than
/// recovered downstream from the pressure drop: `(P_up − P_down) − β` would give
/// the same number and would require `core` to know `β`, which is element
/// physics (rule 2).
///
/// Note `Q` is recovered as `ṁ/ρ` rather than re-evaluated from `branch.flow`,
/// so the reported dissipation belongs to the very flow this function reports —
/// including the two cases where that flow is NOT `ρ·branch.flow(dp)`: an inert
/// edge and a column draw. Both then carry `Φ = 0`, which is the honest answer
/// for each. An inert edge is stagnant. A column draw's flow is *prescribed*
/// (`splitᵢ·ṁ_feed`) and is not pressure-driven at all, so `α·Q|Q|` is not its
/// pressure drop and booking it would invent heat; a draw consequently leaves
/// the column at exactly the feed temperature, which is the limitation DESIGN §5
/// already states and `column_reference` already gates.
///
/// **Column draw edges and boil-off vents are guarded to zero here, not
/// computed.** A draw's flow is
/// `splitᵢ · ṁ_feed`, prescribed by the feed's composition, and both endpoints
/// (column and product tank) are fixed reservoirs — so the pressure-driven
/// `ρ·branch.flow(dp)` this function would otherwise report is a finite,
/// deterministic, mass-conserving *wrong* number that nothing downstream flags
/// (DESIGN §5's silent hazard). It also has the wrong SIGN when a product tank
/// fills above the column pressure, which would feed the sweep a spurious inflow
/// and corrupt the column's mix. The authoritative draw flow is written
/// post-sweep by `Engine::tick`, once the feed composition is resolved; here we
/// only refuse to leak a bogus value. This needs no slate or composition — only
/// the graph topology telling a draw edge from an ordinary one.
///
/// A boil-off vent (M12) is the same case with a different owner: its rate comes
/// from the holdup's enthalpy balance, `Engine::tick` writes it post-update, and
/// left pressure-driven it would drain a tank to atmosphere through a pipe
/// nobody declared. It is recognised by its ROLE rather than by its endpoints,
/// because a scenario is free to declare an ordinary pipe from a tank to an
/// atmosphere node and that pipe must stay pressure-driven.
pub fn edge_flows(
    graph: &PlantGraph,
    compiled: &BTreeMap<EdgeId, CompiledEdge>,
    pressures: &BTreeMap<NodeId, f64>,
    anchored: &BTreeSet<NodeId>,
    eps: f64,
) -> EdgeResults {
    let mut mass_flow = BTreeMap::new();
    let mut dissipation = BTreeMap::new();
    let mut throughput = 0.0f64;
    let mut pump_suction = BTreeMap::new();
    let mut pump_two_phase = BTreeMap::new();
    let mut compressor_suction = BTreeMap::new();
    for eid in graph.edge_ids() {
        let c = &compiled[&eid];
        let drawn = is_column_draw_edge(graph, eid);
        if let Some(s) = c.pump_suction.filter(|_| !drawn) {
            if anchored.contains(&c.src) {
                pump_suction.insert(
                    c.src,
                    PumpSuctionState {
                        npsh_available: Meter(s.npsh_available),
                        head_fraction: s.head_fraction,
                    },
                );
            }
        }
        let mdot = if drawn || graph.pipe(eid).leak.is_engine_written() {
            0.0
        } else if anchored.contains(&c.src) && anchored.contains(&c.tgt) {
            let dp = pressures[&c.src] - pressures[&c.tgt];
            c.rho * c.branch.flow(dp, eps)
        } else {
            0.0
        };
        // Φ = α·Q|Q|·Q with Q = ṁ/ρ. A closed branch has α = +∞ and ṁ = 0, so
        // the product would be ∞·0 = NaN; it is exactly the case with no flow to
        // heat, so it is zero by the same test that makes `flow` return zero.
        let q = mdot / c.rho;
        // Booked on the liquid's share of the volume alone on a two-phase edge
        // (M53, docs/DESIGN.md §58 fork 6); `heated_share` is exactly `1.0` on
        // every other edge, which multiplies nothing.
        let phi = if q == 0.0 {
            0.0
        } else {
            c.branch.alpha * q * q.abs() * q * c.heated_share
        };
        // The pressure a two-phase pump makes at this flow, `−(α_p·Q|Q| + β_p)`
        // on its own share of the branch (M54, docs/DESIGN.md §59).
        if let Some(t) = c.pump_two_phase.filter(|_| !drawn) {
            if anchored.contains(&c.src) {
                let rise = -(t.pump_branch.alpha * q * q.abs() + t.pump_branch.beta);
                pump_two_phase.insert(
                    c.src,
                    PumpTwoPhaseState {
                        void_fraction: t.void_fraction,
                        head_multiplier: t.head_multiplier,
                        pressure_rise: Pascal(rise),
                    },
                );
            }
        }
        if let Some(liquid_volume_share) = c.compressor_liquid {
            if anchored.contains(&c.src) {
                compressor_suction.insert(
                    c.src,
                    CompressorSuctionState {
                        liquid_volume_share,
                        volume_flow: q.max(0.0),
                    },
                );
            }
        }
        throughput = throughput.max(mdot.abs());
        mass_flow.insert(eid, mdot);
        dissipation.insert(eid, Watt(phi));
    }
    EdgeResults {
        mass_flow,
        dissipation,
        throughput,
        pump_suction,
        pump_two_phase,
        compressor_suction,
    }
}

/// True if `edge` is a column draw: one of its endpoints is a `Column` and the
/// *other* endpoint is one of that column's draw outlets. The feed edge — whose
/// far endpoint is the feeder, not a draw — is not matched, so it stays an
/// ordinary pressure-driven edge.
pub fn is_column_draw_edge(graph: &PlantGraph, edge: EdgeId) -> bool {
    // Every pipe of a draw LINE carries the draw too (M62.4b, docs/DESIGN.md
    // §67.13): prescribed, out of the solve, written by the engine.
    if graph.is_draw_line_edge(edge) {
        return true;
    }
    let (from, to) = graph.endpoints(edge);
    for (maybe_column, other) in [(from, to), (to, from)] {
        if let NodeKind::Column { draws, .. } = &graph.node(maybe_column).kind {
            if draws.iter().any(|d| d.outlet == other) {
                return true;
            }
        }
    }
    false
}

/// Build the solution with a final NaN/Inf scan (rule 5: nothing non-finite
/// escapes a solve) and the leak back-feed refusal. Only called on a converged
/// solve, hence `converged: true`.
///
/// **The back-feed refusal is here, in the shared epilogue, for the reason every
/// other shared rule is** — both fidelities must inherit it from one definition
/// or I5 stops meaning anything, and the compiler enforces that by making
/// `graph` a parameter of the one function all four solver exits already go
/// through.
///
/// *What it refuses, and why an `Err`.* An `Atmosphere` node's composition is
/// the first slate component — arbitrary, and honestly labelled so at
/// `energy::boundary_composition`, on the premise that leak edges run only
/// *into* it. A leak edge is pressure-driven like any other, so the premise
/// expires the moment one exists: a plant below `P_ATM` draws that arbitrary
/// component back in, and the result is mass-conserving, finite, deterministic
/// and wrong — DESIGN §5's silent hazard in the one place the code predicted it.
/// Of the four resolutions DESIGN §3b prices, this is the cheap one. Pinning a
/// real air composition is a change to every slate that owns an Atmosphere
/// (the FCC slate has no air-like cut); a one-way orifice is a check valve on a
/// hole, which is not physics — a hole admits air, and pretending it does not is
/// the last option in other clothes (the numerical objection once recorded here,
/// a `conducts` that depends on the pressure iterate, expired with M8.0's
/// active-set anchoring, and M30 built exactly such an element as
/// `NodeKind::CheckValve`); and back-feeding the plant's own composition models air ingress as nothing
/// happening. Refusing costs a game that pulls a leaking line below atmospheric
/// a hard error instead of a plausible picture, and buys the guarantee that no
/// invented composition ever enters the plant.
///
/// *Why the test needs no tolerance.* The refusal is `ṁ < 0` on the nose, and
/// that is exact rather than tight: an orifice branch is built with `beta = 0`
/// (`QuadraticBranch::orifice`, where the early return in `compile_edge` keeps
/// it structural), and `QuadraticBranch::flow`'s sign is `sign(dp − beta)`. So a
/// leak edge carries mass inward **iff** its junction is strictly below `P_ATM`,
/// which is the physical condition itself. There is no band of near-zero flows
/// to argue about: at `dp = 0` the flow is exactly 0 and this does not fire.
pub fn finalize(
    graph: &PlantGraph,
    pressures: &BTreeMap<NodeId, f64>,
    edges: EdgeResults,
    iterations: u32,
    residual: f64,
) -> Result<HydraulicSolution, SimError> {
    for eid in graph.edge_ids() {
        let pipe = graph.pipe(eid);
        let LeakRole::Orifice { area } = pipe.leak else {
            continue;
        };
        // A dormant leak cannot back-feed — it conducts nothing in either
        // direction — so this reads the AREA rather than trusting the flow to be
        // zero, and every reference plant with an undamaged declared leak path
        // stays on the same arm as a plant with no leak path at all.
        if area.value() > 0.0 && edges.mass_flow.get(&eid).copied().unwrap_or(0.0) < 0.0 {
            return Err(SimError::Numerical(format!(
                "leak '{}' ({eid:?}) back-feeds: the plant side is below atmospheric, so \
                 the solve draws {:.4e} kg/s of ATMOSPHERE into the plant. An Atmosphere \
                 node's composition is an arbitrary stand-in (the slate's first \
                 component), so continuing would inject a fluid nobody chose — \
                 mass-conserving, finite and wrong. Close the leak, or keep the line \
                 above {:.0} Pa (docs/DESIGN.md §3b)",
                pipe.name,
                -edges.mass_flow[&eid],
                P_ATM.value()
            )));
        }
    }
    let mut node_pressure = BTreeMap::new();
    for (nid, p) in pressures {
        if !p.is_finite() {
            return Err(SimError::NonFiniteState {
                location: format!("{nid:?} pressure"),
            });
        }
        node_pressure.insert(*nid, Pascal(*p));
    }
    for (eid, f) in &edges.mass_flow {
        if !f.is_finite() {
            return Err(SimError::NonFiniteState {
                location: format!("{eid:?} mass flow"),
            });
        }
    }
    // Dissipation is scanned separately rather than trusted to follow the flow:
    // it is a CUBE of the flow, so an edge whose ṁ is merely large produces a Φ
    // that overflows to +∞ while the flow itself stays finite. It also feeds a
    // temperature directly, where an infinity would surface as a bare
    // non-finite with no edge named.
    for (eid, phi) in &edges.dissipation {
        if !phi.value().is_finite() || phi.value() < 0.0 {
            return Err(SimError::NonFiniteState {
                location: format!("{eid:?} frictional dissipation ({} W)", phi.value()),
            });
        }
    }
    for (nid, suction) in &edges.pump_suction {
        if !suction.npsh_available.value().is_finite() || !suction.head_fraction.is_finite() {
            return Err(SimError::NonFiniteState {
                location: format!("{nid:?} pump suction"),
            });
        }
    }
    for (nid, pump) in &edges.pump_two_phase {
        if !pump.void_fraction.is_finite()
            || !pump.head_multiplier.is_finite()
            || !pump.pressure_rise.value().is_finite()
        {
            return Err(SimError::NonFiniteState {
                location: format!("{nid:?} pump in two-phase service"),
            });
        }
    }
    for (nid, drawn) in &edges.compressor_suction {
        if !drawn.liquid_volume_share.is_finite() || !drawn.volume_flow.is_finite() {
            return Err(SimError::NonFiniteState {
                location: format!("{nid:?} compressor suction"),
            });
        }
    }
    Ok(HydraulicSolution {
        draw_delivered: BTreeMap::new(),
        node_pressure,
        edge_mass_flow: edges.mass_flow,
        edge_dissipation: edges.dissipation,
        diagnostics: SolveDiagnostics {
            iterations,
            residual,
            converged: true,
            re_solves: 0,
            guess_dropped: false,
        },
        // Filled by the driver from the pass it ACCEPTS, never by a pass: a pass
        // does not know whether it will be kept (`solve_with_active_anchoring`).
        starved: BTreeMap::new(),
        vessel_residual: BTreeMap::new(),
        pump_suction: edges.pump_suction,
        pump_two_phase: edges.pump_two_phase,
        compressor_suction: edges.compressor_suction,
        // The driver's, from the line march (`march_draw_lines`).
        loop_delivered: BTreeMap::new(),
    })
}

#[cfg(test)]
mod haze_ramp_tests {
    //! A separator's gas a little condensed, through a valve and a hole (M91.7,
    //! docs/DESIGN.md §88.7, ledger row B74): from the gas's law to the
    //! two-phase one by a ramp.

    use super::*;
    use crate::gas_line_flash::tests::{model, slate};
    use crate::{ConstantEnthalpy, TroutonThermo};
    use refinery_core::graph::{Node, Pipe};
    use refinery_core::stream::Stream;
    use refinery_core::traits::VapourShare;
    use refinery_core::units::{JPerKg, Kelvin, Meter, SquareMeter, WattPerKelvin};

    const INLET: f64 = 150e5;

    /// The gas, `condensed` of it liquid, leaving the device's node
    /// from `inlet` to `outlet` [Pa] through a valve's edge or a hole.
    fn edge(hole: bool, condensed: f64, inlet: f64, outlet: f64) -> CompiledEdge {
        let owned = OwnedLineFlash::new(
            Box::new(model()),
            Box::new(TroutonThermo::new()),
            Box::new(ConstantEnthalpy),
        );
        let gas = Composition::from_weights(&[0.05, 0.02, 1.0]).unwrap();
        let mut graph = PlantGraph::new();
        let device = graph.add_node(Node {
            name: "device".into(),
            heat_input: Watt(0.0),
            kind: if hole {
                NodeKind::Junction
            } else {
                NodeKind::Valve {
                    cv_max: 20.0 / 3600.0 / 10.0,
                    opening: 1.0,
                    x_t: Some(0.7),
                }
            },
        });
        let out = graph.add_node(Node {
            name: "out".into(),
            heat_input: Watt(0.0),
            kind: NodeKind::Atmosphere,
        });
        let mut stream = Stream::stagnant(3, Kelvin(460.0), Pascal(INLET));
        stream.composition = gas.clone();
        let eid = graph.add_pipe(
            device,
            out,
            Pipe {
                name: "out_line".into(),
                length: Meter(2.0),
                diameter: Meter(0.1),
                friction_factor: 0.02,
                elevation_change: Meter(0.0),
                leak: if hole {
                    LeakRole::Orifice {
                        area: SquareMeter(1e-4),
                    }
                } else {
                    LeakRole::None
                },
                ambient_ua: WattPerKelvin::ZERO,
                stream,
            },
        );
        let mut states = NodeStates::default();
        states.temperature.insert(device, Kelvin(460.0));
        states.composition.insert(device, gas);
        states.vapour.insert(
            device,
            VapourShare {
                mass_fraction: 1.0 - condensed,
                latent: JPerKg(0.0),
                liquid_equivalent: Kelvin(470.0),
            },
        );
        let pressures = BTreeMap::from([(device, inlet), (out, outlet)]);
        compile_edge_with(&graph, eid, &slate(), &states, &pressures, owned.view()).unwrap()
    }

    fn flow(hole: bool, condensed: f64, inlet: f64, outlet: f64) -> f64 {
        let edge = edge(hole, condensed, inlet, outlet);
        edge.rho * edge.branch.flow(inlet - outlet, 0.0)
    }

    #[test]
    fn the_flow_ramps_from_the_gas_law_to_the_two_phase_one() {
        for hole in [false, true] {
            let at = |condensed| flow(hole, condensed, INLET, 100e5);
            let (gas, two_phase) = (at(0.0), at(0.02));
            let apart = (two_phase / gas - 1.0).abs();
            assert!(apart > 0.02, "hole {hole}: {gas} and {two_phase} kg/s");
            // To the haze the gas's own flow, to the bit; past the ramp the
            // two-phase one's.
            assert_eq!(at(0.9e-3), gas);
            assert_eq!(at(1.01e-2), two_phase);
            // Between them no step: a hundredth of the ramp moves the flow a
            // hundredth of the way, and always towards the far end.
            let steps = 100;
            let mut last = gas;
            for i in 0..=steps {
                let share = 1e-3 + 9e-3 * f64::from(i) / f64::from(steps);
                let now = at(share);
                let moved = (now - last) / (two_phase - gas);
                assert!(
                    (-1e-9..=0.011).contains(&moved),
                    "hole {hole}: {last} to {now} kg/s at {share} condensed"
                );
                last = now;
            }
            assert!((last / two_phase - 1.0).abs() < 1e-9);
        }
    }

    /// Newton's slopes through a valve on the ramp, in both columns: the frozen
    /// √-law's `±1/(2·dp)`, the blend's own share, and upstream the density's,
    /// against centred differences of the recompiled flow.
    #[test]
    fn a_valve_on_the_ramp_has_its_flows_slope() {
        let h = 100.0;
        for condensed in [0.0, 0.002, 0.005, 0.009] {
            for outlet in [140e5, 110e5, 80e5] {
                let at = |inlet, outlet| flow(false, condensed, inlet, outlet);
                let whole = at(INLET, outlet);
                let edge = edge(false, condensed, INLET, outlet);
                let dp = INLET - outlet;
                let choke = edge.choke.unwrap_or(ChokeSlope { src: 0.0, tgt: 0.0 });
                let density = edge.density_slope.map_or(0.0, |d| d.share(dp, 0.0)) / whole;
                for (slope, found) in [
                    (
                        0.5 / dp + choke.src + density,
                        at(INLET + h, outlet) - at(INLET - h, outlet),
                    ),
                    (
                        choke.tgt - 0.5 / dp,
                        at(INLET, outlet + h) - at(INLET, outlet - h),
                    ),
                ] {
                    let found = found / (2.0 * h) / whole;
                    assert!(
                        (slope - found).abs() < 1e-3 * found.abs().max(1e-9),
                        "{condensed} at {outlet} Pa: {slope:e} against {found:e}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod density_table_tests {
    //! The mixed streams' density table (M92.4d, docs/DESIGN.md §89.10): the
    //! flash's density to a part in 10⁹, whatever was asked before.

    use super::*;
    use crate::gas_line_flash::tests::{feed, model, slate};
    use crate::{ConstantEnthalpy, TroutonThermo};

    fn owned() -> OwnedLineFlash {
        OwnedLineFlash::new(
            Box::new(model()),
            Box::new(TroutonThermo::new()),
            Box::new(ConstantEnthalpy),
        )
    }

    /// The reactor's feed; a separator's gas with its trace of oil, at 50 °C
    /// inside the range past its dew point; a separator's oil with the hydrogen dissolved in it.
    fn streams() -> [Composition; 3] {
        [
            feed(),
            Composition::from_weights(&[2e-4, 1e-5, 1.0]).unwrap(),
            Composition::from_weights(&[0.2, 0.8, 7.8e-4]).unwrap(),
        ]
    }

    fn ask(owned: &OwnedLineFlash, c: &Composition, t: f64, p: f64) -> TwoPhaseDensity {
        owned
            .view()
            .density(&slate(), c, Kelvin(t), Pascal(p))
            .unwrap()
            .unwrap()
    }

    fn flashed(owned: &OwnedLineFlash, c: &Composition, t: f64, p: f64) -> TwoPhaseDensity {
        LineFlash {
            memo: None,
            ..owned.view()
        }
        .density(&slate(), c, Kelvin(t), Pascal(p))
        .unwrap()
        .unwrap()
    }

    /// Pressures that fall anywhere in a cell: 1.03 apart, 2 to 200 bar.
    fn pressures() -> Vec<f64> {
        (0..156).map(|i| 2.0e5 * 1.03f64.powi(i)).collect()
    }

    #[test]
    fn a_table_reads_the_flashs_density() {
        let owned = owned();
        let mut worst = [0.0f64; 3];
        for composition in &streams() {
            for t in [320.0, 420.0, 430.0, 560.0, 690.0] {
                for p in pressures() {
                    let read = ask(&owned, composition, t, p);
                    let exact = flashed(&owned, composition, t, p);
                    let volume = |d: &TwoPhaseDensity| 1.0 / d.mixture.value();
                    let share = |d: &TwoPhaseDensity| d.vapour.value() / d.mixture.value();
                    worst[0] = worst[0].max((volume(&read) / volume(&exact) - 1.0).abs());
                    worst[1] =
                        worst[1].max((read.liquid_volume_share - exact.liquid_volume_share).abs());
                    worst[2] = worst[2].max((share(&read) - share(&exact)).abs());
                }
            }
        }
        println!(
            "worst: volume {:e}, liquid share {:e}, q {:e}",
            worst[0], worst[1], worst[2]
        );
        assert!(worst.iter().all(|w| *w < 1e-9), "{worst:?}");
    }

    /// What a table reads is a function of the question alone: the same bits
    /// from a fresh table, from one asked in the other order, and after solves
    /// that forgot part of it.
    #[test]
    fn a_table_forgets_what_was_asked_before() {
        let (up, down) = (owned(), owned());
        for composition in &streams() {
            for t in [320.0, 560.0] {
                let mut asked = pressures();
                asked.extend(asked.clone().iter().map(|p| p + 100.0));
                let first: Vec<_> = asked.iter().map(|p| ask(&up, composition, t, *p)).collect();
                for (p, first) in asked.iter().zip(&first).rev() {
                    assert_eq!(ask(&down, composition, t, *p), *first, "{t} K, {p} Pa");
                }
                up.begin_solve();
                down.begin_solve();
                down.begin_solve();
                for (p, first) in asked.iter().zip(&first).step_by(7) {
                    assert_eq!(ask(&up, composition, t, *p), *first);
                    assert_eq!(ask(&down, composition, t, *p), *first);
                }
            }
        }
    }

    /// Two pressures a hair either side of every coarse grid pressure, and
    /// across a separator's gas's dew point: no step in the density.
    #[test]
    fn a_table_has_no_step() {
        let owned = owned();
        for composition in &streams() {
            for t in [320.0, 560.0] {
                for at in 1570..2150 {
                    let p = (f64::from(at) * TABLE_STEPS[0]).exp();
                    let (below, above) = (p * (1.0 - 1e-9), p * (1.0 + 1e-9));
                    let ratio = ask(&owned, composition, t, above).mixture.value()
                        / ask(&owned, composition, t, below).mixture.value();
                    assert!((ratio - 1.0).abs() < 2e-8, "{t} K, {p} Pa: {ratio}");
                }
            }
        }
    }

    /// The point of it: a pressure walked over a bar costs some tens of flashes,
    /// not one a question — and as few across the dew point of a separator's
    /// gas, where its own outlet line stands.
    #[test]
    fn a_walk_in_pressure_costs_few_flashes() {
        let [_, gas, _] = streams();
        let probe = owned();
        let (mut dry, mut wet) = (2.0e5, 200.0e5);
        let t = 323.0;
        let first = [dry, wet].map(|p| flashed(&probe, &gas, t, p).liquid_volume_share);
        assert!(first[0] == 0.0 && first[1] > 0.0, "no dew point: {first:?}");
        for _ in 0..60 {
            let middle = 0.5 * (dry + wet);
            if flashed(&probe, &gas, t, middle).liquid_volume_share > 0.0 {
                wet = middle;
            } else {
                dry = middle;
            }
        }
        let owned = owned();
        for i in -1000..1000 {
            ask(&owned, &gas, t, wet + 50.0 * f64::from(i));
        }
        let across = {
            let memo = owned.memo.borrow();
            memo.tables.nodes + memo.current.len()
        };
        println!("dew point {wet} Pa at {t} K: {across} flashes for 2 000 questions");
        assert!(across < 120, "{across} flashes for 2 000 questions");
        for composition in &streams() {
            for i in 0..2000 {
                ask(&owned, composition, 323.0, 150.0e5 + 50.0 * f64::from(i));
            }
        }
        let memo = owned.memo.borrow();
        let flashes = memo.tables.nodes + memo.current.len() - across;
        assert!(flashes < 100, "{flashes} flashes for 6 000 questions");
    }
}

#[cfg(test)]
mod density_memo_tests {
    //! The solver's density memo (M56, docs/DESIGN.md §61): a remembered answer
    //! is the model's own, bit for bit, and nothing else.

    use super::*;
    use crate::line_flash::EquilibriumLineFlash;
    use crate::{ConstantEnthalpy, ConstantThermo, TroutonThermo};
    use refinery_core::components::{PseudoComponent, Slate};
    use refinery_core::units::{JPerKgK, KgPerM3, KgPerMol};

    /// The flashing rundown's two naphtha cuts, the heavy one's boiling point
    /// moved by `heavy_shift` [K].
    fn naphtha(heavy_shift: f64) -> Slate {
        let cut = |name: &str, tb_c: f64, molar_mass: f64, density: f64, cp: f64| PseudoComponent {
            name: name.into(),
            tb: Kelvin(tb_c + 273.15),
            molar_mass: KgPerMol(molar_mass),
            density: Some(KgPerM3(density)),
            cp: JPerKgK(cp),
            cp_shape: None,
            phase: Phase::Liquid,
            dh_vap: None,
            cp_vapour: None,
            free_water: false,
        };
        Slate::new(vec![
            cut("light_naphtha", 80.0, 0.100, 680.0, 2200.0),
            cut("heavy_naphtha", 150.0 + heavy_shift, 0.130, 750.0, 2100.0),
        ])
        .unwrap()
    }

    fn equilibrium() -> OwnedLineFlash {
        OwnedLineFlash::new(
            Box::new(EquilibriumLineFlash::default()),
            Box::new(TroutonThermo::new()),
            Box::new(ConstantEnthalpy),
        )
    }

    /// The model's own answer, through a view with no memo.
    fn unremembered(
        owned: &OwnedLineFlash,
        slate: &Slate,
        composition: &Composition,
        liquid_equivalent: f64,
        pressure: f64,
    ) -> Option<TwoPhaseDensity> {
        LineFlash {
            memo: None,
            ..owned.view()
        }
        .density(
            slate,
            composition,
            Kelvin(liquid_equivalent),
            Pascal(pressure),
        )
        .unwrap()
    }

    fn bits(density: Option<TwoPhaseDensity>) -> Option<(u64, u64)> {
        density.map(|d| (d.mixture.value().to_bits(), d.liquid_volume_share.to_bits()))
    }

    /// Asked twice over a grid that boils and one that does not, the memo
    /// answers every second asking and adds nothing — and every answer, first
    /// or second, is the model's to the bit.
    #[test]
    fn a_remembered_density_is_the_models_bit_for_bit() {
        let owned = equilibrium();
        let slate = naphtha(0.0);
        let blend = Composition::from_weights(&[0.7, 0.3]).unwrap();
        let grid: Vec<(f64, f64)> = [370.0, 388.15, 400.0]
            .iter()
            .flat_map(|&t| [1.1e5, 1.4e5, 2.0e5, 3.0e5].map(move |p| (t, p)))
            .collect();
        let mut boiled = 0;
        for round in 0..2 {
            for &(t, p) in &grid {
                let remembered = owned
                    .view()
                    .density(&slate, &blend, Kelvin(t), Pascal(p))
                    .unwrap();
                let direct = unremembered(&owned, &slate, &blend, t, p);
                assert_eq!(
                    bits(remembered),
                    bits(direct),
                    "round {round}, {t} K, {p} Pa"
                );
                boiled += usize::from(round == 0 && direct.is_some());
            }
            assert_eq!(
                owned.memo.borrow().current.len(),
                grid.len(),
                "round {round}"
            );
        }
        assert!(
            boiled > 0 && boiled < grid.len(),
            "the grid must boil and not boil"
        );
    }

    /// One ulp of any input is another key: the key holds every bit of the
    /// pressure, the liquid-equivalent temperature and the composition.
    #[test]
    fn the_key_tells_every_input_apart_by_one_ulp() {
        let blend = Composition::from_weights(&[0.7, 0.3]).unwrap();
        let leaner = Composition::from_weights(&[0.7f64.next_down(), 0.3]).unwrap();
        let (t, p): (f64, f64) = (388.15, 1.4e5);
        let key = |c: &Composition, t: f64, p: f64| DensityMemo::key(c, Kelvin(t), Pascal(p));
        let keys = [
            key(&blend, t, p),
            key(&blend, t, p.next_up()),
            key(&blend, t.next_up(), p),
            key(&leaner, t, p),
        ];
        for i in 0..keys.len() {
            for j in (i + 1)..keys.len() {
                assert_ne!(keys[i], keys[j], "cases {i} and {j}");
            }
        }
    }

    /// Questions a hair apart, each answered differently by the model, are each
    /// recalled as their own answer.
    #[test]
    fn nearby_questions_are_recalled_as_their_own_answers() {
        let owned = equilibrium();
        let slate = naphtha(0.0);
        let blend = Composition::from_weights(&[0.7, 0.3]).unwrap();
        let leaner = Composition::from_weights(&[0.7 - 1e-9, 0.3]).unwrap();
        let (t, p): (f64, f64) = (388.15, 1.4e5);
        let cases = [
            (&blend, t, p),
            (&blend, t, p * (1.0 + 1e-9)),
            (&blend, t + 1e-6, p),
            (&leaner, t, p),
        ];
        let answers: Vec<_> = cases
            .iter()
            .map(|&(c, t, p)| unremembered(&owned, &slate, c, t, p))
            .collect();
        for (i, answer) in answers.iter().enumerate().skip(1) {
            assert_ne!(
                bits(answers[0]),
                bits(*answer),
                "case {i} must answer differently"
            );
        }
        for _ in 0..2 {
            for (&(c, t, p), answer) in cases.iter().zip(&answers) {
                let remembered = owned
                    .view()
                    .density(&slate, c, Kelvin(t), Pascal(p))
                    .unwrap();
                assert_eq!(bits(remembered), bits(*answer));
            }
        }
    }

    /// The memo holds one slate's answers: the same question on another slate
    /// empties it and is answered afresh.
    #[test]
    fn a_different_slate_empties_the_memo() {
        let owned = equilibrium();
        let blend = Composition::from_weights(&[0.7, 0.3]).unwrap();
        let (t, p): (f64, f64) = (388.15, 1.4e5);
        for slate in [naphtha(0.0), naphtha(10.0), naphtha(0.0)] {
            let remembered = owned
                .view()
                .density(&slate, &blend, Kelvin(t), Pascal(p))
                .unwrap();
            assert_eq!(
                bits(remembered),
                bits(unremembered(&owned, &slate, &blend, t, p))
            );
            assert_eq!(owned.memo.borrow().current.len(), 1);
        }
        assert_ne!(
            bits(unremembered(&owned, &naphtha(0.0), &blend, t, p)),
            bits(unremembered(&owned, &naphtha(10.0), &blend, t, p)),
            "the two slates must answer differently, or the test proves nothing"
        );
    }

    /// An `Err` is raised every time it is asked, never remembered: a thermo
    /// with no K-values cannot flash.
    #[test]
    fn a_failed_density_is_not_remembered() {
        let owned = OwnedLineFlash::new(
            Box::new(EquilibriumLineFlash::default()),
            Box::new(ConstantThermo),
            Box::new(ConstantEnthalpy),
        );
        let slate = naphtha(0.0);
        let blend = Composition::from_weights(&[0.7, 0.3]).unwrap();
        for _ in 0..2 {
            assert!(owned
                .view()
                .density(&slate, &blend, Kelvin(388.15), Pascal(1.4e5))
                .is_err());
            assert!(owned.memo.borrow().current.is_empty());
        }
    }

    /// Two solves of memory: what a solve asks again is carried into it, what
    /// two solves in a row did not ask is gone, and no map grows past its cap.
    #[test]
    fn the_memo_keeps_what_solves_repeat_and_stays_bounded() {
        let slate = naphtha(0.0);
        let answer = Some(TwoPhaseDensity {
            mixture: KgPerM3(44.0),
            liquid_volume_share: 0.06,
            vapour: KgPerM3(2.0),
        });
        let mut memo = DensityMemo::default();
        assert_eq!(
            memo.recall(&slate, &[1]),
            None,
            "an empty memo knows nothing"
        );
        memo.remember(vec![1], answer);
        memo.remember(vec![2], None);
        memo.begin_solve();
        assert_eq!(
            memo.recall(&slate, &[1]),
            Some(answer),
            "asked again a solve later"
        );
        memo.begin_solve();
        assert_eq!(
            memo.recall(&slate, &[1]),
            Some(answer),
            "carried by its asking"
        );
        assert_eq!(memo.recall(&slate, &[2]), None, "two solves unasked");

        for k in 0..(DENSITY_MEMO_CAPACITY as u64 + 10) {
            memo.remember(vec![10 + k], None);
        }
        assert_eq!(memo.current.len(), DENSITY_MEMO_CAPACITY);
        memo.begin_solve();
        memo.begin_solve();
        assert!(memo.current.is_empty() && memo.previous.is_empty());
    }
}

#[cfg(test)]
mod pump_inlet_search_tests {
    //! The pump inlet's root search (M56.2, docs/DESIGN.md §61.5): grown from
    //! the pressure the node holds, it closes where the cold search does, on
    //! the cold search's own terms, in a fraction of the questions.

    use super::*;

    /// The tolerance the solvers hand the search [kg/s]: a hundredth of the
    /// game solver's absolute bar.
    const TOL: f64 = 1e-10;

    /// The regularised square-root law (§11): flow per unit conductance at a
    /// drop `dp` [Pa], linear within about 1 Pa of zero.
    fn branch(dp: f64) -> f64 {
        dp / (dp.abs() + 1.0).sqrt()
    }

    /// The gas-lock story's dying pump, reduced to its inlet: a supply at
    /// 2.4 bar draws in through a line of liquid, and the pump's outlet runs to
    /// a node `rise` [Pa] above its root, at the pump's boiling stream's
    /// density going forward and the trapped liquid's going back — the
    /// thirtyfold jump at zero flow (§61.4). Falls as the inlet's pressure
    /// rises; its root is `root` [Pa].
    fn dying_pump(root: f64) -> impl Fn(f64) -> f64 {
        let supply = 2.4e5;
        let into = move |p: f64| 699.6 * 1e-3 * branch(supply - p);
        let at_root = into(root);
        move |p: f64| {
            let dp = p - root;
            let density = if dp >= 0.0 { 22.7 } else { 699.6 };
            into(p) - at_root - density * 1e-3 * branch(dp)
        }
    }

    /// The search on `balance` from `held` under `ceiling`, and how many
    /// pressures it asked about.
    fn search(held: f64, ceiling: f64, balance: impl Fn(f64) -> f64) -> (Option<f64>, usize) {
        let mut asked = 0;
        let root = inlet_root(held, ceiling, TOL, |p| {
            asked += 1;
            Ok(balance(p))
        })
        .unwrap();
        (root, asked)
    }

    /// From either side of the root, near and far, the warm search ends where
    /// the cold one (a held pressure it cannot start from) does: on a pressure
    /// whose balance meets the tolerance, a hair from the cold answer.
    #[test]
    fn a_warm_search_closes_where_the_cold_one_does() {
        for root in [1.5e5, 2.4e5 - 3.0, 2.4e5 + 5_618.0] {
            let balance = dying_pump(root);
            let ceiling = 3.0e5;
            let (cold, _) = search(f64::NAN, ceiling, &balance);
            let cold = cold.expect("the cold search must find the root");
            assert!(balance(cold).abs() <= TOL, "cold, root {root}");
            for offset in [-1e5, -5e3, -216.0, -1.0, -1e-3, 1e-3, 1.0, 216.0, 5e3] {
                let held = (root + offset).min(ceiling);
                let (warm, _) = search(held, ceiling, &balance);
                let warm = warm.expect("the warm search must find the root");
                assert!(
                    balance(warm).abs() <= TOL,
                    "root {root}, held {held}: balance {}",
                    balance(warm)
                );
                assert!(
                    (warm - cold).abs() <= 1e-6,
                    "root {root}, held {held}: warm {warm} against cold {cold}"
                );
            }
        }
    }

    /// A held pressure already within the tolerance is not simply kept: it is
    /// bracketed and closed like any other (a kept one stopped the engine's
    /// re-solve settling, M54.1's plant), for a handful of questions, and ends
    /// within the tolerance.
    #[test]
    fn a_held_root_is_closed_again_for_a_few_questions() {
        let root = 2.4e5 - 3.0;
        let balance = dying_pump(root);
        let (answer, asked) = search(root, 3.0e5, &balance);
        assert!(balance(root).abs() <= TOL);
        let answer = answer.expect("the root");
        assert!(balance(answer).abs() <= TOL, "balance {}", balance(answer));
        assert!((2..=6).contains(&asked), "{asked} questions");
    }

    /// The point of it. Started within a pascal of its root — where most of a
    /// converging solve's searches start — the warm search asks fewer questions
    /// than the cold one, and two or three from a pascal off, where its first
    /// step brackets a root the square-root law is linear around. Started far
    /// off, its walk out costs at most a few more than the cold search: the
    /// closing, not the bracket, is most of the cost on a balance with a kink
    /// at its root (on this one, 30–60 questions from a cold start).
    #[test]
    fn a_warm_search_near_its_root_asks_fewer_questions() {
        for root in [1.5e5, 2.4e5 - 3.0, 2.4e5 + 5_618.0] {
            let balance = dying_pump(root);
            let (_, cold) = search(f64::NAN, 3.0e5, &balance);
            for offset in [-1.0, -1e-3, 1e-3, 1.0] {
                let (_, warm) = search(root + offset, 3.0e5, &balance);
                assert!(
                    warm < cold,
                    "root {root}, held {offset} Pa off: warm {warm} against cold {cold}"
                );
                if offset.abs() == 1.0 {
                    assert!(warm <= 3, "root {root}, held {offset} Pa off: {warm}");
                }
            }
            for offset in [-1e5, -5e3, -216.0, 216.0, 5e3] {
                let held = (root + offset).min(3.0e5);
                let (_, warm) = search(held, 3.0e5, &balance);
                assert!(
                    warm <= cold + 8,
                    "root {root}, held {offset} Pa off: warm {warm} against cold {cold}"
                );
            }
        }
    }

    /// The warm walk stays inside the cold search's own ends — the pressure
    /// floor below, the neighbours' pressures above — and so never asks about a
    /// pressure the cold search would not. Unbounded, it asked the line flash
    /// about 1.07e9 Pa while being built, where no bubble point exists (an
    /// `Err`). Here the balance refuses outside `[floor, 1.25e6]` Pa, inside
    /// which the cold search's doubling closes on a root at 9e5 Pa.
    #[test]
    fn the_warm_walk_stays_inside_the_cold_brackets_ends() {
        let guarded = |root: f64| {
            let balance = dying_pump(root);
            move |p: f64| -> Result<f64, SimError> {
                if (RHO_EVAL_P_FLOOR..=1.25e6).contains(&p) {
                    Ok(balance(p))
                } else {
                    Err(SimError::Numerical(format!("no bubble point at {p} Pa")))
                }
            }
        };
        for (root, held) in [(9.0e5, 2.9e5), (50.0, 2.0e5)] {
            let balance = guarded(root);
            let answer = inlet_root(held, 3.0e5, TOL, &balance)
                .unwrap_or_else(|e| panic!("root {root}, held {held}: {e}"))
                .expect("a root inside the bounds");
            assert!(balance(answer).unwrap().abs() <= TOL, "root {root}");
        }
    }

    /// Where the warm bracket cannot close — the root past the ceiling, or a
    /// balance that is not finite on its way — the cold search answers, as it
    /// did before; with no root at all, there is none.
    #[test]
    fn where_the_warm_bracket_cannot_close_the_cold_one_answers() {
        // The root above the neighbours' pressures: found by doubling.
        let high = dying_pump(4.0e5);
        let (root, _) = search(2.5e5, 3.0e5, &high);
        let root = root.expect("past the ceiling, the doubling must find it");
        assert!(high(root).abs() <= TOL, "balance {}", high(root));

        // Not finite where the warm walk's last step before the root lands
        // (its sixth, 227 449 Pa): a bracket with that end could not close,
        // so the walk refuses it and the cold bracket, from the floor, finds
        // the root.
        let root_at = 2.4e5 - 3.0;
        let base = dying_pump(root_at);
        let broken = |p: f64| {
            if (2.27e5..2.28e5).contains(&p) {
                f64::NAN
            } else {
                base(p)
            }
        };
        let (root, _) = search(1.9e5, 3.0e5, broken);
        let root = root.expect("the cold bracket must find it");
        assert!(base(root).abs() <= TOL, "balance {}", base(root));

        // No root at all, from either kind of start.
        for held in [2.0e5, f64::NAN] {
            let (root, _) = search(held, 3.0e5, |_| -1.0);
            assert!(root.is_none(), "negative everywhere, held {held}");
            let (root, _) = search(held, 3.0e5, |_| 1.0);
            assert!(root.is_none(), "positive everywhere, held {held}");
        }
    }
}

/// Where each draw line pins its nodes for this tick's solve, and its pumps'
/// two-phase states (M62.4b, docs/DESIGN.md §67.13). Empty on every plant
/// whose draws end at their stores.
#[derive(Debug, Default)]
pub struct DrawLinePins {
    /// Each line node's pressure [Pa].
    pub pressure: BTreeMap<NodeId, f64>,
    /// Each line pump's state at the line's flow, where its suction is a
    /// boiling plant's (`compile_edge_at`'s two-phase pump branch).
    pub pump_two_phase: BTreeMap<NodeId, PumpTwoPhaseState>,
    /// Each pumparound loop whose line cannot deliver its set flow, by its
    /// first pipe: the most it delivers [kg/s] (M72.3, docs/DESIGN.md §77.13)
    /// — `HydraulicSolution::loop_delivered`.
    pub loop_delivered: BTreeMap<EdgeId, KgPerSec>,
    /// Each column draw whose line cannot carry what its march asked, by its
    /// first pipe: the most it delivers [kg/s] (M86.2, docs/DESIGN.md §84.2)
    /// — `HydraulicSolution::draw_delivered`.
    pub draw_delivered: BTreeMap<EdgeId, KgPerSec>,
}

/// Bisection steps on a short loop line's flow (M72.3): 2^-60 of its
/// setpoint, under an `f64`'s spacing at it.
const LOOP_DELIVERY_BISECTIONS: u32 = 60;

/// One line marched at one flow: where it arrives [Pa], and its pins.
struct LineMarch {
    arrival: f64,
    /// The store the line ends at — a draw's tank, a loop's own column —
    /// and its pressure [Pa].
    store: (NodeId, f64),
    pressure: Vec<(NodeId, f64)>,
    pump_two_phase: Vec<(NodeId, PumpTwoPhaseState)>,
    /// An open hole on the line took all that reached it (M91.2,
    /// docs/DESIGN.md §88.2): nothing is left to deliver, the line's control
    /// valve (implicit) shut against its store.
    emptied: bool,
}

impl LineMarch {
    /// Whether the line arrives at its store's pressure at least — the rest
    /// its control valve, implicit — or has nothing left to deliver there.
    fn reaches(&self) -> bool {
        self.emptied || self.arrival >= self.store.1
    }
}

/// The flow solve's own small-drop band on a hole's flow [Pa], its default
/// `eps_dp` (`NewtonFlowSolver`, `SimpleFlowSolver`): the march's estimate
/// of a line hole's leak (M91.2), which sets only the pressures past it.
const LINE_HOLE_EPS_DP: f64 = 1.0;

/// Bisection steps on the pressure at which a line hole passes exactly what
/// reaches it (M91.2): 2^-60 of the bracket.
const LINE_HOLE_BISECTIONS: u32 = 60;

/// What an open hole on a draw line leaks [kg/s] at the pressure `at` [Pa]
/// of its junction (M91.2, docs/DESIGN.md §88.2): the hole's own compiled
/// branch — Torricelli, the gas nozzle or the boiling jet, as anywhere —
/// from the junction to its vent's pinned pressure.
#[allow(clippy::too_many_arguments)]
fn line_hole_leak(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    flash: LineFlash<'_>,
    junction: NodeId,
    hole: EdgeId,
    vent: (NodeId, f64),
    at: f64,
) -> Result<f64, SimError> {
    let pressures = BTreeMap::from([(junction, at), vent]);
    let compiled = compile_edge_at(
        graph,
        hole,
        slate,
        previous_states,
        &pressures,
        flash,
        junction,
        None,
    )?;
    Ok(compiled.rho * compiled.branch.flow(at - vent.1, LINE_HOLE_EPS_DP))
}

/// March every draw line from its column's pinned pressure, edge by edge,
/// `P_{k+1} = P_k − Δp_k(ṁ)`, each edge's own branch — friction and elevation,
/// a pump's curve on its outlet with M54's two-phase multiplier — at its upwind
/// state's density, `ṁ` the line's stored flow: last tick's draw, written by
/// the engine after its sweep (zero on the first tick, static heads only).
///
/// The first edge's upwind state is the DRAW's, from the previous tick's
/// separation (a liquid at its stage), not the column's mixed feed; before any
/// separation, the pipe's stored stream. The last edge's arrival must reach
/// its store's pressure — the rest is the line's control valve, implicit — or
/// the line cannot deliver its draw.
///
/// **A short draw line delivers what it can** (M86.2, docs/DESIGN.md
/// §84.2), found as a short loop's is: the flow at which the march arrives
/// at its store's pressure, by bisection, or zero where even no flow cannot —
/// pinned at that flow and reported in `draw_delivered`; the column runs the
/// draw at no more, and refuses, naming the line, where it cannot. A draw has
/// no setpoint here, so a line its column ran short last tick
/// (`Separation::short_draws`) is marched at what the column wanted of it,
/// and released once it carries that; every other line at its stored flow,
/// as before, the search made only when that falls short.
///
/// **A pumparound loop's line does not refuse** (M72.3, docs/DESIGN.md
/// §77.13): marched at its set flow, a line that arrives short of its column
/// delivers the most it can — the flow at which the march arrives at the
/// column's pressure, by bisection on the march at the stored state, or zero
/// where even no flow cannot (the return enters higher than the draw, so a
/// stopped pump stops its loop) — pinned at that flow and reported in
/// `loop_delivered`. A loop that delivers its setpoint is pinned at its stored
/// flow, as a draw line is.
///
/// **On a column that declares its trays** (M73.2, docs/DESIGN.md §78.1,
/// §78.9) each line starts at its own stage's pressure, and a loop arrives
/// against its return stage's — the pressures the column's previous
/// separation solved its stages at (`Separation::stage_pressure`), a tick
/// late as the drawn liquid is. Every other line, the distillate's at the
/// condenser, and every line before the column's first separation, starts at
/// the column's declared pressure, as before.
pub fn march_draw_lines(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    flash: LineFlash<'_>,
) -> Result<DrawLinePins, SimError> {
    let mut pins = DrawLinePins::default();
    let march = |column: NodeId, line: &[EdgeId], ends: LineEnds, mass_flow: f64| {
        march_line(
            graph,
            slate,
            previous_states,
            flash,
            column,
            line,
            ends,
            mass_flow,
        )
    };
    let pin = |pins: &mut DrawLinePins, marched: LineMarch| {
        pins.pressure.extend(marched.pressure);
        pins.pump_two_phase.extend(marched.pump_two_phase);
    };
    for (column, index, line) in graph.draw_lines() {
        let mass_flow = graph.pipe(line[0]).stream.mass_flow.value().max(0.0);
        let stage = match &graph.node(column).kind {
            NodeKind::Column { draws, .. } => draws.get(index).and_then(|draw| draw.stage),
            _ => None,
        };
        let ends = LineEnds {
            start: line_stage_pressure(graph, previous_states, column, stage)?,
            store: None,
        };
        let marched = march(column, line, ends, mass_flow)?;
        // What the column wanted of a line it ran short last tick.
        let wanted = previous_states
            .column_separation
            .get(&column)
            .and_then(|separation| separation.short_draws.iter().find(|s| s.draw == index))
            .map(|short| short.wanted.value());
        let set = match wanted {
            None if marched.reaches() => {
                pin(&mut pins, marched);
                continue;
            }
            None => mass_flow,
            Some(wanted) => {
                let at_wanted = march(column, line, ends, wanted)?;
                if at_wanted.reaches() {
                    // Released: it carries what was wanted.
                    pin(
                        &mut pins,
                        if marched.reaches() {
                            marched
                        } else {
                            at_wanted
                        },
                    );
                    continue;
                }
                wanted
            }
        };
        // Short: the most it delivers, `lo` arriving at its store at least.
        let at_zero = march(column, line, ends, 0.0)?;
        let (delivered, marched) = if !at_zero.reaches() {
            (0.0, at_zero)
        } else {
            let (mut lo, mut hi) = ((0.0, at_zero), set);
            for _ in 0..LOOP_DELIVERY_BISECTIONS {
                let mid = 0.5 * (lo.0 + hi);
                let at_mid = march(column, line, ends, mid)?;
                if at_mid.reaches() {
                    lo = (mid, at_mid);
                } else {
                    hi = mid;
                }
            }
            lo
        };
        pins.draw_delivered.insert(line[0], KgPerSec(delivered));
        pin(&mut pins, marched);
    }
    // A pumparound loop's line marches the same way, its "store" its own
    // column (M72.2, docs/DESIGN.md §77.2).
    for (column, index, line) in graph.loop_lines() {
        let NodeKind::Column {
            cascade: Some(spec),
            ..
        } = &graph.node(column).kind
        else {
            continue;
        };
        let declared = &spec.loops[index];
        let set = declared.flow.value();
        let ends = LineEnds {
            start: line_stage_pressure(graph, previous_states, column, Some(declared.draw_stage))?,
            store: Some(line_stage_pressure(
                graph,
                previous_states,
                column,
                Some(declared.return_stage),
            )?),
        };
        let march = |line: &[EdgeId], mass_flow: f64| march(column, line, ends, mass_flow);
        let stored = graph.pipe(line[0]).stream.mass_flow.value().max(0.0);
        let marched = march(line, stored)?;
        if stored == set && marched.reaches() {
            pin(&mut pins, marched);
            continue;
        }
        let at_set = march(line, set)?;
        if at_set.reaches() {
            // It delivers its setpoint: pinned where it ran, as a draw line
            // is, unless that flow (above a new, lower setpoint) falls short.
            pin(&mut pins, if marched.reaches() { marched } else { at_set });
            continue;
        }
        // Short: the most it delivers, `lo` arriving at the column at least.
        let at_zero = march(line, 0.0)?;
        let (delivered, marched) = if !at_zero.reaches() {
            (0.0, at_zero)
        } else {
            let (mut lo, mut hi) = ((0.0, at_zero), set);
            for _ in 0..LOOP_DELIVERY_BISECTIONS {
                let mid = 0.5 * (lo.0 + hi);
                let at_mid = march(line, mid)?;
                if at_mid.reaches() {
                    lo = (mid, at_mid);
                } else {
                    hi = mid;
                }
            }
            lo
        };
        pins.loop_delivered.insert(line[0], KgPerSec(delivered));
        pin(&mut pins, marched);
    }
    // A column's relief valve (M75.3.2, docs/DESIGN.md §80.6): both its
    // pipes prescribed, the vent the column's, so it has no equation of its
    // own — pinned at its inlet, the column's top, where its spring reads
    // (the inlet pipe's loss neglected, as the column's solve neglects it,
    // §80.5). Not marched: its line carries a vapour, and the back pressure
    // it builds is neglected (DEFERRED C34) — the valve is choked across
    // nearly all its band, where back pressure moves nothing.
    for (column, relief) in graph.column_reliefs() {
        pins.pressure.insert(
            relief.valve,
            line_stage_pressure(graph, previous_states, column, None)?,
        );
    }
    // Its make-up gas's supply and its drum's vent the same way (M94, M95.1,
    // docs/DESIGN.md §92, §94): each pinned at its inlet, the supply's
    // pressure and the drum's.
    for (_, gas) in graph.make_up_gases() {
        pins.pressure
            .insert(gas.supply.valve, gas.supply_pressure.value());
    }
    for (column, vent) in graph.drum_vents() {
        let drum = match &graph.node(column).kind {
            NodeKind::Column {
                cascade: Some(spec),
                ..
            } => spec
                .holdup
                .as_ref()
                .and_then(|holdup| holdup.state.as_ref())
                .and_then(|state| state.drum_pressure),
            _ => None,
        };
        pins.pressure.insert(
            vent.valve,
            match drum {
                Some(drum) => drum.value(),
                None => line_stage_pressure(graph, previous_states, column, None)?,
            },
        );
    }
    // A closed tank's gas valves the same way (M99, docs/DESIGN.md §99).
    for (_, space) in gas_spaces(graph) {
        for valve in [&space.supply, &space.vent] {
            let (inlet, _) = graph.endpoints(valve.line[0]);
            pins.pressure
                .insert(valve.valve, gas_end_pressure(&graph.node(inlet).kind));
        }
    }
    Ok(pins)
}

/// Every closed tank's gas space (M99, docs/DESIGN.md §99), ascending by tank;
/// empty on every plant without one.
fn gas_spaces(graph: &PlantGraph) -> Vec<(&TankState, &GasSpace)> {
    graph
        .node_ids()
        .filter_map(|id| match &graph.node(id).kind {
            NodeKind::Tank(tank) => Some((tank, tank.gas_space.as_deref()?)),
            _ => None,
        })
        .collect()
}

/// The pressure a gas valve's line reads at an end of it [Pa]: a tank's over its
/// liquid, a boundary's own. The pipes' losses are neglected, as a relief's are.
fn gas_end_pressure(kind: &NodeKind) -> f64 {
    match kind {
        NodeKind::Tank(tank) => tank.surface_pressure().value(),
        NodeKind::Source { pressure, .. } | NodeKind::Sink { pressure, .. } => pressure.value(),
        _ => P_ATM.value(),
    }
}

/// The most of the gas space one tick may vent [-]: a numerical bound, not
/// physics, a hundred ticks away from any valve a drum is built with. Of the
/// liquid's cuts the vapour takes, the same share.
const MOST_VENTED: f64 = 0.5;

/// What each closed tank's gas valves pass this tick [kg/s], on both pipes of
/// each (M99, docs/DESIGN.md §99): the ISA gas valve (`gas_valve_mass_flow`,
/// ISA-75.01) at the opening the loops left it, between pressures the tick starts
/// from, one way only.
///
/// Neither overshoots the pressure that drives it, however large the valve or the
/// tick: the supply lets in at most the gas that brings the tank up to it, and
/// the vent at most what brings the space down to the flare's.
fn gas_space_flows(graph: &PlantGraph, slate: &Slate, dt: Seconds) -> Vec<(EdgeId, f64)> {
    let mut flows = Vec::new();
    for (tank, space) in gas_spaces(graph) {
        let opening = |valve: &GasValve| match graph.node(valve.valve).kind {
            NodeKind::Valve { opening, .. } => opening,
            _ => 0.0,
        };
        let pressure = tank.surface_pressure().value();
        let volume = tank.gas_volume(slate).value();
        let molar_mass = |mixture: &Composition| mixture.mean_molar_mass(slate).value();
        // What `drive` [Pa] is worth of gas in the space [kg], ideal.
        let worth = |drive: f64, molar_mass: f64| {
            drive * volume * molar_mass / (R_GAS * tank.temperature.value())
        };

        let (source, _) = graph.endpoints(space.supply.line[0]);
        let source = &graph.node(source).kind;
        if let NodeKind::Source {
            pressure: main,
            temperature,
            composition,
        } = source
        {
            let through = molar_mass(composition);
            let passed = crate::off_gas::gas_valve_mass_flow(
                &space.supply,
                opening(&space.supply),
                (main.value(), pressure),
                through,
                temperature.value(),
                vapour_gamma(slate, composition),
            )
            .min(worth((main.value() - pressure).max(0.0), through) / dt.value());
            flows.extend(space.supply.line.map(|edge| (edge, passed)));
        }

        let (_, flare) = graph.endpoints(space.vent.line[1]);
        let flare = gas_end_pressure(&graph.node(flare).kind);
        let through = molar_mass(&space.mixture);
        let mut vented = crate::off_gas::gas_valve_mass_flow(
            &space.vent,
            opening(&space.vent),
            (pressure, flare),
            through,
            tank.temperature.value(),
            vapour_gamma(slate, &space.mixture),
        )
        .min(worth((pressure - flare).max(0.0), through) / dt.value());
        for (c, share) in space.mixture.fractions().iter().enumerate() {
            let held = if c == space.component {
                space.mass.value()
            } else {
                tank.mass.value() * tank.composition.fractions()[c]
            };
            if *share > 0.0 {
                vented = vented.min(MOST_VENTED * held / (share * dt.value()));
            }
        }
        flows.extend(space.vent.line.map(|edge| (edge, vented)));
    }
    flows
}

/// Where a line marches from, and the pressure it must arrive at where that
/// is not its store's own (`fixed_pressure`) — a loop's return stage [Pa].
#[derive(Debug, Clone, Copy)]
struct LineEnds {
    start: f64,
    store: Option<f64>,
}

/// The pressure stage `stage` of `column` solved at on its previous
/// separation [Pa] (M73.2, docs/DESIGN.md §78.1): on a column that declares
/// its trays, a stage's own; the column's declared pressure on any other, at
/// the condenser (stage 0), and before the column's first separation.
fn line_stage_pressure(
    graph: &PlantGraph,
    previous_states: &NodeStates,
    column: NodeId,
    stage: Option<u32>,
) -> Result<f64, SimError> {
    let NodeKind::Column {
        pressure, cascade, ..
    } = &graph.node(column).kind
    else {
        return Err(SimError::Numerical(format!(
            "internal: a draw line starts at '{}', which is no column",
            graph.node(column).name
        )));
    };
    Ok(stage
        .and_then(|stage| {
            previous_states
                .column_separation
                .get(&column)?
                .stage_pressure(stage)
        })
        .map_or(
            refinery_core::graph::running_column_pressure(*pressure, cascade.as_ref()).value(),
            |stage_pressure| stage_pressure.value(),
        ))
}

/// One draw or loop line marched from its column at `mass_flow` [kg/s]
/// (`march_draw_lines`), from `ends.start`.
#[allow(clippy::too_many_arguments)]
fn march_line(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    flash: LineFlash<'_>,
    column: NodeId,
    line: &[EdgeId],
    ends: LineEnds,
    mass_flow: f64,
) -> Result<LineMarch, SimError> {
    let mut marched = LineMarch {
        arrival: f64::NAN,
        store: (column, f64::NAN),
        pressure: Vec::with_capacity(line.len()),
        pump_two_phase: Vec::new(),
        emptied: false,
    };
    // Less each open hole the line runs past (M91.2, docs/DESIGN.md §88.2).
    let mut mass_flow = mass_flow;
    let mut here = ends.start;
    for (k, &eid) in line.iter().enumerate() {
        let (src, tgt) = graph.endpoints(eid);
        let pipe = graph.pipe(eid);
        let drop = if k == 0 {
            // The draw itself: its separation's composition and temperature.
            let (composition, temperature) =
                drawn_state(graph, previous_states, eid).ok_or_else(|| {
                    SimError::Numerical(format!(
                        "internal: pipe '{}' starts a draw line but carries no draw",
                        pipe.name
                    ))
                })?;
            let at = Pascal(here.max(RHO_EVAL_P_FLOOR));
            let (liquid, offer) = state_densities(slate, composition, temperature, at, flash)?;
            let rho = offer.map_or(liquid, |two_phase| two_phase.mixture.value());
            let k_pipe = pipe_resistance(
                pipe.friction_factor,
                pipe.length.value(),
                pipe.diameter.value(),
                rho,
            );
            QuadraticBranch::pipe(k_pipe, rho * G * pipe.elevation_change.value())
                .drop_at(mass_flow / rho)
        } else if let NodeKind::CheckValve { full_open, .. } = &graph.node(src).kind {
            check_valve_drop(
                graph,
                slate,
                previous_states,
                flash,
                eid,
                (here, mass_flow),
                full_open.value(),
            )?
        } else {
            let pressures = BTreeMap::from([(src, here), (tgt, here)]);
            let compiled = compile_edge_at(
                graph,
                eid,
                slate,
                previous_states,
                &pressures,
                flash,
                src,
                None,
            )?;
            let q = mass_flow / compiled.rho;
            if let Some(t) = compiled.pump_two_phase {
                marched.pump_two_phase.push((
                    src,
                    PumpTwoPhaseState {
                        void_fraction: t.void_fraction,
                        head_multiplier: t.head_multiplier,
                        pressure_rise: Pascal(-t.pump_branch.drop_at(q)),
                    },
                ));
            }
            compiled.branch.drop_at(q)
        };
        let mut next = here - drop;
        if !next.is_finite() {
            return Err(SimError::Numerical(format!(
                "the draw line of column '{}' marched to a non-finite pressure on pipe '{}'",
                graph.node(column).name,
                pipe.name
            )));
        }
        // An open hole at the node reached (M91.2, docs/DESIGN.md §88.2):
        // it leaks at the pressure the line stands at there, and the line
        // carries on with the rest. One that would take more than arrives
        // takes it all, its junction pinned where it passes exactly that —
        // bisected between its vent and the marched pressure — and the line
        // after it runs dry. A dormant hole changes nothing.
        let hole = graph.line_hole(tgt).filter(|&hole| {
            matches!(graph.pipe(hole).leak, LeakRole::Orifice { area } if area.value() > 0.0)
        });
        if let (Some(hole), true) = (hole, k + 1 < line.len()) {
            let vent_node = graph.endpoints(hole).1;
            let vent = fixed_pressure(graph.node(vent_node), slate).ok_or_else(|| {
                SimError::Numerical(format!(
                    "internal: the hole '{}' on the draw line of column '{}' vents to '{}', \
                     which pins no pressure",
                    graph.pipe(hole).name,
                    graph.node(column).name,
                    graph.node(vent_node).name
                ))
            })?;
            let leak_at = |at: f64| {
                line_hole_leak(
                    graph,
                    slate,
                    previous_states,
                    flash,
                    tgt,
                    hole,
                    (vent_node, vent),
                    at,
                )
            };
            let leak = leak_at(next)?;
            if leak > 0.0 && leak >= mass_flow {
                let (mut lo, mut hi) = (vent.min(next), next);
                for _ in 0..LINE_HOLE_BISECTIONS {
                    let mid = 0.5 * (lo + hi);
                    if leak_at(mid)? >= mass_flow {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                next = hi;
                mass_flow = 0.0;
                marched.emptied = true;
            } else if leak > 0.0 {
                mass_flow -= leak;
            }
        }
        if k + 1 < line.len() {
            marched.pressure.push((tgt, next));
            here = next;
            continue;
        }
        let store = match ends.store {
            Some(store) => store,
            None => fixed_pressure(graph.node(tgt), slate).ok_or_else(|| {
                SimError::Numerical(format!(
                    "internal: the draw line of column '{}' ends at '{}', which pins no pressure",
                    graph.node(column).name,
                    graph.node(tgt).name
                ))
            })?,
        };
        marched.arrival = next;
        marched.store = (tgt, store);
    }
    Ok(marched)
}

/// Bisection steps on a check valve's drive inside its band (M86.3): 2^-60
/// of the bracket, under an `f64`'s spacing at its root.
const CHECK_DRIVE_BISECTIONS: u32 = 60;

/// Doublings allowed to bracket a check valve's drive past full lift before
/// the march gives up (M86.3): `2^64` times the band is no line's drop.
const CHECK_DRIVE_DOUBLINGS: u32 = 64;

/// The pressure drop [Pa] across a check valve's outlet edge on a draw line,
/// the disc and the pipe it discharges through as the one branch the network
/// folds them into, when the line carries `mass_flow` [kg/s] forward from the
/// valve's inlet at `inlet` [Pa] (M86.3, docs/DESIGN.md §84.3).
///
/// The network reads the disc's lift off the forward drive across that
/// branch, `S = Δp − β` (M30, docs/DESIGN.md §33), and the branch's
/// resistance `α` off the lift. At a prescribed flow the drive is therefore
/// the root of `S = α(S)·Q²`. `α` falls as the disc lifts, from `+∞` shut, so
/// `α(S)·Q² − S` falls from `+∞` and its root is unique. Past full lift a
/// liquid's `α` stops moving, so the root is tried there first, `S =
/// α_full·Q²`, kept where a compile at it agrees; anywhere else (inside the
/// band, or a valve whose flashing reads its outlet's pressure) it is
/// bracketed and bisected.
///
/// At no flow the disc is shut and the edge holds its static head alone,
/// `β`. Nothing runs back through it: that is the check valve, which a line
/// without one only behaves as (§84.2).
fn check_valve_drop(
    graph: &PlantGraph,
    slate: &Slate,
    previous_states: &NodeStates,
    flash: LineFlash<'_>,
    eid: EdgeId,
    (inlet, mass_flow): (f64, f64),
    full_open: f64,
) -> Result<f64, SimError> {
    let (src, tgt) = graph.endpoints(eid);
    // The edge compiled with its outlet where drive `drive` [Pa] over static
    // head `beta` [Pa] puts it, so the disc reads that drive.
    let at_drive = |drive: f64, beta: f64| -> Result<CompiledEdge, SimError> {
        let pressures = BTreeMap::from([(src, inlet), (tgt, inlet - beta - drive)]);
        compile_edge_at(
            graph,
            eid,
            slate,
            previous_states,
            &pressures,
            flash,
            src,
            None,
        )
    };
    // The static head and the density are the inlet's, whatever the drive.
    let first = at_drive(0.0, 0.0)?;
    let beta = first.branch.beta;
    if mass_flow <= 0.0 {
        return Ok(beta);
    }
    let q = mass_flow / first.rho;
    let q2 = q * q;
    // `α(S)·Q² − S`: positive while the drive is short of what the flow needs.
    let excess = |drive: f64| -> Result<f64, SimError> {
        Ok(at_drive(drive, beta)?.branch.alpha * q2 - drive)
    };
    let full = at_drive(full_open, beta)?.branch.alpha;
    let past_band = full * q2;
    if past_band >= full_open && at_drive(past_band, beta)?.branch.alpha == full {
        return Ok(past_band + beta);
    }
    let mut high = full_open.max(past_band);
    let mut doublings = 0;
    while excess(high)? > 0.0 {
        doublings += 1;
        if doublings > CHECK_DRIVE_DOUBLINGS || !high.is_finite() {
            return Err(SimError::Numerical(format!(
                "check valve '{}' on a draw line found no drive that passes {mass_flow:e} kg/s",
                graph.node(src).name
            )));
        }
        high *= 2.0;
    }
    let mut low = 0.0;
    for _ in 0..CHECK_DRIVE_BISECTIONS {
        let mid = 0.5 * (low + high);
        if excess(mid)? > 0.0 {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(0.5 * (low + high) + beta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use refinery_core::components::Composition;
    use refinery_core::graph::{LeakRole, Node, Pipe, TankState};
    use refinery_core::stream::Stream;
    use refinery_core::units::{Kg, Meter, SquareMeter, WattPerKelvin, P_ATM, T_AMBIENT};

    /// The memory of `solve_holding_last_drops` (M98.2, docs/DESIGN.md §98), on
    /// a solve that refuses a running pump: tank -> pump -> outlet, 1 m² of
    /// tank, so ten grams stand at the limit. The first solve tries the plant as it is and
    /// holds the pump; the next, with the same in the tank, does not try again;
    /// one with something else in it does. A tank with more in it is never
    /// held, nor any refusal but the two of a solve that gave up. A held tank
    /// stands at its surface's pressure.
    #[test]
    fn a_held_tank_is_held_until_something_comes_in() {
        let slate = Slate::water_only();
        let plant = |mass: f64| {
            let mut graph = PlantGraph::new();
            let mut node = |kind| {
                graph.add_node(Node {
                    name: String::new(),
                    kind,
                    heat_input: Watt(0.0),
                })
            };
            let ids = [
                node(NodeKind::Tank(TankState {
                    area: SquareMeter(1.0),
                    height: Meter(5.0),
                    mass: Kg(mass),
                    temperature: T_AMBIENT,
                    composition: Composition::pure(1, 0),
                    ambient_ua: WattPerKelvin::ZERO,
                    blanket: Some(Pascal(3.5e5)),
                    gas_space: None,
                })),
                node(NodeKind::Pump {
                    h0: Meter(50.0),
                    a: 800.0,
                    on: true,
                    suction: None,
                    gas_locked: false,
                    gas_pocket: 0.0,
                    gas_fill_time: None,
                }),
                node(NodeKind::Junction),
            ];
            for ends in ids.windows(2) {
                let pipe = Pipe {
                    name: String::new(),
                    length: Meter(10.0),
                    diameter: Meter(0.1),
                    friction_factor: 0.02,
                    elevation_change: Meter(0.0),
                    leak: LeakRole::None,
                    ambient_ua: WattPerKelvin::ZERO,
                    stream: Stream::stagnant(1, T_AMBIENT, P_ATM),
                };
                graph.add_pipe(ends[0], ends[1], pipe);
            }
            graph
        };
        let gave_up = || SimError::SolverDiverged {
            iterations: 3,
            residual: 1.0,
            residual_history: Vec::new(),
        };
        let mut held = BTreeMap::new();
        let mut warm_start = BTreeMap::new();
        // The solves run on the plant as it is, then on a copy; and the answer.
        let mut solve = |mass: f64, refusal: &dyn Fn() -> SimError| {
            let (mut tried, mut copies) = (0, 0);
            let answer = solve_holding_last_drops(
                &plant(mass),
                &slate,
                &mut warm_start,
                &mut held,
                |graph, _| {
                    if matches!(graph.node(NodeId(1)).kind, NodeKind::Pump { .. }) {
                        tried += 1;
                        return Err(refusal());
                    }
                    copies += 1;
                    Ok(HydraulicSolution {
                        node_pressure: BTreeMap::from([(NodeId(0), Pascal(2.0e5))]),
                        ..empty_solution()
                    })
                },
            );
            let stands = answer.ok().map(|s| s.node_pressure[&NodeId(0)].value());
            (tried, copies, stands.map(f64::round))
        };
        let surface = Some(3.5e5);
        assert_eq!(solve(0.011, &gave_up), (1, 0, None));
        assert_eq!(solve(1e-6, &gave_up), (1, 1, surface));
        assert_eq!(solve(1e-6, &gave_up), (0, 1, surface));
        assert_eq!(solve(0.009, &gave_up), (1, 1, surface));
        assert_eq!(solve(1.0, &gave_up), (1, 0, None));
        let other = || SimError::Numerical(String::new());
        assert_eq!(solve(1e-6, &other), (1, 0, None));
        assert_eq!(warm_start[&NodeId(0)].round(), 3.5e5);
    }

    fn empty_solution() -> HydraulicSolution {
        let edges = EdgeResults {
            mass_flow: BTreeMap::new(),
            dissipation: BTreeMap::new(),
            throughput: 0.0,
            pump_suction: BTreeMap::new(),
            pump_two_phase: BTreeMap::new(),
            compressor_suction: BTreeMap::new(),
        };
        finalize(&PlantGraph::new(), &BTreeMap::new(), edges, 0, 0.0).unwrap()
    }
}
