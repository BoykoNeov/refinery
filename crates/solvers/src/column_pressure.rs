//! A column's top pressure each tick (M89.0, docs/DESIGN.md §86): the
//! implementations of `[fidelity] column_pressure`, the
//! [`ColumnPressureModel`] seam. Each searches the column's steps at trial
//! top pressures ([`PressureTrials`]) for the tick's.
//!
//! - [`HeldPressure`] (`"held"`): the column pinned at its set pressure,
//!   one step, whatever its condenser can do.
//! - [`CondenserLimitPressure`] (`"limit"`, M75.1, docs/DESIGN.md §80.2):
//!   the flooded condenser holding the set pressure while it condenses what
//!   arrives; past it the pressure rising, backward Euler on the overhead's
//!   balance, solved by regula falsi (Illinois) on a bracket grown from
//!   where the pressure stands. Moved here from `heat_balance` unchanged.
//! - [`ControlledPressure`] (`"controlled"`, M89.1, docs/DESIGN.md §86.1):
//!   the same search with the condenser's free share the output of the
//!   column's pressure loop, the pressure free to fall below the set to the
//!   floor where the condensate's bubble point meets the coolant.

use refinery_core::error::SimError;
use refinery_core::traits::{
    ColumnPressureLevel, ColumnPressureModel, PressureBalance, PressureTrials,
};
use refinery_core::units::Pascal;

/// `"held"`: the column stands at its set pressure every tick, its
/// condenser's capacity read for its faceplate only (M89.0, docs/DESIGN.md
/// §86).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeldPressure;

impl ColumnPressureModel for HeldPressure {
    fn level(&self) -> ColumnPressureLevel {
        ColumnPressureLevel::Held
    }

    fn top_pressure(&self, trials: &mut dyn PressureTrials) -> Result<Pascal, SimError> {
        let set = trials.set_pressure();
        trials.trial(set)?;
        Ok(set)
    }
}

/// `"limit"`: the condenser a limit (M75.1–M75.4, docs/DESIGN.md §80.2,
/// §80.7). The tick's top pressure `P` solves
///
/// `r(P) = V·λ/(R·T·dt)·(P − P₀) − (Q(P) − C(P)) = 0`
///
/// on `[set, upper]`, `r` rising with `P`. The first trial at last tick's
/// pressure (clamped to the bracket): at the set pressure with the condenser
/// coping (`r ≥ 0`) that is the answer — the flooded condenser holding it,
/// one step, as on every column without the limit. Else the bracket grows
/// from there toward the end the residual points at, never a whole step at
/// the far end, and regula falsi narrows it.
#[derive(Debug, Clone, Copy, Default)]
pub struct CondenserLimitPressure;

impl ColumnPressureModel for CondenserLimitPressure {
    fn level(&self) -> ColumnPressureLevel {
        ColumnPressureLevel::Limit
    }

    fn top_pressure(&self, trials: &mut dyn PressureTrials) -> Result<Pascal, SimError> {
        let set = trials.set_pressure().value();
        // At the set pressure, the condenser condensing what arrives: its
        // control floods the tubes it does not need.
        search(trials, set, |residual, _store, start| {
            (residual >= 0.0 && start <= set) || residual == 0.0
        })
    }
}

/// `"controlled"` (M89.1, docs/DESIGN.md §86.1): the condenser's free share
/// the output of the column's pressure loop, read at the top of the tick and
/// held through the search, so the same balance as `"limit"` is solved with
/// no flooded condenser to hold the set for free — the pressure may fall
/// below it as well as rise. The search's lower end is the floor where the
/// condensate's bubble point meets the coolant (the condenser condenses
/// nothing there, so the root lies above it); a first trial within the
/// pressure's tolerance of its root is the answer, one step, so a column at
/// rest under its loop costs what it did before. A column whose loop is not
/// declared runs exactly as `"limit"` runs it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ControlledPressure;

