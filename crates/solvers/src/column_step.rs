//! One tick of a column that holds liquid (M74, docs/DESIGN.md §79.2).
//!
//! The heat-balance cascade's stages, each holding the liquid its tray (or the
//! base, or the reflux drum) holds, stepped one tick from the state the last
//! tick left — implicit Euler on the compositions:
//!
//! ```text
//!   given      each stage's moles n_jc and the drum's (the state), the feed,
//!              the liquid off each tray from what it holds (explicit), the
//!              side draws and loops at their set flows, the level loops'
//!              distillate D and bottoms B (or reboiler duty Q), reflux R·D
//!   unknowns   T_j and V_j, every stage
//!   n'_jc − n_jc = dt·(in − out)_c        per component, the Thomas sweep with
//!                                         n'/dt on its diagonal, the drum a
//!                                         row above the top stage
//!   S_j = max(Σ_c K_jc·x'_jc − 1, −V_j/V_s)   every stage (x' unnormalised):
//!                                         it boils, or sends up no vapour
//!                                         with its liquid under its bubble
//!                                         point (M74.5)
//!   E_j = Σ in·h_in − Σ out·h_out − h_j·(H'_j − H_j)/dt − R_j (+ Q at the base)
//! ```
//!
//! A stage that stops boiling (M74.5, docs/DESIGN.md §79.9) is the same
//! stage with no vapour: its temperature is then its energy balance's alone,
//! the heat its liquid stores carrying it below its bubble point, and the
//! vapour coming up into it condenses in it. The complementarity is solved as
//! a min-function by semismooth Newton (Hintermüller, Ito & Kunisch, SIAM J.
//! Optim. 13 (2002) 865); a boiling stage's residual is the bubble point's
//! to the bit.
//!
//! The liquid each stage stores is carried at its own enthalpy: its moles and
//! its enthalpy at the end of the tick against the start's. On a column that
//! declares its steel (M74.6, docs/DESIGN.md §79.16) each stage's metal stores
//! heat too, `C_j·(T'_j − T_j)/dt` beside its liquid's, lumped at the stage's
//! temperature — what makes a stage holding nothing solvable, since with no
//! liquid and nothing flowing nothing else in its balance reads its
//! temperature.
//!
//! **A stage or the drum may hold nothing** (M74.6, §79.16): it reads the last
//! liquid it held as a label for its composition (no moles), its sweep row
//! holds none, a stage may end the tick holding exactly nothing, and an
//! empty drum keeps its temperature.
//!
//! Every liquid flow is set before the solve, in moles at the start-of-tick
//! compositions, so the only unknowns are the temperatures and the vapours.
//! The state the tick leaves and the products' component flows are both read
//! off the sweep's own amounts, so each component is conserved to round-off
//! whatever the Newton tolerance (the column's books: feed − products =
//! what it came to hold).

use std::borrow::Cow;

use refinery_core::components::{Composition, Slate};
use refinery_core::error::SimError;
use refinery_core::graph::{CascadeSpec, ColumnHoldup, HoldupState};
use refinery_core::traits::{HoldupReading, LevelLimit, SlopVessel, ThermoModel};
use refinery_core::units::{Kelvin, Kg, KgPerSec, Pascal, Watt};

use crate::bubble::bubble_temperature_unnormalized;
use crate::cascade::{mixture_of_dh_vap, CascadePlan, DrawLocation, Flows};
use crate::column_newton::solve_dense;
use crate::heat_balance::{equilibrium_vapour, liquid_enthalpy};
use crate::molar::MoleFractions;

/// The level loops' proportional gain [-]: a share of the loop's settled flow
/// per share of its normal holdup the level stands off it. **A GAME VALUE**
/// (M74.1.0's probe, `tools/steptime/prototypes/m74_1_0/`, finding 4): with
/// [`LEVEL_INTEGRAL_S`] it holds the drum and the base within about ±20 % of
/// their normal holdups on the screen's moderate key moves under scheme A.
pub(crate) const LEVEL_GAIN: f64 = 2.0;

/// The level loops' integral time [s]. **A GAME VALUE**, with [`LEVEL_GAIN`].
pub(crate) const LEVEL_INTEGRAL_S: f64 = 300.0;

/// The level under which a drum's reflux pump loses its suction, or a base's
/// reboiler tubes uncover, as a share of its working volume [-]: below it
/// each sends out in proportion to the level left (M74, docs/DESIGN.md §79.2,
/// the user's physical limits). **A GAME VALUE**: a low-level trip sits at
/// about a tenth of a vessel's working range (Kister 1990, §15.14: the
/// portion below the low-level alarm, 2 minutes of product, about a tenth of
/// the drum the table sizes).
pub(crate) const LOW_LEVEL: f64 = 0.1;

/// The most a level loop may ask of its stream, as a multiple of what the
/// column settled on at its first tick [-]: a reboiler's or a pump's maximum
/// (M74.3 follow-up, docs/DESIGN.md §79.6, the user's decisions). **A GAME
/// VALUE**, set so the screen's whole reflux key still lines out: the tray
/// plant settled at the key's top, a reflux of 15, takes 2.19 times the
/// reboiler's duty at its file's 4 (190.0 against 86.9 MW). A reboiler held
/// by command is not a loop's and is not capped.
pub(crate) const LOOP_CEILING: f64 = 2.5;

/// The most a stage temperature may move in one Newton step [K] — a damping
/// bound, not physics (`column_newton`'s value).
const MAX_TEMPERATURE_STEP_K: f64 = 25.0;

/// The vapour a stage's boiling-or-not residual reads its vapour against
/// [mol/s] (M74.5, docs/DESIGN.md §79.9) — a numerical scale, not physics:
/// about the holdup plant's feed in moles. Converged, a stage boils (its
/// bubble point met) or sends up under `tolerance × VAPOUR_SCALE_MOL_S` (5e-4
/// mol/s at the loosest tolerance); away from it, the scale only weighs the
/// two branches against each other for Newton.
const VAPOUR_SCALE_MOL_S: f64 = 500.0;

/// The liquid a tray holding none has its hydraulic slope read over [kg]
/// (M74.6, docs/DESIGN.md §79.16): an empty tray's relative step is zero.
const EMPTY_SLOPE_KG: f64 = 1.0;

/// Newton steps before a tick's step is refused.
/// 40 until M95.1 (docs/DESIGN.md §94): the cooling water back after a quarter
/// of an hour without, the feed stage takes 46 short ones on one tick.
const MAX_ITERATIONS: u32 = 80;

/// The most times a tick is solved again with a draw past its line's limit
/// scaled back to it (M86.5, docs/DESIGN.md §84.5). One lands within round-off
/// where the liquid barely moves in a tick. Where it moves a part in a thousand,
/// one leaves a billionth, past the sweep's slack, and a second lands (M100,
/// §100); the rest are room.
const LIMIT_CORRECTIONS: u32 = 4;
/// How near its line's limit a limited draw counts as at it [-].
const LIMIT_ROUND_OFF: f64 = 1e-12;

/// Step halvings before a Newton step is declared to have no descent.
const MAX_HALVINGS: u32 = 30;

/// The relative step on a tray's liquid its hydraulic slope is read over.
const SLOPE_DIFFERENCE: f64 = 1.0e-6;

/// Forward-difference steps of the Jacobian: absolute for a temperature [K],
/// relative for a vapour.
const TEMPERATURE_DIFFERENCE_K: f64 = 1.0e-4;
const VAPOUR_DIFFERENCE: f64 = 1.0e-7;

