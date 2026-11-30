//! A column's condenser on its cooling water, rated (M89.2, docs/DESIGN.md
//! §86.2): the implementations of `[fidelity] condenser_rating`, the
//! [`CondenserRatingModel`] seam.
//!
//! - [`OneTemperatureRating`] (`"one_temperature"`, M89.2a): the condensate
//!   at one temperature, its bubble point, against water heating along the
//!   tubes — a counter-flow exchanger whose hot side has no capacity rate to
//!   spend, `C_r = 0`: `ε = 1 − e^(−UA/C_w)` (Incropera & DeWitt, 6th ed.,
//!   Table 11.3).
//! - [`ZonesRating`] (`"zones"`, M89.2b): zone analysis on the overhead's
//!   condensing curve, its dew point down to its bubble point (Kern,
//!   *Process Heat Transfer*, 1950, ch. 12) — the method of the product
//!   water coolers (`energy.rs::zone_duty`, §67.13), on a curve whose shape
//!   is fixed and whose duty scales it, where a water cooler's is tied to
//!   its stream's absolute enthalpy.
//!
//! Neither applies the flooded share nor the water's cap at boiling: the
//! caller does, the same for both.

use refinery_core::error::SimError;
use refinery_core::traits::{CondenserRating, CondenserRatingModel, CondensingSide, CoolingWater};
use refinery_core::units::{Kelvin, Watt, WattPerKelvin};

/// `"one_temperature"` (M89.2a, docs/DESIGN.md §86.2).
#[derive(Debug, Clone, Copy, Default)]
pub struct OneTemperatureRating;

impl CondenserRatingModel for OneTemperatureRating {
    fn rating(&self) -> CondenserRating {
        CondenserRating::OneTemperature
    }

    /// `Q_d = ε·C_w·ΔT`, so `UA = −C_w·ln(1 − Q_d/(C_w·ΔT))`; refused where
    /// `Q_d ≥ C_w·ΔT`, which no area carries.
    fn size(
        &self,
        side: &dyn CondensingSide,
        water: CoolingWater,
        design: Watt,
    ) -> Result<WattPerKelvin, SimError> {
        let bubble = side.bubble()?;
        let difference = bubble.value() - water.inlet.value();
        let rate = water.capacity_rate.value();
        let design = design.value();
        if design >= rate * difference {
            return Err(cannot_carry(design, rate, water.inlet, bubble));
        }
        Ok(WattPerKelvin(
            -rate * (-design / (rate * difference)).ln_1p(),
        ))
    }

    fn capacity(
        &self,
        side: &dyn CondensingSide,
        water: CoolingWater,
        ua: WattPerKelvin,
    ) -> Result<Watt, SimError> {
        let difference = (side.bubble()?.value() - water.inlet.value()).max(0.0);
        let rate = water.capacity_rate.value();
        Ok(Watt(-(-ua.value() / rate).exp_m1() * rate * difference))
    }
}

/// The refusal of a design duty its water cannot carry, whatever the area.
fn cannot_carry(design: f64, rate: f64, inlet: Kelvin, hot: Kelvin) -> SimError {
    SimError::Numerical(format!(
        "the column's condenser cannot carry its duty on its water: {:.3} MW with its margin \
         into {:.1} kg/s of water from {:.1} °C would heat the water past the condensate's \
         {:.1} °C, whatever its area (docs/DESIGN.md §86.2) — raise \
         condenser_limit.water_flow_kg_per_s",
        design / 1.0e6,
        rate / refinery_core::energy::COOLING_WATER_CP,
        inlet.value() - 273.15,
        hot.value() - 273.15,
    ))
}

/// The zones a condenser's condensing curve is rated over, at equal steps of
/// temperature from its dew point to its bubble point (M89.2b,
/// docs/DESIGN.md §86.2): probed, see §86.2's zone count.
pub const CONDENSER_ZONES: usize = 10;

/// Evaluations the zone capacity's search may spend: a backstop past which
/// it is an `Err`. Its bracket halves at least once every two steps.
const ZONE_MAX_EVALUATIONS: u32 = 200;