impl ColumnPressureModel for ControlledPressure {
    fn level(&self) -> ColumnPressureLevel {
        ColumnPressureLevel::Controlled
    }

    fn top_pressure(&self, trials: &mut dyn PressureTrials) -> Result<Pascal, SimError> {
        if trials.declared() < ColumnPressureLevel::Controlled {
            return CondenserLimitPressure.top_pressure(trials);
        }
        let floor = trials.floor()?.value().min(trials.upper().value());
        // The residual's slope is at least the store's, so a residual within
        // the store's worth of one tolerance is within the tolerance of its
        // root.
        search(trials, floor, |residual, store, _start| {
            residual == 0.0 || residual.abs() <= store * PRESSURE_TOLERANCE
        })
    }
}

/// The search both condensing levels share (M75.1, docs/DESIGN.md §80.2;
/// M89.1, §86.1) on `[lower, upper]`: the first trial at last tick's
/// pressure clamped to the bracket, the answer where `accept(residual
/// [W], store [W/Pa], start [Pa])` holds; else the bracket grown from there
/// toward the end the residual points at, and regula falsi to settle it.
/// Returns the pressure [Pa] of the trial it settled on.
fn search(
    trials: &mut dyn PressureTrials,
    lower: f64,
    accept: impl Fn(f64, f64, f64) -> bool,
) -> Result<Pascal, SimError> {
    let upper = trials.upper().value();
    let tick = trials.tick().value();
    let start = trials.previous().value().clamp(lower, upper);
    let first = match trials.trial(Pascal(start)) {
        Ok(first) => first,
        Err(failed) if trials.refused_too_low() => {
            return raised(trials, start, upper, failed).map(Pascal)
        }
        Err(failed) => return Err(failed),
    };
    let residual = first.residual.value();
    if accept(residual, first.store.value(), start) {
        return Ok(Pascal(start));
    }
    // The bracket grown from where the pressure stands, never a whole
    // step at its far end: the root lies within `|r|/store` of the start
    // (the residual's slope is at least the store's — the duty falls and
    // the capacity rises with `P`), capped at about the most a tick
    // moves, doubled until it brackets, clamped to [lower, upper]. A step
    // tried at the far end of a pressure at its peak (2.39 bar to the set
    // 1.8 in one tick) flashed the column and refused the tick
    // (docs/DESIGN.md §80.2).
    let rising = residual < 0.0;
    let (end, toward) = if rising { (upper, 1.0) } else { (lower, -1.0) };
    // Where the column measured its balance's slope last tick (M90.3,
    // docs/DESIGN.md §87.3), the step sized on it when it is the steeper:
    // with an overhead drop the balance runs some hundred times the store's
    // slope, and a step on the store lands thousands of pascals past the
    // root, where the column's step may not converge.
    let slope = match trials.slope_hint() {
        Some(hint) => first.store.value().max(hint.value()),
        None => first.store.value(),
    };
    let mut distance = (residual.abs() / slope)
        .min(BRACKET_RATE_PA_PER_S * tick)
        .max(PRESSURE_TOLERANCE);
    let mut near = (start, first);
    let mut retreats = 0;
    loop {
        let pressure = if rising {
            (start + toward * distance).min(end)
        } else {
            (start + toward * distance).max(end)
        };
        // A trial whose step does not converge is a search point, not
        // the tick's answer: the bracket retreats halfway back to the
        // last trial that converged (docs/DESIGN.md §80.7) — a column
        // whose stage is near to stopping boiling can stall Newton at one
        // pressure and settle a few hundred pascals nearer. Refused only
        // when the retreat reaches that trial, or after
        // `MAX_PRESSURE_SOLVES` retreats. A tick none of whose trials
        // fails takes exactly the path it took before.
        let trial = match trials.trial(Pascal(pressure)) {
            Ok(trial) => trial,
            Err(failed) => {
                retreats += 1;
                if retreats > MAX_PRESSURE_SOLVES || (pressure - near.0).abs() <= PRESSURE_TOLERANCE
                {
                    return Err(failed);
                }
                distance = 0.5 * ((pressure - start).abs() + (near.0 - start).abs());
                continue;
            }
        };
        let r = trial.residual.value();
        let beyond = if rising { r > 0.0 } else { r < 0.0 };
        if r == 0.0 {
            return Ok(Pascal(pressure));
        } else if beyond {
            return illinois(trials, near, (pressure, trial)).map(Pascal);
        } else if pressure == end {
            // The design pressure, the most it rises to (with a relief,
            // its ceiling, the alarm); or the lower end, the condenser
            // taking the pressure back to its set (`"limit"`) or to its
            // floor (`"controlled"`).
            return Ok(Pascal(pressure));
        }
        near = (pressure, trial);
        distance *= 2.0;
    }
}

