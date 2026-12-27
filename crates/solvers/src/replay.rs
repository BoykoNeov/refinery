//! A fixed-count bisection's own answer, for a fraction of its evaluations.
//!
//! Several inner solves here bisect a fixed 60 times (`fold_gas_valve`, a
//! tray's liquid), which is deterministic and cannot diverge, and evaluate
//! their whole correlation at every step. Nearly all of those steps ask on
//! which side of the root a point far from it lies. Where two points already
//! known to stand either side of the root are at hand, every midpoint outside
//! them is answered by comparison, and only the last few are evaluated: the
//! same midpoints, the same sides, **the same bits**.
//!
//! What a caller owes for that: the function is increasing, and each known
//! point was evaluated past the root by more than twice what rounding can do
//! to the function (`PAST_ROUNDING`), so no midpoint beyond it can have been
//! misread by the bisection it replaces. How the points were found does not
//! matter: a poor guess costs evaluations, never the answer.

/// How far past its target, relative to it, a value must read for its point to
/// be known: 32ε. The functions bisected here are sums of positive terms, each
/// a dozen or so correctly rounded operations, wrong by at most some 8ε; two
/// such errors, the point's and the midpoint's, stay inside it twice over.
pub(crate) const PAST_ROUNDING: f64 = 32.0 * f64::EPSILON;

/// Points known to stand below and above the root of an increasing function.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Known {
    below: f64,
    above: f64,
}

impl Known {
    /// Nothing known: every midpoint is evaluated.
    pub(crate) const NOTHING: Self = Self {
        below: f64::NEG_INFINITY,
        above: f64::INFINITY,
    };

    /// `below` and `above` themselves, for a caller with a margin of its own.
    pub(crate) fn between(below: f64, above: f64) -> Self {
        Self { below, above }
    }

    /// What `value`, increasing, shows either side of `guess`, a point thought
    /// to lie within a small part of `reach` (> 0) of where it meets `target`
    /// (> 0). A side whose value is not past the target by `PAST_ROUNDING` is
    /// tried again eight times as far out, then left unknown.
    pub(crate) fn round(guess: f64, reach: f64, target: f64, value: impl Fn(f64) -> f64) -> Self {
        let mut known = Self::NOTHING;
        if !(guess.is_finite() && reach.is_finite()) {
            return known;
        }
        let margin = PAST_ROUNDING * target;
        for reach in [reach, 8.0 * reach] {
            let at = guess - reach;
            if at > 0.0 && value(at) <= target - margin {
                known.below = at;
                break;
            }
        }
        for reach in [reach, 8.0 * reach] {
            let at = guess + reach;
            if value(at) >= target + margin {
                known.above = at;
                break;
            }
        }
        known
    }

    /// Whether `point` is below the root: by comparison where that is known,
    /// else as `is_below` finds.
    #[inline]
    pub(crate) fn below(&self, point: f64, is_below: impl FnOnce(f64) -> bool) -> bool {
        point <= self.below || (point < self.above && is_below(point))
    }
}

/// `steps` halvings of `(low, high)`, `is_below` saying whether a point stands
/// below the root: the bracket they end on. Stops early only where a halving
/// left the bracket as it was, as every later one would.
///
/// # Errors
/// The first `is_below` gives.
#[inline]
pub(crate) fn try_bisect<E>(
    (mut low, mut high): (f64, f64),
    steps: u32,
    known: Known,
    is_below: impl Fn(f64) -> Result<bool, E>,
) -> Result<(f64, f64), E> {
    for _ in 0..steps {
        let middle = 0.5 * (low + high);
        let below = middle <= known.below || (middle < known.above && is_below(middle)?);
        let end = if below { &mut low } else { &mut high };
        if *end == middle {
            break;
        }
        *end = middle;
    }
    Ok((low, high))
}

/// [`try_bisect`] of a function that always answers.
#[inline]
pub(crate) fn bisect(
    bracket: (f64, f64),
    steps: u32,
    known: Known,
    is_below: impl Fn(f64) -> bool,
) -> (f64, f64) {
    let answered = |point: f64| Ok::<_, std::convert::Infallible>(is_below(point));
    match try_bisect(bracket, steps, known, answered) {
        Ok(ends) => ends,
        Err(never) => match never {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any two known points that are truly either side give the plain
    /// bisection's bits, and next to the root they save most evaluations.
    #[test]
    fn known_points_change_the_count_and_not_the_bits() {
        let value = |x: f64| x * x * x + x;
        let mut fewest = u32::MAX;
        for i in 1..400 {
            let target = 1e-9 * 1.13_f64.powi(i % 200) * (1.0 + i as f64 * 1e-3);
            let high = target.min(target.cbrt()) * 1.7;
            let (mut a, mut b) = (0.0, high);
            for _ in 0..60 {
                let middle = 0.5 * (a + b);
                if value(middle) < target {
                    a = middle;
                } else {
                    b = middle;
                }
            }
            for reach in [1e-14, 1e-9, 0.5] {
                let count = std::cell::Cell::new(0);
                let counted = |x: f64| {
                    count.set(count.get() + 1);
                    value(x)
                };
                let known = Known::round(a, reach * a, target, counted);
                let got = bisect((0.0, high), 60, known, |x| counted(x) < target);
                assert_eq!(
                    (got.0.to_bits(), got.1.to_bits()),
                    (a.to_bits(), b.to_bits())
                );
                fewest = fewest.min(count.get());
            }
        }
        assert!(fewest <= 16, "{fewest}");
    }
}