/// `"zones"` (M89.2b, docs/DESIGN.md §86.2): the condensing curve in
/// `zones` equal steps of temperature, each zone's area `ΔQ/ΔT_lm`.
#[derive(Debug, Clone, Copy)]
pub struct ZonesRating {
    zones: usize,
}

impl Default for ZonesRating {
    fn default() -> Self {
        Self {
            zones: CONDENSER_ZONES,
        }
    }
}

impl ZonesRating {
    /// The rating over `zones` zones, ≥ 1 — for the zone-count probe.
    pub fn with_zones(zones: usize) -> Self {
        Self {
            zones: zones.max(1),
        }
    }
}

/// The area [W/K] a duty `duty` [W] needs on `curve` against `water`, by
/// zones (Kern, ch. 12): the hot side at each point of the curve, the water
/// counter-current, `T_c(q) = T_in + Q·(1 − q)/C_w` (its outlet meeting the
/// dew point), each zone's area `Q·Δq / ΔT_lm`. **A zone whose approach is
/// zero or less needs infinite area** (`zone_duty`'s rule).
fn area_needed(curve: &[(f64, Kelvin)], water: CoolingWater, duty: f64) -> f64 {
    let rate = water.capacity_rate.value();
    let inlet = water.inlet.value();
    let approach = |(q, hot): (f64, Kelvin)| hot.value() - (inlet + duty * (1.0 - q) / rate);
    let mut area = 0.0;
    for pair in curve.windows(2) {
        let (a, b) = (approach(pair[0]), approach(pair[1]));
        if a <= 0.0 || b <= 0.0 {
            return f64::INFINITY;
        }
        // Log-mean temperature difference, its limit where the two agree.
        let lmtd = if (a - b).abs() <= 1e-12 * a.max(b) {
            0.5 * (a + b)
        } else {
            (a - b) / (a / b).ln()
        };
        area += duty * (pair[1].0 - pair[0].0) / lmtd;
    }
    area
}

impl ZonesRating {
    /// The curve this rating reads off `side` (for the gates).
    #[cfg(test)]
    fn curve_points(&self, side: &dyn CondensingSide) -> Vec<(f64, Kelvin)> {
        side.curve(self.zones).unwrap()
    }
}

impl CondenserRatingModel for ZonesRating {
    fn rating(&self) -> CondenserRating {
        CondenserRating::Zones
    }

    /// `UA = A(Q_d)`, the zones' area at the design duty; refused where a
    /// zone pinches, which no area carries.
    fn size(
        &self,
        side: &dyn CondensingSide,
        water: CoolingWater,
        design: Watt,
    ) -> Result<WattPerKelvin, SimError> {
        let curve = side.curve(self.zones)?;
        let area = area_needed(&curve, water, design.value());
        if !area.is_finite() {
            return Err(cannot_carry(
                design.value(),
                water.capacity_rate.value(),
                water.inlet,
                curve[curve.len() - 1].1,
            ));
        }
        Ok(WattPerKelvin(area))
    }