/// The tick's top pressure [Pa] where last tick's, `start`, is too low for
/// the vapour the column now sends up (M97.1, docs/DESIGN.md §96): its
/// overhead line would drop more than the top has, so that trial has no
/// balance to read. The liquid on the trays boils less the higher the top
/// stands, so the pressure is raised, by `RAISE_SHARE` of itself and then
/// twice as far each time, until the column's step runs. What it reads there
/// is one end of the bracket; if the condenser copes there, the other end,
/// where it does not, is looked for by halves between that pressure and the
/// highest one refused. `failed`, the refusal at `start`, is the answer where
/// there is none.
fn raised(
    trials: &mut dyn PressureTrials,
    start: f64,
    upper: f64,
    failed: SimError,
) -> Result<f64, SimError> {
    // The highest pressure known to be too low, and the highest trial whose
    // condenser falls short of what arrives.
    let mut too_low = start;
    let mut short: Option<PressureTrial> = None;
    let mut distance = (start * RAISE_SHARE).max(PRESSURE_TOLERANCE);
    let mut pressure = start;
    let coping = loop {
        if pressure >= upper {
            // The most it rises to, as the search's own end; refused there
            // as well, the column has no pressure that carries its vapour.
            return match short {
                Some((at, _)) if at == upper => Ok(upper),
                _ => Err(failed),
            };
        }
        pressure = (start + distance).min(upper);
        distance *= 2.0;
        // A step refused for a reason of its own is passed over: it says
        // nothing of which side the answer lies on.
        match trials.trial(Pascal(pressure)) {
            Ok(trial) if trial.residual.value() == 0.0 => return Ok(pressure),
            Ok(trial) if trial.residual.value() > 0.0 => break (pressure, trial),
            Ok(trial) => short = Some((pressure, trial)),
            Err(_) if trials.refused_too_low() => too_low = pressure,
            Err(_) => {}
        }
    };
    if let Some(short) = short {
        return illinois(trials, short, coping);
    }
    let (mut low, mut high) = (too_low, coping);
    // The span of steps refused for a reason of their own, between `low` and
    // `high`: the halves look below it first, then above it.
    let mut stalled: Option<(f64, f64)> = None;
    for _ in 0..MAX_PRESSURE_SOLVES {
        let end = stalled.map_or(high.0, |(from, _)| from);
        if end - low <= PRESSURE_TOLERANCE {
            match stalled.take() {
                Some((_, to)) => low = to,
                None => break,
            }
            continue;
        }
        let middle = 0.5 * (low + end);
        match trials.trial(Pascal(middle)) {
            Ok(trial) if trial.residual.value() == 0.0 => return Ok(middle),
            Ok(trial) if trial.residual.value() > 0.0 => {
                high = (middle, trial);
                stalled = None;
            }
            Ok(trial) => return illinois(trials, (middle, trial), high),
            Err(_) if trials.refused_too_low() => low = middle,
            Err(_) => stalled = Some((middle, stalled.map_or(middle, |(_, to)| to))),
        }
    }
    Err(failed)
}