/// One column's tick, everything but the unknowns fixed.
pub(crate) struct ColumnStep<'a> {
    pub(crate) plan: &'a CascadePlan,
    pub(crate) spec: &'a CascadeSpec,
    pub(crate) holdup: &'a ColumnHoldup,
    pub(crate) state: &'a HoldupState,
    pub(crate) slate: &'a Slate,
    pub(crate) thermo: &'a dyn ThermoModel,
    /// The condenser's pressure [Pa]: the column's declared one.
    pub(crate) pressure: Pascal,
    /// Each stage's pressure [Pa], top first.
    pub(crate) stage_pressures: &'a [Pascal],
    /// The feed's mole fractions, its mass [kg/s] and molar [mol/s] rates and
    /// its molar enthalpy on the engine's datum [J/mol].
    pub(crate) feed: &'a MoleFractions,
    pub(crate) feed_mass: f64,
    pub(crate) feed_molar: f64,
    pub(crate) feed_enthalpy: f64,
    /// The scale an energy balance's residual is taken against [W].
    pub(crate) energy_scale: f64,
    /// The convergence tolerance every scaled residual must meet [-].
    pub(crate) tolerance: f64,
    /// The vapour the column's relief vents off its top before the
    /// condenser [mol/s] (M75.3, docs/DESIGN.md §80.5): zero without one or
    /// shut. What it takes past the top stage's vapour flashes off the
    /// drum's liquid.
    pub(crate) vent: f64,
    /// The oil's vapour its drum's off-gas takes this tick (M95.1,
    /// docs/DESIGN.md §94), set before the step: out of the drum beside the
    /// reflux and the distillate. `None` without one or shut.
    pub(crate) off_gas: Option<&'a crate::off_gas::DrumVapour>,
    /// The most each draw's line delivers [kg/s], by the plan's draw, or
    /// empty where no line is short (M86.2, docs/DESIGN.md §84.2): a draw
    /// runs at no more, and what it cannot take stays — on its tray, in the
    /// drum, in the base — so the level there rises.
    pub(crate) limits: &'a [Option<f64>],
}

/// Where a tick's Newton starts: each stage's temperature [K] and vapour
/// [mol/s] — a hint, the last tick's answer.
pub(crate) struct StepStart<'a> {
    pub(crate) temperatures: &'a [f64],
    pub(crate) vapour: &'a [f64],
}

/// What one tick came to.
pub(crate) struct Stepped {
    /// Each stage's temperature [K] and liquid, normalised mole fractions.
    pub(crate) temperatures: Vec<f64>,
    pub(crate) liquid: Vec<Vec<f64>>,
    /// Each stage's K-values.
    pub(crate) k: Vec<Vec<f64>>,
    /// The flows the tick ran at [mol/s].
    pub(crate) flows: Flows,
    /// The drum's liquid, normalised mole fractions, and its temperature
    /// [K]: its bubble point.
    pub(crate) drum_liquid: Vec<f64>,
    pub(crate) drum_temperature: Kelvin,
    /// Each draw's component flows [kg/s per component], in the plan's order:
    /// the distillate, the side draws, the bottoms.
    pub(crate) draw_masses: Vec<Vec<f64>>,
    /// A vessel past full's excess sent to slop, its component flows [kg/s
    /// per component]: the drum's before the base's, each only while past
    /// full (M74.6, docs/DESIGN.md §79.18).
    pub(crate) slop: Vec<(SlopVessel, Vec<f64>)>,
    /// The reboiler's duty [W] and the condenser's [W].
    pub(crate) reboiler_duty: f64,
    pub(crate) condenser_duty: f64,
    /// What the relief vented, its component flows [kg/s per component],
    /// and the heat it carried [W] (M75.3, docs/DESIGN.md §80.5): zero
    /// without a vent.
    pub(crate) vent_masses: Vec<f64>,
    pub(crate) vent_heat: f64,
    /// The side draws a tray short of liquid cut back, as plan indices, and
    /// the share of their set flow each ran at.
    pub(crate) cut_back: Vec<(usize, f64)>,
    /// The draws its lines ran short: the plan's draw, what it would have
    /// run at and what it ran at [kg/s] (M86.2, §84.2).
    pub(crate) short: Vec<(usize, f64, f64)>,
    /// The levels and limits the tick read, and which stream held the base.
    pub(crate) reading: HoldupReading,
    /// The state the tick leaves, but for the trays' vapour loads, which the
    /// caller reads off the trays (`trays::tray_vapour_loads`).
    pub(crate) state: HoldupState,
}

/// The liquid flows a tick runs at, set before its solve [mol/s].
struct SetFlows {
    /// The liquid off each tray at the start of the tick, from what it holds
    /// (down, drawn and into a loop); zero at the base.
    off: Vec<f64>,
    /// How fast that liquid answers what the tray holds [1/s]: `dL/dM` at the
    /// start of the tick, a tray's hydraulic lag's inverse.
    slope: Vec<f64>,
    /// Each stage's liquid molar enthalpy at the start of the tick [J/mol],
    /// and the drum's.
    enthalpy: Vec<f64>,
    drum_enthalpy: f64,
    /// Liquid drawn off each stage: the side draws, and the bottoms at the
    /// base.
    drawn: Vec<f64>,
    /// Each running loop's circulation.
    loops: Vec<f64>,
    /// What leaves the drum but the reflux: the distillate and, past full,
    /// the drum's excess.
    distillate: f64,
    reflux: f64,
    /// The shares of the distillate and of the base's draw that are a full
    /// vessel's excess, sent to slop, not product (M74.6, docs/DESIGN.md
    /// §79.18); zero while the vessel is not past full. The step runs on the
    /// whole; only the products are split.
    drum_slop: f64,
    base_slop: f64,
    /// The reboiler's duty [W].
    reboiler: f64,
    /// Each side draw's share of its set flow it ran at, where under one.
    cut_back: Vec<(usize, f64)>,
    /// The draws its lines ran short (`Stepped::short`).
    short: Vec<(usize, f64, f64)>,
    /// The levels and limits the tick started at, and which stream held the
    /// base.
    reading: HoldupReading,
    /// The base's level loop's integral this tick ran on — the state's, or
    /// on a tick the hold changed, the hand-over's.
    base_integral: f64,
    /// The bottoms [kg/s] and the reboiler's duty [W] the base's stream ran
    /// at before the physical limits — what a hand-over starts the other
    /// stream from, so a limit still in force is not applied twice.
    bottoms_before_limits: f64,
    reboiler_before_limits: f64,
    /// Each stage's start-of-tick mole fractions and the drum's — on a stage
    /// or drum holding nothing, the last liquid it held: a label, no moles.
    labels: Vec<Vec<f64>>,
    drum_label: Vec<f64>,
    /// Each stage's steel's heat capacity [J/K] (zero without the steel)
    /// and its start-of-tick temperature [K].
    steel: Vec<f64>,
    previous_temperature: Vec<f64>,
}

/// One evaluation of the residuals.
struct Evaluation {
    residual: Vec<f64>,
    /// Each stage's end-of-tick amounts, and the drum's [mol].
    amounts: Vec<Vec<f64>>,
    drum_amounts: Vec<f64>,
    /// The unnormalised mole fractions the sweep returned, stage and drum.
    x: Vec<Vec<f64>>,
    x_drum: Vec<f64>,
    liquid: Vec<Vec<f64>>,
    drum_liquid: Vec<f64>,
    k: Vec<Vec<f64>>,
    /// Each stage's cuts' latent heats at its temperature [J/mol].
    dh_vap: Vec<Vec<f64>>,
    flows: Flows,
    drum_temperature: Kelvin,
    condenser_duty: f64,
    /// What the vent took past the top stage's vapour, off the drum [mol/s],
    /// and the top vapour's molar enthalpy [J/mol] (M75.3, §80.5).
    flashed: f64,
    top_vapour_enthalpy: f64,
}