    /// The duty `Q` whose zones need exactly `ua`: `A(Q)` rises with `Q`,
    /// from 0 to infinite at the first duty that pinches a zone,
    /// `Q_pinch = min_k (T_k − T_in)·C_w/(1 − q_k)`. Illinois regula falsi
    /// (Dowell & Jarratt, *BIT* 11, 1971), bisecting where an end is
    /// infinite, as `zone_duty` does. Zero where the bubble point is at or
    /// below the water's inlet (the floor, §86.1).
    fn capacity(
        &self,
        side: &dyn CondensingSide,
        water: CoolingWater,
        ua: WattPerKelvin,
    ) -> Result<Watt, SimError> {
        let ua = ua.value();
        let rate = water.capacity_rate.value();
        let inlet = water.inlet.value();
        let bubble = side.bubble()?;
        if bubble.value() <= inlet || ua <= 0.0 {
            return Ok(Watt(0.0));
        }
        let curve = side.curve(self.zones)?;
        let pinch = curve
            .iter()
            .filter(|(q, _)| *q < 1.0)
            .map(|(q, hot)| (hot.value() - inlet) * rate / (1.0 - q))
            .fold(f64::INFINITY, f64::min);
        if !(pinch.is_finite() && pinch > 0.0) {
            return Ok(Watt(0.0));
        }
        let (mut low, mut high) = (0.0_f64, pinch);
        let (mut f_low, mut f_high) = (-ua, f64::INFINITY);
        let mut side_moved = 0i8;
        for _ in 0..ZONE_MAX_EVALUATIONS {
            let trial = if f_high.is_finite() {
                let secant = (low * f_high - high * f_low) / (f_high - f_low);
                if secant > low && secant < high {
                    secant
                } else {
                    0.5 * (low + high)
                }
            } else {
                0.5 * (low + high)
            };
            if trial <= low || trial >= high {
                return Ok(Watt(low));
            }
            let f = area_needed(&curve, water, trial) - ua;
            if f == 0.0 {
                return Ok(Watt(trial));
            }
            if f < 0.0 {
                low = trial;
                f_low = f;
                if side_moved == -1 && f_high.is_finite() {
                    f_high *= 0.5;
                }
                side_moved = -1;
            } else {
                high = trial;
                f_high = f;
                if side_moved == 1 {
                    f_low *= 0.5;
                }
                side_moved = 1;
            }
            if high - low <= 4.0 * f64::EPSILON * high {
                return Ok(Watt(low));
            }
        }
        Err(SimError::Numerical(format!(
            "the column's condenser: its zone capacity did not close within \
             {ZONE_MAX_EVALUATIONS} evaluations, bracketed in [{low:.6e}, {high:.6e}] W \
             (docs/DESIGN.md §86.2)"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A condensing side read off a given curve.
    struct Given(Vec<(f64, Kelvin)>);

    impl CondensingSide for Given {
        fn bubble(&self) -> Result<Kelvin, SimError> {
            Ok(self.0[self.0.len() - 1].1)
        }

        fn curve(&self, zones: usize) -> Result<Vec<(f64, Kelvin)>, SimError> {
            // Linear in temperature between the given points' ends, the heat
            // share taken from the given points by interpolation.
            let (dew, bubble) = (self.0[0].1.value(), self.0[self.0.len() - 1].1.value());
            Ok((0..=zones)
                .map(|j| {
                    let t = dew - (dew - bubble) * j as f64 / zones as f64;
                    let q = if dew == bubble {
                        j as f64 / zones as f64
                    } else {
                        let mut q = 1.0;
                        for pair in self.0.windows(2) {
                            let (a, b) = (pair[0], pair[1]);
                            if t <= a.1.value() && t >= b.1.value() {
                                let s = (a.1.value() - t) / (a.1.value() - b.1.value());
                                q = a.0 + s * (b.0 - a.0);
                                break;
                            }
                        }
                        q
                    };
                    (q, Kelvin(t))
                })
                .collect())
        }
    }

    const WATER: CoolingWater = CoolingWater {
        inlet: Kelvin(308.15),
        capacity_rate: WattPerKelvin(4.186e6),
    };

    /// **A flat curve is the one-temperature law** (DESIGN §86.2): with the
    /// dew point at the bubble point each zone's log-mean difference is exact
    /// on a hot side at one temperature, so the zones' area and capacity are
    /// `ε·C_w·ΔT`'s to rounding, at any zone count — and so is the sizing.
    #[test]
    fn a_flat_curve_is_the_one_temperature_law() {
        let flat = Given(vec![(0.0, Kelvin(389.77)), (1.0, Kelvin(389.77))]);
        let ua = WattPerKelvin(0.7554e6);
        let one = OneTemperatureRating
            .capacity(&flat, WATER, ua)
            .unwrap()
            .value();
        for zones in [1, 3, 10, 40] {
            let rated = ZonesRating::with_zones(zones);
            let zoned = rated.capacity(&flat, WATER, ua).unwrap().value();
            assert!(
                (zoned / one - 1.0).abs() < 1e-12,
                "{zones}: {zoned} against {one}"
            );
            let sized = rated.size(&flat, WATER, Watt(one)).unwrap().value();
            assert!((sized / ua.value() - 1.0).abs() < 1e-10, "{zones}: {sized}");
        }
    }

    /// **One zone by hand, counter-current**: on a two-point curve one zone's
    /// area is `Q / ΔT_lm`, its ends the dew point against the water's
    /// outlet `T_in + Q/C_w` and the bubble point against its inlet.
    #[test]
    fn one_zone_by_hand() {
        let curve = Given(vec![(0.0, Kelvin(436.64)), (1.0, Kelvin(389.77))]);
        let q: f64 = 56.4e6;
        let hot_end: f64 = 436.64 - (308.15 + q / 4.186e6);
        let cold_end: f64 = 389.77 - 308.15;
        let by_hand = q / ((hot_end - cold_end) / (hot_end / cold_end).ln());
        let sized = ZonesRating::with_zones(1)
            .size(&curve, WATER, Watt(q))
            .unwrap()
            .value();
        assert!(
            (sized / by_hand - 1.0).abs() < 1e-12,
            "{sized} against {by_hand}"
        );
    }

    /// **A curve that pinches inside the exchanger** (`zone_duty`'s case): a
    /// long condensing plateau near the bubble point, little water. The
    /// first duty that pinches is `min_k (T_k − T_in)·C_w/(1 − q_k)`, here
    /// at the plateau's top, short of the bubble end's; a design past it is
    /// refused whatever the area, and a great area condenses just short of
    /// it, never past.
    #[test]
    fn a_curve_that_pinches_inside() {
        let curve = Given(vec![
            (0.0, Kelvin(436.64)),
            (0.1, Kelvin(392.0)),
            (1.0, Kelvin(389.77)),
        ]);
        let water = CoolingWater {
            inlet: Kelvin(308.15),
            capacity_rate: WattPerKelvin(0.5e6),
        };
        let rated = ZonesRating::with_zones(40);
        let points = rated.curve_points(&curve);
        let pinch = points
            .iter()
            .filter(|(q, _)| *q < 1.0)
            .map(|(q, t)| (t.value() - 308.15) * 0.5e6 / (1.0 - q))
            .fold(f64::INFINITY, f64::min);
        assert!(pinch < (389.77 - 308.15) * 0.5e6 * 1.2, "{pinch}");
        let e = rated
            .size(&curve, water, Watt(1.01 * pinch))
            .unwrap_err()
            .to_string();
        assert!(e.contains("cannot carry"), "{e}");
        let most = rated
            .capacity(&curve, water, WattPerKelvin(1.0e12))
            .unwrap()
            .value();
        assert!(
            most <= pinch && most > 0.99 * pinch,
            "{most} against {pinch}"
        );
    }

    /// **A vapour that arrives hotter needs less area**: on a curve from a
    /// dew point 47 K above its bubble point, the zones size a smaller `UA`
    /// for the same design duty than the one-temperature law (which takes
    /// every zone at the bubble point), and that `UA` condenses the design
    /// duty back under the zones. Below the water's inlet, nothing.
    #[test]
    fn a_hotter_vapour_needs_less_area() {
        let curve = Given(vec![
            (0.0, Kelvin(436.64)),
            (0.6, Kelvin(410.0)),
            (1.0, Kelvin(389.77)),
        ]);
        let design = Watt(56.4e6);
        let zoned = ZonesRating::default().size(&curve, WATER, design).unwrap();
        let one = OneTemperatureRating.size(&curve, WATER, design).unwrap();
        assert!(zoned.value() < one.value(), "{zoned:?} against {one:?}");
        let back = ZonesRating::default()
            .capacity(&curve, WATER, zoned)
            .unwrap()
            .value();
        assert!((back / design.value() - 1.0).abs() < 1e-12, "{back}");
        let warm = CoolingWater {
            inlet: Kelvin(389.77),
            ..WATER
        };
        assert_eq!(
            ZonesRating::default()
                .capacity(&curve, warm, zoned)
                .unwrap(),
            Watt(0.0)
        );
    }
}