/// The first raise of a top pressure too low for its vapour, as a share of
/// it [-] (M97.1): 180 Pa at 1.8 bar, where the overhead's flow falls by
/// some tenths of a percent a pascal.
const RAISE_SHARE: f64 = 1.0e-3;

/// The most trial steps a column's top pressure takes within a tick
/// (M75.1, docs/DESIGN.md §80.1) before the tick is refused.
const MAX_PRESSURE_SOLVES: u32 = 40;

/// The top pressure's tolerance within a tick [Pa] (M75.1): the bracket,
/// or the last move, narrower than this.
const PRESSURE_TOLERANCE: f64 = 1.0;

/// The most the bracket's first trial moves the top pressure a second
/// [Pa/s] (docs/DESIGN.md §80.2): about three times M75.0's hand figure, 0.3
/// bar/s on a 30 MW shortfall into 100 m³ — 10 kPa a tick of 0.1 s. Past it
/// the bracket doubles.
const BRACKET_RATE_PA_PER_S: f64 = 1.0e5;

/// A trial pressure [Pa] and its balance.
type PressureTrial = (f64, PressureBalance);

/// Regula falsi with the Illinois modification on a bracketing pair — one
/// end's residual below zero, the other's above, in either order — for the
/// top pressure (M75.1, docs/DESIGN.md §80.1). Deterministic, and never
/// leaves the bracket. Returns the pressure [Pa] of its last trial.
fn illinois(
    trials: &mut dyn PressureTrials,
    one: PressureTrial,
    other: PressureTrial,
) -> Result<f64, SimError> {
    let (low, high) = if one.1.residual.value() < 0.0 {
        (one, other)
    } else {
        (other, one)
    };
    let (mut a, mut ra) = (low.0, low.1.residual.value());
    let (mut b, mut rb) = (high.0, high.1.residual.value());
    let mut side = 0i8;
    let mut last = f64::NAN;
    for _ in 0..MAX_PRESSURE_SOLVES {
        let falsi = (a * rb - b * ra) / (rb - ra);
        if !falsi.is_finite() {
            break;
        }
        // A trial whose step does not converge is a search point, not the
        // tick's answer (docs/DESIGN.md §80.7): the search retreats from it
        // halfway towards each end of the bracket in turn — both ends
        // converged — until a trial does, the bracket then narrowed by it as
        // by any other. Refused when both retreats reach their ends. A solve
        // none of whose trials fails takes exactly the path it took before.
        let (pressure, trial) = match trials.trial(Pascal(falsi)) {
            Ok(trial) => (falsi, trial),
            Err(failed) => {
                let (mut toward_a, mut toward_b) = (falsi, falsi);
                let mut found = None;
                for _ in 0..MAX_PRESSURE_SOLVES {
                    toward_a = 0.5 * (a + toward_a);
                    let a_open = (toward_a - a).abs() > PRESSURE_TOLERANCE;
                    if a_open {
                        if let Ok(trial) = trials.trial(Pascal(toward_a)) {
                            found = Some((toward_a, trial));
                            break;
                        }
                    }
                    toward_b = 0.5 * (toward_b + b);
                    let b_open = (toward_b - b).abs() > PRESSURE_TOLERANCE;
                    if b_open {
                        if let Ok(trial) = trials.trial(Pascal(toward_b)) {
                            found = Some((toward_b, trial));
                            break;
                        }
                    }
                    if !a_open && !b_open {
                        break;
                    }
                }
                match found {
                    Some(found) => {
                        side = 0;
                        found
                    }
                    None => return Err(failed),
                }
            }
        };
        let residual = trial.residual.value();
        if residual == 0.0
            || (pressure - last).abs() < PRESSURE_TOLERANCE
            || b - a < PRESSURE_TOLERANCE
        {
            return Ok(pressure);
        }
        last = pressure;
        if residual < 0.0 {
            a = pressure;
            ra = residual;
            if side == -1 {
                rb *= 0.5;
            }
            side = -1;
        } else {
            b = pressure;
            rb = residual;
            if side == 1 {
                ra *= 0.5;
            }
            side = 1;
        }
    }
    Err(SimError::Numerical(format!(
        "the column's top pressure did not settle within {MAX_PRESSURE_SOLVES} trials \
         between {:.4} and {:.4} bar: its condenser's balance read {ra:.4e} and {rb:.4e} W \
         at the two (docs/DESIGN.md §80.1).",
        a / 1.0e5,
        b / 1.0e5,
    )))
}