/// The two rows a stage's temperature alone decides, its cuts' K-values [-] and
/// latent heats [J/mol]: read again from another evaluation where that
/// temperature stands (`ColumnStep::residual_with`), else worked out.
struct StageRows<'a> {
    k: Cow<'a, [f64]>,
    dh_vap: Cow<'a, [f64]>,
}

/// An evaluation as far as its residual, all a Jacobian's column needs.
struct Residual<'a> {
    residual: Vec<f64>,
    x: Vec<Vec<f64>>,
    x_drum: Vec<f64>,
    liquid: Vec<Vec<f64>>,
    drum_liquid: Vec<f64>,
    rows: Vec<StageRows<'a>>,
    liquid_in: Vec<f64>,
    down: Vec<f64>,
    held_next: Vec<f64>,
    drum_held: f64,
    drum_next: f64,
    into: Vec<f64>,
    out: Vec<f64>,
    into_drum: f64,
    flashed: f64,
    drum_temperature: Kelvin,
    reflux_enthalpy: f64,
    top_vapour_enthalpy: f64,
}

impl ColumnStep<'_> {
    fn molar_masses(&self) -> Vec<f64> {
        (0..self.slate.len())
            .map(|c| self.slate.get(c).molar_mass.value())
            .collect()
    }

    /// A held liquid's moles of each component [mol].
    fn moles_of(&self, mass: Kg, composition: &Composition) -> Vec<f64> {
        composition
            .fractions()
            .iter()
            .zip(self.molar_masses())
            .map(|(w, m)| mass.value() * w / m)
            .collect()
    }

    /// Each stage's steel's heat capacity [J/K] (M74.6, docs/DESIGN.md
    /// §79.16): its mass (`trays::stage_steel`) times steel's; zero on a
    /// column that declares none.
    fn steel_capacity(&self) -> Result<Vec<f64>, SimError> {
        match self.holdup.steel {
            None => Ok(vec![0.0; self.plan.stages]),
            Some(steel) => {
                Ok(
                    crate::trays::stage_steel(self.spec, self.holdup.base_volume, steel)?
                        .iter()
                        .map(|mass| mass.value() * crate::trays::STEEL_CP)
                        .collect(),
                )
            }
        }
    }

    /// The tick: the liquid flows set, then Newton on the temperatures and
    /// vapours from `start`.
    pub(crate) fn step(&self, start: &StepStart<'_>) -> Result<Stepped, SimError> {
        let plan = self.plan;
        let n = plan.stages;
        let state = self.state;
        let shapes = state.stage_liquid.len() == n
            && state.stage_composition.len() == n
            && state.stage_temperature.len() == n
            && state.tray_vapour.len() == n - 1
            && state.tray_vapour_density.len() == n - 1
            && start.temperatures.len() == n
            && start.vapour.len() == n;
        if !shapes {
            return Err(SimError::Numerical(format!(
                "internal: a column's holdup state does not match its {n} stages \
                 (docs/DESIGN.md §79.2)."
            )));
        }
        let amounts: Vec<Vec<f64>> = (0..n)
            .map(|j| self.moles_of(state.stage_liquid[j], &state.stage_composition[j]))
            .collect();
        let drum = self.moles_of(state.drum_liquid, &state.drum_composition);
        let mut set = self.set_flows(&amounts, &drum)?;

        let mut u: Vec<f64> = start.temperatures.to_vec();
        u.extend_from_slice(start.vapour);
        let (mut u, mut evaluation) = self.converge(u, &amounts, &drum, &set)?;
        // A draw its line limits is set in moles at the start-of-tick liquid
        // and leaves at the end-of-tick liquid, so in mass it can end a hair
        // past the limit — 1.3e-7 of itself on the M86.5 plant's stopped
        // kerosene, past the sweep's 1e-9 (M86.5, docs/DESIGN.md §84.5). Each
        // such draw's molar rate is scaled to its limit at the liquid it left
        // at and the tick solved again from where it converged, until it lands
        // (`LIMIT_CORRECTIONS`); the liquid barely answers so small a change.
        // A tick with no line short solves once, as before.
        for _ in 0..LIMIT_CORRECTIONS {
            if !self.scale_to_limits(&evaluation, &mut set) {
                break;
            }
            (u, evaluation) = self.converge(u, &amounts, &drum, &set)?;
        }
        self.finish(&u, evaluation, &set)
    }

    /// Scale each draw its line limits to run, in mass at the liquid
    /// `evaluation` leaves it at, at that limit — its molar rate in `set`;
    /// `true` if any moved by more than round-off. A side draw its tray also
    /// cut back runs under its limit, at what the tray gives, and is left.
    fn scale_to_limits(&self, evaluation: &Evaluation, set: &mut SetFlows) -> bool {
        let mw = self.molar_masses();
        let mean = |x: &[f64]| x.iter().zip(&mw).map(|(x, m)| x * m).sum::<f64>();
        let bottoms = self.plan.locations.len() - 1;
        let mut moved = false;
        for &(i, _, limit) in &set.short {
            if set.cut_back.iter().any(|&(cut, _)| cut == i) {
                continue;
            }
            // The draw's product molar rate [mol/s] and the slop riding on it.
            let (rate, slop, x) = match self.plan.locations[i] {
                DrawLocation::Condenser => (
                    set.distillate - set.drum_slop,
                    set.drum_slop,
                    &evaluation.x_drum,
                ),
                DrawLocation::Stage(j) if i == bottoms => (
                    set.drawn[j] - set.base_slop,
                    set.base_slop,
                    &evaluation.x[j],
                ),
                DrawLocation::Stage(j) => (set.drawn[j], 0.0, &evaluation.x[j]),
            };
            let mass = rate * mean(x);
            if (mass - limit).abs() <= LIMIT_ROUND_OFF * limit {
                continue;
            }
            let scaled = rate * limit / mass + slop;
            match self.plan.locations[i] {
                DrawLocation::Condenser => set.distillate = scaled,
                DrawLocation::Stage(j) => set.drawn[j] = scaled,
            }
            moved = true;
        }
        moved
    }

    /// Newton on the temperatures and vapours from `u`, the flows `set`: the
    /// converged point and its evaluation.
    fn converge(
        &self,
        mut u: Vec<f64>,
        amounts: &[Vec<f64>],
        drum: &[f64],
        set: &SetFlows,
    ) -> Result<(Vec<f64>, Evaluation), SimError> {
        let n = self.plan.stages;
        let mut evaluation = self.evaluate(&u, amounts, drum, set)?;
        let mut iterations = 0;
        while norm(&evaluation.residual) > self.tolerance {
            if iterations == MAX_ITERATIONS {
                return Err(self.unconverged(&evaluation, iterations));
            }
            iterations += 1;
            let jacobian = self.jacobian(&u, &evaluation, amounts, drum, set)?;
            let negated: Vec<f64> = evaluation.residual.iter().map(|r| -r).collect();
            let Some(mut delta) = solve_dense(jacobian, negated) else {
                return Err(self.unconverged(&evaluation, iterations));
            };
            // Damped: no temperature by more than MAX_TEMPERATURE_STEP_K; a
            // vapour stepped through zero lands on it, the rest of the step
            // whole (M74.5: a stage may stop boiling — shrinking the whole
            // step short of zero instead, no vapour could reach it, and
            // Newton's path through a stage with none stalled where the
            // answer has every stage boiling, docs/DESIGN.md §79.9).
            let mut scale: f64 = 1.0;
            for d in &delta[..n] {
                if d.abs() > MAX_TEMPERATURE_STEP_K {
                    scale = scale.min(MAX_TEMPERATURE_STEP_K / d.abs());
                }
            }
            for d in &mut delta {
                *d *= scale;
            }
            // The step's length halved until the largest residual falls;
            // failing that — at a stage switching between boiling and not,
            // where the largest residual's kink can stop every length — until
            // the sum of squares does (the semismooth Newton merit; Qi & Sun,
            // Math. Program. 58 (1993) 353): only a tick that would be refused
            // takes the second search.
            let residual = &evaluation.residual;
            let accepted = self
                .line_search(&u, &delta, amounts, drum, set, residual, norm)
                .or_else(|| self.line_search(&u, &delta, amounts, drum, set, residual, squares));
            let Some((trial, next)) = accepted else {
                return Err(self.unconverged(&evaluation, iterations));
            };
            u = trial;
            evaluation = next;
        }
        Ok((u, evaluation))
    }

    /// The first length along `delta` (halved from the whole step) at which
    /// `merit` falls below its value at `residual`, each vapour projected onto
    /// zero or above, and that point's evaluation.
    #[allow(clippy::too_many_arguments)]
    fn line_search(
        &self,
        u: &[f64],
        delta: &[f64],
        amounts: &[Vec<f64>],
        drum: &[f64],
        set: &SetFlows,
        residual: &[f64],
        merit: fn(&[f64]) -> f64,
    ) -> Option<(Vec<f64>, Evaluation)> {
        let n = self.plan.stages;
        let current = merit(residual);
        let mut length = 1.0;
        for _ in 0..MAX_HALVINGS {
            let trial: Vec<f64> = u
                .iter()
                .zip(delta)
                .enumerate()
                .map(|(i, (a, d))| {
                    let moved = a + length * d;
                    if i >= n {
                        moved.max(0.0)
                    } else {
                        moved
                    }
                })
                .collect();
            if let Ok(next) = self.evaluate(&trial, amounts, drum, set) {
                if merit(&next.residual) < current {
                    return Some((trial, next));
                }
            }
            length *= 0.5;
        }
        None
    }

    /// The liquid off each tray from what it holds, the draws and loops off
    /// it, the level loops' distillate, bottoms and reboiler duty (§79.2
    /// steps 1–2), all from the start-of-tick state, in moles at its
    /// compositions.
    fn set_flows(&self, amounts: &[Vec<f64>], drum: &[f64]) -> Result<SetFlows, SimError> {
        let plan = self.plan;
        let n = plan.stages;
        let state = self.state;
        let mw = self.molar_masses();
        let fractions = |a: &[f64]| -> Result<Vec<f64>, SimError> {
            Ok(MoleFractions::from_amounts(a)?.fractions().to_vec())
        };
        // A stage or the drum holding nothing reads the last liquid it held:
        // a label, no moles (M74.6, docs/DESIGN.md §79.16).
        let labelled = |a: &[f64], held: &Composition| -> Result<Vec<f64>, SimError> {
            if a.iter().sum::<f64>() == 0.0 {
                Ok(MoleFractions::from_mass(held, self.slate)?
                    .fractions()
                    .to_vec())
            } else {
                fractions(a)
            }
        };
        let stage_x: Vec<Vec<f64>> = amounts
            .iter()
            .zip(&state.stage_composition)
            .map(|(a, held)| labelled(a, held))
            .collect::<Result<_, _>>()?;
        let drum_x = labelled(drum, &state.drum_composition)?;
        let mean = |x: &[f64]| x.iter().zip(&mw).map(|(x, m)| x * m).sum::<f64>();

        // On total reflux the side draws are shut (M74.6, docs/DESIGN.md
        // §79.17; Kister §12.8).
        let total_reflux = self.holdup.total_reflux;
        // A draw its line limits runs at no more (M86.2, §84.2).
        let mut short = Vec::new();
        let mut limited = |i: usize, wanted: f64| match self.limits.get(i).copied().flatten() {
            Some(limit) if wanted > limit => {
                short.push((i, wanted, limit));
                limit
            }
            _ => wanted,
        };
        // The side draws' and the loops' set mass flows on each tray [kg/s].
        let mut side = vec![0.0; n];
        let mut side_draw: Vec<Option<usize>> = vec![None; n];
        let last = plan.mass_ratios.len() - 1;
        for (i, location) in plan.locations.iter().enumerate() {
            if let DrawLocation::Stage(j) = location {
                if i != 0 && i != last && !total_reflux {
                    side[*j] = limited(i, plan.mass_ratios[i] * self.feed_mass);
                    side_draw[*j] = Some(i);
                }
            }
        }
        let mut looped = vec![0.0; n];
        for l in &plan.loops {
            looped[l.draw] += l.mass_flow;
        }

        let mut off_tray = vec![0.0; n];
        let mut slope = vec![0.0; n];
        let mut drawn = vec![0.0; n];
        let mut loop_share = vec![1.0; n];
        let mut cut_back = Vec::new();
        for j in 0..n - 1 {
            let section = crate::trays::section_for(self.spec, j as u32 + 1)?;
            let off = crate::trays::liquid_off_tray(
                self.slate,
                section,
                state.stage_liquid[j],
                &stage_x[j],
                state.stage_temperature[j],
                state.tray_vapour[j],
                state.tray_vapour_density[j],
            )?
            .value();
            // A tray short of its draws gives what it has: the side draw
            // first, then the loop, then nothing goes down.
            let side_mass = side[j].min(off);
            let loop_mass = looped[j].min(off - side_mass);
            if side[j] > 0.0 && side_mass < side[j] {
                if let Some(i) = side_draw[j] {
                    cut_back.push((i, side_mass / side[j]));
                }
            }
            if looped[j] > 0.0 {
                loop_share[j] = loop_mass / looped[j];
            }
            let molar = mean(&stage_x[j]);
            drawn[j] = side_mass / molar;
            off_tray[j] = off / molar;
            // The tray's hydraulic slope, by a forward difference on what it
            // holds — on a tray holding none, over EMPTY_SLOPE_KG.
            let more = if state.stage_liquid[j].value() > 0.0 {
                Kg(state.stage_liquid[j].value() * (1.0 + SLOPE_DIFFERENCE))
            } else {
                Kg(EMPTY_SLOPE_KG)
            };
            let off_more = crate::trays::liquid_off_tray(
                self.slate,
                section,
                more,
                &stage_x[j],
                state.stage_temperature[j],
                state.tray_vapour[j],
                state.tray_vapour_density[j],
            )?
            .value();
            slope[j] = (off_more - off) / (more.value() - state.stage_liquid[j].value());
        }
        let loops = plan
            .loops
            .iter()
            .map(|l| l.mass_flow * loop_share[l.draw] / mean(&stage_x[l.draw]))
            .collect();

        // The level loops (§79.2 step 2): each level its liquid over its
        // working volume, its departure from half full a share of its normal
        // holdup.
        let level = |mass: Kg, x: &[f64], t: Kelvin, volume: f64| {
            let density = crate::trays::hot_liquid_density(self.slate, x, t).value();
            mass.value() / (density * volume)
        };
        let drum_volume = self.holdup.drum_volume.value();
        let base_volume = self.holdup.base_volume.value();
        let drum_level = level(
            state.drum_liquid,
            &drum_x,
            state.drum_temperature,
            drum_volume,
        );
        let base_level = level(
            state.stage_liquid[n - 1],
            &stage_x[n - 1],
            state.stage_temperature[n - 1],
            base_volume,
        );
        let (drum_error, base_error) = (drum_level / 0.5 - 1.0, base_level / 0.5 - 1.0);
        // Each loop's output between shut and its ceiling (§79.6).
        let asked = |error: f64, integral: f64| 1.0 + LEVEL_GAIN * error + integral;
        let output = |error: f64, integral: f64| asked(error, integral).clamp(0.0, LOOP_CEILING);
        let drum_loop_at_max = asked(drum_error, state.drum_integral) >= LOOP_CEILING;
        let held = self.spec.reboiler_duty.is_some();
        // A hold changed since the last tick hands the base's level to the
        // other stream from where that stream stood (§79.2, the toggle): its
        // loop's integral set so its output is what it last ran at.
        let base_integral = if held == state.held {
            state.base_integral
        } else {
            let (now, settled) = if held {
                (state.last_bottoms.value(), state.settled_bottoms.value())
            } else {
                (state.last_reboiler.value(), state.settled_reboiler.value())
            };
            now / settled - 1.0 - LEVEL_GAIN * base_error
        };
        let base_loop_at_max = asked(base_error, base_integral) >= LOOP_CEILING;
        let dt = self.holdup.tick.value();
        let controlled = state.settled_distillate.value() * output(drum_error, state.drum_integral);
        let mut overflow = 0.0;
        let (mut bottoms_mass, mut reboiler) = match self.spec.reboiler_duty {
            // Scheme B: the reboiler held, the bottoms holds the base's level.
            Some(duty) => (
                state.settled_bottoms.value() * output(base_error, base_integral),
                duty.value(),
            ),
            // Scheme A: the reboiler holds the base's level, the bottoms at its
            // share of the feed.
            None => (
                plan.mass_ratios[last] * self.feed_mass,
                state.settled_reboiler.value() * output(base_error, base_integral),
            ),
        };
        // The physical limits (§79.2): a drum low enough that the reflux
        // pump loses its suction sends out only what that leaves, reflux and
        // distillate alike; a base low enough that the reboiler's tubes
        // uncover boils only in proportion; a drum or base past full sends
        // its excess out within the tick — to slop, not product (M74.6,
        // docs/DESIGN.md §79.18).
        let (bottoms_before_limits, reboiler_before_limits) = (bottoms_mass, reboiler);
        let mut drum_limit = LevelLimit::Normal;
        let mut base_limit = LevelLimit::Normal;
        let mut drum_out_share = 1.0;
        if drum_level < LOW_LEVEL {
            drum_out_share = (drum_level / LOW_LEVEL).max(0.0);
            drum_limit = LevelLimit::Dry;
        }
        if base_level < LOW_LEVEL {
            reboiler *= (base_level / LOW_LEVEL).max(0.0);
            // The bottoms pump loses its suction as the reboiler's tubes
            // uncover (M74.6, docs/DESIGN.md §79.16): a fixed bottoms would
            // otherwise draw an empty base.
            bottoms_mass *= (base_level / LOW_LEVEL).max(0.0);
            base_limit = LevelLimit::Dry;
        }
        // Its drain shut (M75.2, docs/DESIGN.md §80.3), a drum past full holds
        // its excess, backed up into the condenser's tubes — the share of
        // them flooded its volume over the condenser's liquid volume — and
        // only past the condenser flooded whole goes to slop. Before its
        // first tick sizes the condenser the drain drains, as when open.
        let drain_shut = self.holdup.slop_drain_shut;
        let condenser_volume = state
            .condenser_ua
            .filter(|_| drain_shut)
            .map(|ua| crate::heat_balance::condenser_liquid_volume(ua).value());
        let full = condenser_volume.map_or(1.0, |volume| 1.0 + volume / drum_volume);
        let mut condenser_flooded = 0.0;
        if drum_level > 1.0 {
            if let Some(volume) = condenser_volume {
                condenser_flooded = ((drum_level - 1.0) * drum_volume / volume).min(1.0);
                drum_limit = LevelLimit::BackedUp;
            }
            if drum_level > full {
                overflow = state.drum_liquid.value() * (1.0 - full / drum_level) / dt;
                drum_limit = LevelLimit::Full;
            }
        }
        let mut base_overflow = 0.0;
        if base_level > 1.0 {
            base_overflow = state.stage_liquid[n - 1].value() * (1.0 - 1.0 / base_level) / dt;
            bottoms_mass += base_overflow;
            base_limit = LevelLimit::Full;
        }
        // Its line's limit on the bottoms, before a base past full's excess
        // goes to slop: what the line cannot take stays in the base.
        let bottoms_product = bottoms_mass - base_overflow;
        let bottoms_mass = limited(last, bottoms_product) + base_overflow;
        drawn[n - 1] = bottoms_mass / mean(&stage_x[n - 1]);
        // On total reflux (§79.17) no distillate (a full drum's excess goes
        // to slop), and all the drum's level loop asks sent back as reflux:
        // `(R + 1)` times
        // its output, so the drum's outflow is the same either way and the
        // switch moves no level by itself.
        let (product_share, reflux_share) = if total_reflux {
            (0.0, self.spec.reflux_ratio + 1.0)
        } else {
            (1.0, self.spec.reflux_ratio)
        };
        // Its line's limit on the distillate: what it cannot take stays in
        // the drum, the reflux as the level loop set it.
        let product = limited(0, product_share * controlled * drum_out_share);
        let distillate = (product + overflow) / mean(&drum_x);
        let reflux = reflux_share * controlled * drum_out_share / mean(&drum_x);
        let enthalpy = (0..n)
            .map(|j| liquid_enthalpy(self.slate, &stage_x[j], state.stage_temperature[j]))
            .collect();
        let drum_enthalpy = liquid_enthalpy(self.slate, &drum_x, state.drum_temperature);
        Ok(SetFlows {
            off: off_tray,
            slope,
            enthalpy,
            drum_enthalpy,
            drawn,
            loops,
            distillate,
            reflux,
            drum_slop: overflow / mean(&drum_x),
            base_slop: base_overflow / mean(&stage_x[n - 1]),
            reboiler,
            cut_back,
            short,
            reading: HoldupReading {
                held,
                drum_level,
                base_level,
                drum_limit,
                base_limit,
                drum_loop_at_max,
                base_loop_at_max,
                total_reflux,
                drain_shut,
                condenser_flooded,
                // Read after the step (M75.1, `heat_balance`).
                condenser: None,
            },
            base_integral,
            bottoms_before_limits,
            reboiler_before_limits,
            labels: stage_x,
            drum_label: drum_x,
            steel: self.steel_capacity()?,
            previous_temperature: state.stage_temperature.iter().map(|t| t.value()).collect(),
        })
    }

    /// The residuals at `u` (the temperatures, then the vapours). An `Err` is
    /// an iterate outside the physical region: the line search treats it as a
    /// step too long.
    fn evaluate(
        &self,
        u: &[f64],
        amounts: &[Vec<f64>],
        drum: &[f64],
        set: &SetFlows,
    ) -> Result<Evaluation, SimError> {
        let n = self.plan.stages;
        let dt = self.holdup.tick.value();
        let at = self.residual_with(u, amounts, drum, set, 0.0, None)?;
        let amounts_next =
            at.x.iter()
                .zip(&at.held_next)
                .map(|(row, h)| row.iter().map(|v| v * h).collect())
                .collect();
        let drum_amounts = at.x_drum.iter().map(|v| v * at.drum_next).collect();
        // The condenser takes what the top vapour brings less what leaves the
        // drum and what its liquid comes to hold. The drum's flash leaves as
        // the top's vapour, its latent heat the condenser's to give (M75.3).
        let mut condenser_duty = at.into_drum * at.top_vapour_enthalpy
            - at.flashed * at.top_vapour_enthalpy
            - (set.reflux + set.distillate) * at.reflux_enthalpy
            - (at.drum_next * at.reflux_enthalpy - at.drum_held * set.drum_enthalpy) / dt;
        if let Some(off_gas) = self.off_gas {
            // The off-gas leaves a vapour: its heat is not the condenser's.
            condenser_duty -= off_gas.heat;
        }
        let (k, dh_vap) = at
            .rows
            .into_iter()
            .map(|rows| (rows.k.into_owned(), rows.dh_vap.into_owned()))
            .unzip();
        Ok(Evaluation {
            residual: at.residual,
            amounts: amounts_next,
            drum_amounts,
            x: at.x,
            x_drum: at.x_drum,
            liquid: at.liquid,
            drum_liquid: at.drum_liquid,
            k,
            dh_vap,
            flows: Flows {
                liquid_in: at.liquid_in,
                liquid_down: at.down,
                liquid_drawn: set.drawn.clone(),
                vapour: u[n..2 * n].to_vec(),
                reflux: set.reflux,
                circulation_in: at.into,
                circulation_out: at.out,
            },
            drum_temperature: at.drum_temperature,
            condenser_duty,
            flashed: at.flashed,
            top_vapour_enthalpy: at.top_vapour_enthalpy,
        })
    }

    /// [`Self::evaluate`] as far as its residual, a stage or the drum allowed to
    /// end the tick short by up to `slack` [mol], read as empty (M74.6,
    /// docs/DESIGN.md §79.16): the Jacobian's difference on an empty stage's
    /// vapour, at its bound, where any vapour empties it past nothing.
    ///
    /// `near`: an evaluation this one differs from in the one unknown named,
    /// whose K-values and latent heats are read again on every stage that
    /// unknown is not the temperature of — the same functions of the same state.
    #[allow(clippy::too_many_arguments)]
    fn residual_with<'e>(
        &self,
        u: &[f64],
        amounts: &[Vec<f64>],
        drum: &[f64],
        set: &SetFlows,
        slack: f64,
        near: Option<(&'e Evaluation, usize)>,
    ) -> Result<Residual<'e>, SimError> {
        let plan = self.plan;
        let slate = self.slate;
        let n = plan.stages;
        let nc = slate.len();
        let dt = self.holdup.tick.value();
        let outside = |what: &str| SimError::Numerical(format!("column step: {what}"));
        let temperatures = &u[..n];
        let vapour = &u[n..2 * n];
        if temperatures.iter().any(|t| !t.is_finite() || *t <= 0.0) {
            return Err(outside("a stage temperature left the physical region"));
        }
        if vapour.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return Err(outside("a vapour rate left the physical region"));
        }
        let (into, out) = plan.circulation(&set.loops);
        let feed_on = |j: usize| {
            if j == plan.feed_stage {
                self.feed_molar
            } else {
                0.0
            }
        };
        // Each stage's moles at the end of the tick, and the liquid off each
        // tray, top down: the start-of-tick flow plus its slope times what the
        // tray comes to hold more — backward Euler on the tray's hydraulics,
        // so the liquid answers this tick's vapour (§79.4: lagged a tick, the
        // vapour's answer to a liquid flow, which the stage energy balances
        // amplify up the column, made the column ring and diverge).
        let held: Vec<f64> = amounts.iter().map(|a| a.iter().sum()).collect();
        let mut liquid_in = vec![0.0; n];
        let mut down = vec![0.0; n];
        let mut held_next = Vec::with_capacity(n);
        liquid_in[0] = set.reflux;
        for j in 0..n {
            let from_below = if j + 1 < n { vapour[j + 1] } else { 0.0 };
            let arriving = liquid_in[j] + from_below + into[j] + feed_on(j);
            if j + 1 < n {
                let k = set.slope[j] * dt;
                let off = (set.off[j] + k * (arriving - vapour[j])) / (1.0 + k);
                // A tray whose liquid falls short of its draws within the tick
                // gives what it has (§79.2): the draws keep the flows the tick
                // set them at, out of what the tray holds, and nothing goes
                // down — so too a tray its vapour boils below its weir's
                // crest, where the slope's straight line would pass less than
                // none. The next tick cuts the draws back on what the tray
                // then holds (`set_flows`). Refused here, a tray a little
                // short within the tick stopped the column where the tray
                // plant runs (M74.4, docs/DESIGN.md §79.7).
                down[j] = (off - set.drawn[j] - out[j]).max(0.0);
                liquid_in[j + 1] = down[j];
            }
            held_next.push(held[j] + dt * (arriving - down[j] - set.drawn[j] - out[j] - vapour[j]));
        }
        let drum_held: f64 = drum.iter().sum();
        // The relief vents off the top vapour before the condenser (M75.3,
        // docs/DESIGN.md §80.5; Kister, *Distillation Operation*, §9.5). What
        // it asks past that vapour — the overhead's own as the pressure
        // falls, a pressure here and not a stock (§80.2) — flashes off the
        // drum's liquid at the drum's composition, so the books close. Shut,
        // both are zero and the drum's balance is as before, to the bit.
        let flashed = (self.vent - vapour[0]).max(0.0);
        let into_drum = vapour[0] - self.vent.min(vapour[0]);
        let mut drum_next = drum_held + dt * (into_drum - flashed - set.reflux - set.distillate);
        // A stage or the drum may end the tick holding exactly nothing
        // (M74.6); below it, by more than `slack`, it ran out.
        if let Some(j) = held_next.iter().position(|h| h.is_nan() || *h < -slack) {
            let which = if j == n - 1 {
                format!("stage {} (the base)", j + 1)
            } else {
                format!("stage {}", j + 1)
            };
            return Err(outside(&format!("{which} ran out of liquid")));
        }
        if let Some(off_gas) = self.off_gas {
            drum_next -= dt * off_gas.total;
        }
        if drum_next.is_nan() || drum_next < -slack {
            return Err(outside("the reflux drum ran out of liquid"));
        }
        for h in &mut held_next {
            *h = h.max(0.0);
        }
        drum_next = drum_next.max(0.0);

        let mut rows: Vec<StageRows<'e>> = Vec::with_capacity(n);
        for (j, t) in temperatures.iter().enumerate() {
            if let Some((other, moved)) = near {
                if moved != j {
                    rows.push(StageRows {
                        k: Cow::Borrowed(&other.k[j]),
                        dh_vap: Cow::Borrowed(&other.dh_vap[j]),
                    });
                    continue;
                }
            }
            let mut k = Vec::with_capacity(nc);
            self.thermo
                .k_values(slate, Kelvin(*t), self.stage_pressures[j], &mut k)?;
            if k.iter().any(|value| !value.is_finite() || *value <= 0.0) {
                return Err(outside("a K-value left the physical region"));
            }
            let dh_vap: Vec<f64> = (0..nc)
                .map(|c| Ok(self.thermo.dh_vap(slate, c, Kelvin(*t))?.value()))
                .collect::<Result<_, SimError>>()?;
            rows.push(StageRows {
                k: Cow::Owned(k),
                dh_vap: Cow::Owned(dh_vap),
            });
        }

        // Each component down the column, the drum a row above the top stage
        // (row 0), each row's end-of-tick moles over dt on its diagonal: the
        // tridiagonal solve (Thomas), every component's at once, row by row.
        let entering =
            |j: usize, c: usize| amounts[j][c] / dt + feed_on(j) * self.feed.fractions()[c];
        // An empty row's own (M74.6): it holds nothing with nothing coming or
        // going (an empty stage, an empty drum), so it holds no moles.
        let pivot_of = |lower: f64, diagonal: f64, upper: f64, rhs: f64| {
            if diagonal == 0.0 && lower == 0.0 && upper == 0.0 && rhs == 0.0 {
                1.0
            } else {
                diagonal
            }
        };
        let mut x = vec![vec![0.0; nc]; n];
        let mut x_drum = vec![0.0; nc];
        // Each row's upper coefficient over its pivot, row 0 the drum's; the
        // right-hand side goes straight into `x_drum` and `x`.
        let mut over = vec![0.0; (n + 1) * nc];
        let mut singular = false;
        {
            let diagonal = drum_next / dt + set.reflux + set.distillate + flashed;
            for c in 0..nc {
                let upper = -into_drum * rows[0].k[c];
                let mut rhs = drum[c] / dt;
                if let Some(off_gas) = self.off_gas {
                    rhs -= off_gas.moles[c];
                }
                let pivot = pivot_of(0.0, diagonal, upper, rhs);
                singular |= pivot == 0.0;
                over[c] = upper / pivot;
                x_drum[c] = rhs / pivot;
            }
        }
        for j in 0..n {
            let lower = -liquid_in[j];
            let held_and_leaving = held_next[j] / dt + down[j] + set.drawn[j] + out[j];
            let (solved, unsolved) = x.split_at_mut(j);
            let previous: &[f64] = solved.last().map_or(&x_drum, Vec::as_slice);
            let (before, here) = over.split_at_mut((j + 1) * nc);
            let before = &before[j * nc..];
            let row = &mut unsolved[0];
            for c in 0..nc {
                let diagonal = held_and_leaving + vapour[j] * rows[j].k[c];
                let upper = if j + 1 < n {
                    -(vapour[j + 1] * rows[j + 1].k[c] + into[j])
                } else {
                    0.0
                };
                let rhs = entering(j, c);
                let pivot = pivot_of(lower, diagonal, upper, rhs) - lower * before[c];
                singular |= pivot == 0.0;
                here[c] = upper / pivot;
                row[c] = (rhs - lower * previous[c]) / pivot;
            }
        }
        if singular {
            return Err(outside("a component's sweep is singular"));
        }
        for j in (0..n).rev() {
            let (upto, below) = x.split_at_mut(j);
            let row: &mut [f64] = upto.last_mut().map_or(&mut x_drum, Vec::as_mut_slice);
            for (c, value) in row.iter_mut().enumerate() {
                *value -= over[j * nc + c] * below[0][c];
            }
        }
        if x.iter()
            .flatten()
            .chain(&x_drum)
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return Err(outside("a mole fraction left the physical region"));
        }

        // Each stage boils (Σ K·x' = 1, V ≥ 0) or does not (V = 0, Σ K·x' ≤ 1):
        // the complementarity as a min-function, signed so a boiling stage's
        // residual is its bubble point's (M74.5, docs/DESIGN.md §79.9).
        let mut residual = Vec::with_capacity(2 * n);
        for ((row, stage), v) in x.iter().zip(&rows).zip(vapour) {
            let bubble = row
                .iter()
                .zip(stage.k.iter())
                .map(|(x, k)| x * k)
                .sum::<f64>()
                - 1.0;
            residual.push(bubble.max(-v / VAPOUR_SCALE_MOL_S));
        }
        let normalise = |row: &[f64]| -> Result<Vec<f64>, SimError> {
            Ok(MoleFractions::from_amounts(row)?.into_fractions())
        };
        // A row holding nothing reads its label (M74.6).
        let empty = |row: &[f64]| row.iter().sum::<f64>() == 0.0;
        let liquid: Vec<Vec<f64>> = x
            .iter()
            .zip(&set.labels)
            .map(|(r, label)| {
                if empty(r) {
                    Ok(label.clone())
                } else {
                    normalise(r)
                }
            })
            .collect::<Result<_, _>>()?;
        let drum_liquid = if empty(&x_drum) {
            set.drum_label.clone()
        } else {
            normalise(&x_drum)?
        };
        let mut h = Vec::with_capacity(n);
        let mut big_h = Vec::with_capacity(n);
        for j in 0..n {
            let t = Kelvin(temperatures[j]);
            let y = equilibrium_vapour(&liquid[j], &rows[j].k)?;
            h.push(liquid_enthalpy(slate, &liquid[j], t));
            big_h.push(liquid_enthalpy(slate, &y, t) + mixture_of_dh_vap(&y, &rows[j].dh_vap)?);
        }
        // An empty drum keeps its temperature (M74.6).
        let drum_temperature = if empty(&x_drum) {
            self.state.drum_temperature
        } else {
            bubble_temperature_unnormalized(
                slate,
                self.thermo,
                &drum_liquid,
                self.pressure,
                "the reflux drum",
            )?
        };
        let reflux_enthalpy = liquid_enthalpy(slate, &drum_liquid, drum_temperature);
        let returns = plan.loop_returns(slate, &liquid, temperatures, &set.loops);
        let removed = plan.removed_heat(&h, &set.loops, &returns);
        for j in 0..n {
            let above = if j == 0 { reflux_enthalpy } else { h[j - 1] };
            let from_below = if j + 1 < n {
                vapour[j + 1] * big_h[j + 1]
            } else {
                0.0
            };
            let duty = if j == n - 1 { set.reboiler } else { 0.0 };
            // The heat the stage's liquid comes to hold: its moles and its
            // enthalpy at the end of the tick against the start's.
            let mut stored = (held_next[j] * h[j] - held[j] * set.enthalpy[j]) / dt;
            // And its steel's, at the stage's temperature (M74.6,
            // docs/DESIGN.md §79.16): sensible heat, C·dT.
            if set.steel[j] > 0.0 {
                stored += set.steel[j] * (temperatures[j] - set.previous_temperature[j]) / dt;
            }
            let imbalance =
                liquid_in[j] * above + from_below + feed_on(j) * self.feed_enthalpy + duty
                    - (down[j] + set.drawn[j]) * h[j]
                    - vapour[j] * big_h[j]
                    - removed[j]
                    - stored;
            residual.push(imbalance / self.energy_scale);
        }
        if residual.iter().any(|r| !r.is_finite()) {
            return Err(outside("a residual is not finite"));
        }
        Ok(Residual {
            residual,
            x,
            x_drum,
            liquid,
            drum_liquid,
            rows,
            liquid_in,
            down,
            held_next,
            drum_held,
            drum_next,
            into,
            out,
            into_drum,
            flashed,
            drum_temperature,
            reflux_enthalpy,
            top_vapour_enthalpy: big_h[0],
        })
    }

    fn jacobian(
        &self,
        u: &[f64],
        base: &Evaluation,
        amounts: &[Vec<f64>],
        drum: &[f64],
        set: &SetFlows,
    ) -> Result<Vec<Vec<f64>>, SimError> {
        let n = self.plan.stages;
        let m = u.len();
        let mut columns = Vec::with_capacity(m);
        for i in 0..m {
            let step = if i < n {
                TEMPERATURE_DIFFERENCE_K
            } else {
                VAPOUR_DIFFERENCE * u[i].abs().max(1.0)
            };
            let mut moved = u.to_vec();
            moved[i] += step;
            // An empty stage's vapour at its bound, where any vapour empties
            // it past nothing: the difference allowed a shortfall of twice
            // itself, read as empty (M74.6, docs/DESIGN.md §79.16).
            let dt = self.holdup.tick.value();
            let evaluation = self
                .residual_with(&moved, amounts, drum, set, 0.0, Some((base, i)))
                .or_else(|_| {
                    let slack = 2.0 * step * dt;
                    self.residual_with(&moved, amounts, drum, set, slack, Some((base, i)))
                })?;
            columns.push(
                evaluation
                    .residual
                    .iter()
                    .zip(&base.residual)
                    .map(|(a, b)| (a - b) / step)
                    .collect::<Vec<f64>>(),
            );
        }
        Ok((0..m)
            .map(|row| (0..m).map(|col| columns[col][row]).collect())
            .collect())
    }

    /// A tick whose Newton did not converge: refused, naming what was
    /// unmet — a stage whose vapour its balance would put at zero names the
    /// stage and its shortfall [W] (§79.2).
    fn unconverged(&self, evaluation: &Evaluation, iterations: u32) -> SimError {
        let n = self.plan.stages;
        let worst = evaluation
            .residual
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(i, r)| (i, *r));
        let what = match worst {
            Some((i, r)) if i >= n => format!(
                "stage {}'s energy balance short by {:.3} MW",
                i - n + 1,
                r * self.energy_scale / 1.0e6
            ),
            Some((i, r)) => format!("stage {}'s bubble point off by {r:.3e}", i + 1),
            None => "nothing".to_string(),
        };
        let thinnest = evaluation
            .flows
            .vapour
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map(|(j, v)| format!(" (the least vapour: stage {}, {v:.3} mol/s)", j + 1))
            .unwrap_or_default();
        SimError::Numerical(format!(
            "column step: the tick did not converge after {iterations} Newton steps — \
             {what}{thinnest} (docs/DESIGN.md §79.2)."
        ))
    }

    /// The tick's answer from its converged evaluation: the state it leaves
    /// and the products, both off the sweep's amounts.
    fn finish(
        &self,
        u: &[f64],
        evaluation: Evaluation,
        set: &SetFlows,
    ) -> Result<Stepped, SimError> {
        let plan = self.plan;
        let n = plan.stages;
        let dt = self.holdup.tick.value();
        let mw = self.molar_masses();
        let to_mass =
            |moles: &[f64]| -> Vec<f64> { moles.iter().zip(&mw).map(|(m, w)| m * w).collect() };
        // A stage or drum holding nothing keeps its label (M74.6).
        let held_mass =
            |moles: &[f64], label: &Composition| -> Result<(Kg, Composition), SimError> {
                let masses = to_mass(moles);
                let total: f64 = masses.iter().sum();
                if total == 0.0 {
                    return Ok((Kg(0.0), label.clone()));
                }
                Ok((Kg(total), Composition::from_weights(&masses)?))
            };
        let mut stage_liquid = Vec::with_capacity(n);
        let mut stage_composition = Vec::with_capacity(n);
        for (a, label) in evaluation.amounts.iter().zip(&self.state.stage_composition) {
            let (mass, composition) = held_mass(a, label)?;
            stage_liquid.push(mass);
            stage_composition.push(composition);
        }
        let (drum_liquid, drum_composition) =
            held_mass(&evaluation.drum_amounts, &self.state.drum_composition)?;

        // Each draw's component flows, off the sweep's own unnormalised
        // fractions (the flow times x' is what the sweep took out).
        let flows_of = |rate: f64, x: &[f64]| -> Vec<f64> {
            x.iter().zip(&mw).map(|(x, m)| rate * x * m).collect()
        };
        // A vessel past full's excess is split off its product to slop
        // (M74.6, docs/DESIGN.md §79.18): the step ran on the whole.
        let bottoms = plan.locations.len() - 1;
        let mut draw_masses = Vec::with_capacity(plan.locations.len());
        for (i, location) in plan.locations.iter().enumerate() {
            draw_masses.push(match location {
                DrawLocation::Condenser => {
                    flows_of(set.distillate - set.drum_slop, &evaluation.x_drum)
                }
                DrawLocation::Stage(j) if i == bottoms => {
                    flows_of(set.drawn[*j] - set.base_slop, &evaluation.x[*j])
                }
                DrawLocation::Stage(j) => flows_of(set.drawn[*j], &evaluation.x[*j]),
            });
        }
        // The relief's vent (M75.3, §80.5): the top vapour the sweep took off
        // before the drum, and what it flashed off the drum.
        let vented = self.vent - evaluation.flashed;
        let vent_masses: Vec<f64> = (0..mw.len())
            .map(|c| {
                (vented * evaluation.k[0][c] * evaluation.x[0][c]
                    + evaluation.flashed * evaluation.x_drum[c])
                    * mw[c]
            })
            .collect();
        let vent_heat = self.vent * evaluation.top_vapour_enthalpy;
        let mut slop = Vec::new();
        if set.drum_slop > 0.0 {
            slop.push((
                SlopVessel::Drum,
                flows_of(set.drum_slop, &evaluation.x_drum),
            ));
        }
        if set.base_slop > 0.0 {
            slop.push((
                SlopVessel::Base,
                flows_of(set.base_slop, &evaluation.x[n - 1]),
            ));
        }

        // The level loops' integrals, each held while its stream is pinned at
        // zero and the level would push it lower, or at its ceiling and the
        // level would push it higher, or while its level is past a limit (no
        // wind-up).
        let state = self.state;
        let reading = set.reading;
        let integrate = |integral: f64, level: f64, limit: LevelLimit| {
            let error = level / 0.5 - 1.0;
            let asked = 1.0 + LEVEL_GAIN * error + integral;
            let pinned = (asked <= 0.0 && error < 0.0) || (asked >= LOOP_CEILING && error > 0.0);
            if pinned || limit != LevelLimit::Normal {
                integral
            } else {
                integral + dt * LEVEL_GAIN / LEVEL_INTEGRAL_S * error
            }
        };
        let next = HoldupState {
            stage_liquid,
            stage_composition,
            drum_liquid,
            drum_composition,
            stage_temperature: u[..n].iter().copied().map(Kelvin).collect(),
            drum_temperature: evaluation.drum_temperature,
            tray_vapour: Vec::new(),
            tray_vapour_density: Vec::new(),
            tray_drops: Vec::new(),
            settled_distillate: state.settled_distillate,
            settled_bottoms: state.settled_bottoms,
            settled_reboiler: state.settled_reboiler,
            drum_integral: integrate(state.drum_integral, reading.drum_level, reading.drum_limit),
            base_integral: integrate(set.base_integral, reading.base_level, reading.base_limit),
            held: reading.held,
            last_bottoms: KgPerSec(set.bottoms_before_limits),
            last_reboiler: Watt(set.reboiler_before_limits),
            // Moved after the step, by the condenser (M75.1,
            // `heat_balance::next_column_pressure`).
            column_pressure: state.column_pressure,
            condenser_ua: state.condenser_ua,
            drum_pressure: state.drum_pressure,
            overhead_resistance: state.overhead_resistance,
            pressure_slope: state.pressure_slope,
            // Moved with the pressure (M94, `heat_balance::OverheadGas`).
            make_up_gas: state.make_up_gas,
            // Moved with it too (M95.1, `off_gas::next_off_gas`).
            off_gas: state.off_gas.clone(),
        };
        Ok(Stepped {
            temperatures: u[..n].to_vec(),
            liquid: evaluation.liquid,
            k: evaluation.k,
            flows: evaluation.flows,
            drum_liquid: evaluation.drum_liquid,
            drum_temperature: evaluation.drum_temperature,
            draw_masses,
            slop,
            reboiler_duty: set.reboiler,
            condenser_duty: evaluation.condenser_duty,
            vent_masses,
            vent_heat,
            cut_back: set.cut_back.clone(),
            short: set.short.clone(),
            reading,
            state: next,
        })
    }
}

/// The largest absolute residual.
fn norm(residual: &[f64]) -> f64 {
    residual.iter().fold(0.0, |m, r| m.max(r.abs()))
}

/// The residuals' sum of squares.
fn squares(residual: &[f64]) -> f64 {
    residual.iter().map(|r| r * r).sum()
}