#[cfg(test)]
mod tests {
    //! The search against a column whose condenser's balance is a straight
    //! line, `residual = store·(P − root)`, so the tick's pressure is known
    //! (M89.1, docs/DESIGN.md §86.1).
    use super::*;
    use refinery_core::units::{Seconds, Watt, WattPerPascal};

    const SET: f64 = 1.8e5;
    const STORE: f64 = 1.0e3;

    struct Line {
        root: f64,
        declared: ColumnPressureLevel,
        floor: f64,
        floors_read: u32,
    }

    impl PressureTrials for Line {
        fn previous(&self) -> Pascal {
            Pascal(SET)
        }
        fn set_pressure(&self) -> Pascal {
            Pascal(SET)
        }
        fn upper(&self) -> Pascal {
            Pascal(3.52e5)
        }
        fn tick(&self) -> Seconds {
            Seconds(0.1)
        }
        fn declared(&self) -> ColumnPressureLevel {
            self.declared
        }
        fn floor(&mut self) -> Result<Pascal, SimError> {
            self.floors_read += 1;
            Ok(Pascal(self.floor))
        }
        fn trial(&mut self, pressure: Pascal) -> Result<PressureBalance, SimError> {
            Ok(PressureBalance {
                residual: Watt(STORE * (pressure.value() - self.root)),
                store: WattPerPascal(STORE),
            })
        }
    }

    fn line(root: f64, declared: ColumnPressureLevel) -> Line {
        Line {
            root,
            declared,
            floor: 0.5e5,
            floors_read: 0,
        }
    }

    /// **`"controlled"` on a column with no loop of its own runs it as
    /// `"limit"`**: a condenser with room to spare holds the set, never
    /// falls below it, and its floor is never read.
    #[test]
    fn a_column_without_a_loop_runs_as_limit() {
        let mut trials = line(SET - 5.0e3, ColumnPressureLevel::Limit);
        let p = ControlledPressure.top_pressure(&mut trials).unwrap();
        assert_eq!(p.value(), SET);
        assert_eq!(trials.floors_read, 0);
    }

    /// **Under its loop the pressure is the balance's root either side of
    /// the set**, within the search's tolerance — 50 Pa above the set is not
    /// "near enough" to stay at it — and no lower than the floor.
    #[test]
    fn under_its_loop_the_pressure_is_the_root() {
        for root in [SET - 5.0e3, SET + 50.0, SET - 50.0, SET + 2.0e4] {
            let mut trials = line(root, ColumnPressureLevel::Controlled);
            let p = ControlledPressure
                .top_pressure(&mut trials)
                .unwrap()
                .value();
            assert!((p - root).abs() <= PRESSURE_TOLERANCE, "{root}: {p}");
        }
        let mut trials = line(0.2e5, ColumnPressureLevel::Controlled);
        let p = ControlledPressure
            .top_pressure(&mut trials)
            .unwrap()
            .value();
        assert_eq!(p, trials.floor);
    }

    /// A column whose balance runs `steepness` times its store (M90.3,
    /// docs/DESIGN.md §87.3: an overhead drop's, about 250 times), whose
    /// step does not converge more than `reach` [Pa] from its root, and
    /// which measured last tick's slope as `hint` [W/Pa].
    struct Steep {
        root: f64,
        steepness: f64,
        reach: f64,
        hint: Option<f64>,
        trials: u32,
        refused: u32,
    }

    impl PressureTrials for Steep {
        fn previous(&self) -> Pascal {
            Pascal(SET)
        }
        fn set_pressure(&self) -> Pascal {
            Pascal(SET)
        }
        fn upper(&self) -> Pascal {
            Pascal(3.52e5)
        }
        fn tick(&self) -> Seconds {
            Seconds(0.1)
        }
        fn declared(&self) -> ColumnPressureLevel {
            ColumnPressureLevel::Controlled
        }
        fn floor(&mut self) -> Result<Pascal, SimError> {
            Ok(Pascal(0.5e5))
        }
        fn trial(&mut self, pressure: Pascal) -> Result<PressureBalance, SimError> {
            self.trials += 1;
            if (pressure.value() - self.root).abs() > self.reach {
                self.refused += 1;
                return Err(SimError::Numerical("a stage did not converge".into()));
            }
            Ok(PressureBalance {
                residual: Watt(self.steepness * STORE * (pressure.value() - self.root)),
                store: WattPerPascal(STORE),
            })
        }
        fn slope_hint(&self) -> Option<WattPerPascal> {
            self.hint.map(WattPerPascal)
        }
    }

    /// The search on a steep balance, its root 300 Pa below last tick's
    /// pressure: (the pressure [Pa], trials, trials refused).
    fn steep(hint: Option<f64>) -> (f64, u32, u32) {
        let mut trials = Steep {
            root: SET - 300.0,
            steepness: 250.0,
            reach: 1.0e3,
            hint,
            trials: 0,
            refused: 0,
        };
        let p = ControlledPressure
            .top_pressure(&mut trials)
            .unwrap()
            .value();
        (p, trials.trials, trials.refused)
    }

    /// **The search steps on last tick's slope where the column measured
    /// one** (M90.3, docs/DESIGN.md §87.3): on a balance 250 times its store
    /// the step on the store lands 10 kPa off, where the column's step does
    /// not converge, and the search retreats three times; on the measured
    /// slope it lands on the root. Neither answer moves past the tolerance,
    /// and a hint wildly too steep or flatter than the store still finds
    /// the root: the hint sizes the step, it never accepts a pressure.
    #[test]
    fn the_search_steps_on_last_ticks_slope() {
        let root = SET - 300.0;
        let (p, without, refused) = steep(None);
        assert!((p - root).abs() <= PRESSURE_TOLERANCE, "{p}");
        assert_eq!(refused, 3, "on the store alone");
        let (p, with, refused) = steep(Some(250.0 * STORE));
        assert!((p - root).abs() <= PRESSURE_TOLERANCE, "{p}");
        assert_eq!(refused, 0, "on the measured slope");
        assert!(with <= 3 && with + 4 <= without, "{with} against {without}");
        for hint in [1.0e6 * STORE, 0.1 * STORE] {
            let (p, _, _) = steep(Some(hint));
            assert!((p - root).abs() <= PRESSURE_TOLERANCE, "{hint}: {p}");
        }
        assert_eq!(
            steep(Some(0.1 * STORE)),
            steep(None),
            "flatter than the store"
        );
    }

    /// A column whose vapour does not get through its overhead line below
    /// `carries` [Pa] (M97.1, docs/DESIGN.md §96), its balance a straight
    /// line above it; between `stalls.0` and `stalls.1` [Pa] its step does
    /// not converge.
    struct Choked {
        carries: f64,
        root: f64,
        stalls: (f64, f64),
        too_low: bool,
        tried: Vec<f64>,
    }

    impl PressureTrials for Choked {
        fn previous(&self) -> Pascal {
            Pascal(SET)
        }
        fn set_pressure(&self) -> Pascal {
            Pascal(SET)
        }
        fn upper(&self) -> Pascal {
            Pascal(3.52e5)
        }
        fn tick(&self) -> Seconds {
            Seconds(0.1)
        }
        fn declared(&self) -> ColumnPressureLevel {
            ColumnPressureLevel::Controlled
        }
        fn floor(&mut self) -> Result<Pascal, SimError> {
            Ok(Pascal(0.5e5))
        }
        fn trial(&mut self, pressure: Pascal) -> Result<PressureBalance, SimError> {
            let p = pressure.value();
            self.tried.push(p);
            self.too_low = p < self.carries;
            if self.too_low {
                return Err(SimError::Numerical(format!("too low at {p}")));
            }
            if p > self.stalls.0 && p < self.stalls.1 {
                return Err(SimError::Numerical("a stage did not converge".into()));
            }
            Ok(PressureBalance {
                residual: Watt(STORE * (p - self.root)),
                store: WattPerPascal(STORE),
            })
        }
        fn refused_too_low(&self) -> bool {
            self.too_low
        }
    }

    fn choked(carries: f64, root: f64, stalls: (f64, f64)) -> Choked {
        Choked {
            carries,
            root,
            stalls,
            too_low: false,
            tried: Vec::new(),
        }
    }

    /// **A top too low for its vapour is raised to the balance's root**
    /// (M97.1, docs/DESIGN.md §96), wherever that lies above the pressure the
    /// vapour gets through at: just above it (no trial of the raise falls
    /// between the two), well above it, and either side of a stretch where
    /// the column's step does not converge; at both levels that search.
    #[test]
    fn a_top_too_low_for_its_vapour_is_raised_to_the_root() {
        let nowhere = (0.0, 0.0);
        for (carries, root, stalls) in [
            (SET + 3.0e3, SET + 3.02e3, nowhere),
            (SET + 3.0e3, SET + 4.0e3, nowhere),
            (SET + 10.0, SET + 5.0e4, nowhere),
            (SET + 3.0e3, SET + 4.0e3, (SET + 5.0e3, SET + 9.0e3)),
            (SET + 3.0e3, SET + 4.6e3, (SET + 2.9e3, SET + 4.5e3)),
        ] {
            for model in [
                &ControlledPressure as &dyn ColumnPressureModel,
                &CondenserLimitPressure,
            ] {
                let mut trials = choked(carries, root, stalls);
                let p = model.top_pressure(&mut trials).unwrap().value();
                assert!((p - root).abs() <= PRESSURE_TOLERANCE, "{root}: {p}");
                assert!(trials.tried.contains(&p), "{p} was never tried");
                assert!(trials.tried.len() <= 30, "{} trials", trials.tried.len());
            }
        }
    }

    /// Short of capacity all the way, it rises to its ceiling as the search
    /// does; with no pressure that carries the vapour, or none where the
    /// balance closes, the tick is refused in the first trial's own words.
    #[test]
    fn a_top_too_low_everywhere_is_refused_as_it_was() {
        let ceiling = 3.52e5;
        let mut trials = choked(SET + 3.0e3, 9.0e5, (0.0, 0.0));
        let p = ControlledPressure.top_pressure(&mut trials).unwrap();
        assert_eq!(p.value(), ceiling);
        for (carries, root) in [(9.0e5, 9.5e5), (SET + 3.0e3, SET + 1.0e3)] {
            let mut trials = choked(carries, root, (0.0, 0.0));
            let e = ControlledPressure.top_pressure(&mut trials).unwrap_err();
            assert!(e.to_string().contains(&format!("too low at {SET}")), "{e}");
        }
    }

    /// Only that refusal raises it: a first trial that fails for another
    /// reason refuses the tick at once, as before.
    #[test]
    fn a_first_trial_that_does_not_converge_still_refuses() {
        let mut trials = choked(0.0, SET + 4.0e3, (SET - 1.0, SET + 1.0));
        assert!(ControlledPressure.top_pressure(&mut trials).is_err());
        assert_eq!(trials.tried, vec![SET]);
    }
}
