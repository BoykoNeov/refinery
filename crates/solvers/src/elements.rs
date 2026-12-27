//! Hydraulic element characteristics — flow/pressure relations for pipes,
//! valves, pumps. Shared by BOTH the Newton network solver and the simple
//! relaxation solver: fidelity differs in how the network is solved, never
//! in the element physics.
//!
//! Conventions:
//! - Everything SI. Q = volumetric flow [m³/s], dP = upstream − downstream [Pa].
//! - All characteristics are C¹-smooth through zero flow / zero dP, because
//!   the Newton Jacobian must stay finite. sqrt-law devices use the
//!   regularization  x/sqrt(|x|+eps)  instead of  sign(x)·sqrt(|x|).

use crate::replay::{bisect, Known, PAST_ROUNDING};

/// Discharge coefficient of a leak orifice — the vena-contracta loss in
/// `Q = Cd·A·√(2·dp/ρ)`.
///
/// 0.61 is the textbook sharp-edged-orifice value for fully turbulent
/// incompressible flow, where `Cd` is essentially Reynolds-independent and every
/// standard treatment lands in 0.60–0.62 (the contraction coefficient ~0.62
/// times a velocity coefficient ~0.98). It is quoted here as a **modelling
/// constant with a bracket**, not transcribed from a table this repo has read:
/// a hole punched in a pipe by damage has no defined edge geometry, so a `Cd`
/// carried to three figures would be false precision about the damage, not about
/// the arithmetic.
///
/// It is deliberately NOT a scenario parameter yet. Nothing in the model can
/// currently tell 0.60 from 0.62 — the leak rate scales linearly in `Cd`, so the
/// choice is exactly a ±2% statement about a hole whose size is itself commanded
/// by a game — and a knob no gate can discriminate is a knob that invites tuning
/// the plant through it. It un-defers with a scenario that needs two leaks of
/// *different* geometry in one plant.
pub const ORIFICE_CD: f64 = 0.61;

/// Regularized signed square root: ≈ sign(x)·sqrt(|x|) away from 0, linear
/// near 0 with finite slope. eps in the units of x.
#[inline]
pub fn smooth_signed_sqrt(x: f64, eps: f64) -> f64 {
    x / (x.abs() + eps).sqrt()
}

/// d/dx of `smooth_signed_sqrt`.
#[inline]
pub fn smooth_signed_sqrt_deriv(x: f64, eps: f64) -> f64 {
    let a = x.abs() + eps;
    (a - 0.5 * x.abs()) / a.powf(1.5)
}

/// Darcy–Weisbach pipe resistance coefficient k such that dP = k·Q·|Q|.
/// dP = f · (L/D) · ρ v²/2,  v = Q/A  ⇒  k = f·L·ρ / (2·D·A²).
/// Constant friction factor for M1 (Haaland correlation is a later upgrade).
pub fn pipe_resistance(friction_factor: f64, length_m: f64, diameter_m: f64, rho: f64) -> f64 {
    let area = core::f64::consts::PI * diameter_m * diameter_m / 4.0;
    friction_factor * length_m * rho / (2.0 * diameter_m * area * area)
}

/// A line's friction drop on a mass flow [Pa] (M90.1, docs/DESIGN.md §87):
/// Darcy–Weisbach as [`pipe_resistance`] writes it, with the volumetric flow
/// `Q = ṁ/ρ`, so `Δp = (K/(2·A²))·ṁ²/ρ = G·ṁ²/ρ` — `resistance` the line's
/// `G` [1/m⁴], `flow` [kg/s], `density` [kg/m³] (Ludwig, *Applied Process
/// Design* vol. 1, 4th ed., Example 4-9: an overhead line, 0.335 bar). One
/// direction only: the vapour a column's top sends to its condenser.
pub fn line_drop(
    resistance: refinery_core::units::PerMeter4,
    flow: refinery_core::units::KgPerSec,
    density: refinery_core::units::KgPerM3,
) -> refinery_core::units::Pascal {
    refinery_core::units::Pascal(resistance.value() * flow.value() * flow.value() / density.value())
}

/// Pipe flow from pressure drop (inverse of dP = k·Q·|Q|), smooth at 0:
/// Q = smooth_signed_sqrt(dP, eps)/sqrt(k).
pub fn pipe_flow(dp: f64, k: f64, eps: f64) -> f64 {
    smooth_signed_sqrt(dp, eps) / k.sqrt()
}
pub fn pipe_flow_ddp(dp: f64, k: f64, eps: f64) -> f64 {
    smooth_signed_sqrt_deriv(dp, eps) / k.sqrt()
}

/// Valve flow, ISA-75.01 form in SI: Q = cv_eff · sqrt(dP/ρ_rel).
/// `cv_si` already folds unit conversion (scenario loader's job).
/// Equal-percentage vs linear trim: start LINEAR (cv_eff = cv_si·opening),
/// note in scenario format when trim curves are added.
pub fn valve_flow(dp: f64, cv_si: f64, opening: f64, rho_rel: f64, eps: f64) -> f64 {
    let cv_eff = cv_si * opening.clamp(0.0, 1.0);
    cv_eff * smooth_signed_sqrt(dp / rho_rel, eps)
}
pub fn valve_flow_ddp(dp: f64, cv_si: f64, opening: f64, rho_rel: f64, eps: f64) -> f64 {
    let cv_eff = cv_si * opening.clamp(0.0, 1.0);
    cv_eff * smooth_signed_sqrt_deriv(dp / rho_rel, eps) / rho_rel
}

/// Centrifugal pump head [m] at volumetric flow Q: H(Q) = h0 − a·Q·|Q|
/// (|Q| keeps it defined for reverse flow; real pumps in reverse are a
/// later refinement — document if it ever matters).
/// Pressure rise: dP_pump = ρ·g·H(Q). A pump that is `off` is
/// `QuadraticBranch::stopped_pump`, not this.
pub fn pump_pressure_rise(q: f64, h0: f64, a: f64, rho: f64, g: f64) -> f64 {
    rho * g * (h0 - a * q * q.abs())
}
pub fn pump_pressure_rise_dq(q: f64, a: f64, rho: f64, g: f64) -> f64 {
    rho * g * (-2.0 * a * q.abs())
}

/// A stopped pump's resistance as a multiple of its curve's `a` (C35,
/// docs/DESIGN.md §84). A locked rotor passing flow `v = Q/Q_R` loses
/// `h = WH(θ)·v²` of its rated head, `θ = tan⁻¹(α/v)` at speed `α = 0`
/// (Chaudhry, *Applied Hydraulic Transients*, 3rd ed. 2014, Eq. 4-5 and
/// Table A-1, after Brown & Rogers 1980; the radial pump, `Ns = 0.46` SI):
/// `WH(0°) = −0.55` forward, `WH(180°) = +0.71` reversed, shutoff
/// `WH(90°) = 1.35`. The engine's curve `H = h0 − a·Q|Q|` has no rated point,
/// so it is taken where the table puts it: shutoff `h0 = 1.35·H_R`, hence
/// `a·Q_R² = 0.35·H_R`, and the locked rotor's loss `0.55·H_R·v² =
/// (0.55/0.35)·a·Q²`. A stopped radial pump is a modest restriction, not a
/// shut valve (KSB/GIW put a locked rotor near 10 velocity heads).
pub const STOPPED_PUMP_FORWARD: f64 = 0.55 / 0.35;
/// Against the pumping direction: `0.71/0.35` (see `STOPPED_PUMP_FORWARD`).
pub const STOPPED_PUMP_REVERSE: f64 = 0.71 / 0.35;

/// `k` in `φ = 1 − exp(−k·σ²)`: chosen so `φ(1) = 0.97` exactly, i.e. the head
/// has fallen 3% where `NPSHa = NPSH3` — the definition of NPSH3 (ANSI/HI 9.6.1,
/// "Rotodynamic Pumps — Guideline for NPSH Margin"). `k = ln(1/0.03)`.
const CAVITATION_K: f64 = 3.506_557_897_319_982;

/// The share of its head curve a cavitating pump delivers (M50,
/// docs/DESIGN.md §55), from `σ = NPSHa/NPSH3` (dimensionless):
///
/// ```text
/// φ(σ) = 1 − exp(−k·σ²)   for σ > 0,     φ(σ) = 0   for σ ≤ 0
/// ```
///
/// Anchored at the two points the physics fixes and smooth between them: 3%
/// lost at `NPSH3` (`k` above), and no head at all when the suction stands at
/// the liquid's bubble pressure (`σ = 0`), where the impeller eye is full of
/// vapour. Beyond `σ = 1.5` the loss is below 0.04%, and past `σ ≈ 3.24` the
/// exponential underflows `f64`'s spacing at 1, so a pump with suction to spare
/// is EXACTLY its old curve. The SHAPE between the anchors is a modelling
/// choice, not a published curve: real breakdown curves are steeper near
/// `NPSH3` and pump-specific (Gülich, "Centrifugal Pumps", 3rd ed., §6.2).
///
/// C¹ everywhere, which the network's characteristics must be (DESIGN §3a
/// fork 4): value and slope are both 0 at `σ = 0`.
pub fn cavitation_head_fraction(sigma: f64) -> f64 {
    if sigma <= 0.0 {
        0.0
    } else {
        1.0 - (-CAVITATION_K * sigma * sigma).exp()
    }
}

/// `dφ/dσ` of [`cavitation_head_fraction`]: `2·k·σ·exp(−k·σ²)`, 0 for `σ ≤ 0`.
pub fn cavitation_head_fraction_dsigma(sigma: f64) -> f64 {
    if sigma <= 0.0 {
        0.0
    } else {
        2.0 * CAVITATION_K * sigma * (-CAVITATION_K * sigma * sigma).exp()
    }
}

/// RELAP5's two-phase head degradation multiplier, `(α, M_H)` (M54,
/// docs/DESIGN.md §59): RELAP5/MOD3 Code Manual Vol. I (NUREG/CR-5535-V1),
/// §3.5.4, Table 3.5-3, from the Semiscale and Westinghouse Canada steam-water
/// pump tests. `α` is the vapour's share of the volume.
const TWO_PHASE_HEAD_TABLE: [(f64, f64); 6] = [
    (0.0, 0.0),
    (0.07, 0.0),
    (0.08, 0.74),
    (0.165, 1.0),
    (0.9, 1.0),
    (1.0, 0.0),
];

/// The head a pump loses to the vapour at its inlet, `M_H(α)` in `[0, 1]`, from
/// `α`, the vapour's share of the inlet's VOLUME (M54, docs/DESIGN.md §59).
///
/// RELAP5 degrades a pump's head as `H = H_1φ − M_H(α)·(H_1φ − H_2φ)` (eq.
/// 3.5-67), where `H_2φ` is a fully degraded two-phase curve; this engine takes
/// `H_2φ = 0`, so the pump delivers `(1 − M_H)·H(Q)`. Its table (above) has the
/// pump untouched to 7% vapour, three quarters gone at 8%, all gone from 16.5%
/// to 90%, and back at pure vapour — a fan blowing vapour, whose head in metres
/// makes almost no pressure at a vapour's density.
///
/// **The shape between the table's points is a modelling choice**: the monotone
/// piecewise-cubic Hermite interpolant of Fritsch & Carlson (SIAM J. Numer.
/// Anal. 17(2), 1980), the one scipy calls PCHIP. It passes through every point,
/// does not overshoot between them, and is C¹, which the network's
/// characteristics must be (DESIGN §3a fork 4); the table's straight lines
/// would kink at every point. `α` outside `[0, 1]` is clamped to it.
pub fn two_phase_head_multiplier(void_fraction: f64) -> f64 {
    let table = &TWO_PHASE_HEAD_TABLE;
    let alpha = void_fraction.clamp(0.0, 1.0);
    let last = table.len() - 1;
    let k = (0..last)
        .find(|&k| alpha <= table[k + 1].0)
        .unwrap_or(last - 1);
    let (x0, y0) = table[k];
    let (x1, y1) = table[k + 1];
    let h = x1 - x0;
    let (m0, m1) = (pchip_slope(k), pchip_slope(k + 1));
    // Cubic Hermite on [x0, x1] in t = (α − x0)/h.
    let t = (alpha - x0) / h;
    let t2 = t * t;
    let t3 = t2 * t;
    let value = (2.0 * t3 - 3.0 * t2 + 1.0) * y0
        + (t3 - 2.0 * t2 + t) * h * m0
        + (-2.0 * t3 + 3.0 * t2) * y1
        + (t3 - t2) * h * m1;
    value.clamp(0.0, 1.0)
}

/// The Fritsch–Carlson slope at point `k` of the two-phase head table: zero
/// where the secants either side differ in sign or one is flat, else their
/// weighted harmonic mean; at the ends, the three-point formula held to the
/// end secant's sign and to three times its size (scipy's `PchipInterpolator`).
fn pchip_slope(k: usize) -> f64 {
    let table = &TWO_PHASE_HEAD_TABLE;
    let last = table.len() - 1;
    let width = |i: usize| table[i + 1].0 - table[i].0;
    let secant = |i: usize| (table[i + 1].1 - table[i].1) / width(i);
    let end = |h0: f64, h1: f64, d0: f64, d1: f64| {
        let m = ((2.0 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
        if m.signum() != d0.signum() || d0 == 0.0 {
            0.0
        } else if d0.signum() != d1.signum() && m.abs() > 3.0 * d0.abs() {
            3.0 * d0
        } else {
            m
        }
    };
    if k == 0 {
        return end(width(0), width(1), secant(0), secant(1));
    }
    if k == last {
        return end(
            width(last - 1),
            width(last - 2),
            secant(last - 1),
            secant(last - 2),
        );
    }
    let (d0, d1) = (secant(k - 1), secant(k));
    if d0 == 0.0 || d1 == 0.0 || d0.signum() != d1.signum() {
        return 0.0;
    }
    let (h0, h1) = (width(k - 1), width(k));
    let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
    (w0 + w1) / (w0 / d0 + w1 / d1)
}

/// Series-composable branch characteristic covering every M1 hydraulic
/// element. Each is affine in `Q·|Q|`:  `dp = alpha·Q·|Q| + beta`, with
/// `dp = P_upstream − P_downstream` [Pa], `Q` = volumetric flow [m³/s].
/// `alpha ≥ 0` is the quadratic resistance; `beta` is the pressure offset
/// (elevation head, and the pump's pressure "jump"). Because the form is
/// closed under series composition (`Σalpha, Σbeta`), a pipe and the pump or
/// valve folded into its end compose in **closed form** — the combined branch
/// inverts to `Q(dp)` with no inner scalar solve (see `newton_flow`).
///
/// Regularization note (matters for later cross-fidelity tests): `flow`
/// applies `eps` [Pa] to the *combined* shifted drop `dp − beta`, whereas the
/// standalone `valve_flow` applies `eps` to `dp/rho_rel`. The two agree away
/// from zero but differ within the O(eps) smoothing zone for non-unit SG. The
/// Newton solver only ever uses this type, so it is self-consistent; a future
/// SimpleFlowSolver cross-check near zero flow must account for this (or route
/// through this same type).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadraticBranch {
    /// Quadratic resistance [Pa/(m³/s)²]. `+∞` ⇒ fully closed (flow → 0).
    pub alpha: f64,
    /// Pressure offset [Pa]: static head + pump jump.
    pub beta: f64,
}

impl QuadraticBranch {
    /// Plain pipe: `alpha = k` (Darcy–Weisbach, from `pipe_resistance`),
    /// `beta = elev_head_pa = rho·g·Δz` static head (Δz = downstream − upstream
    /// elevation), so at zero flow a higher downstream sits at lower pressure.
    pub fn pipe(k: f64, elev_head_pa: f64) -> Self {
        Self {
            alpha: k,
            beta: elev_head_pa,
        }
    }

    /// Control valve (ISA): `Q = cv_eff·sqrt(dp/rho_rel)` ⇒
    /// `alpha = rho_rel / cv_eff²`, `beta = 0`. `opening = 0` ⇒ `cv_eff = 0` ⇒
    /// `alpha = +∞` (closed): `flow` then yields exactly 0 by IEEE arithmetic,
    /// never NaN.
    pub fn valve(cv_si: f64, opening: f64, rho_rel: f64) -> Self {
        let cv_eff = cv_si * opening.clamp(0.0, 1.0);
        Self {
            alpha: rho_rel / (cv_eff * cv_eff),
            beta: 0.0,
        }
    }

    /// Centrifugal pump `H(Q) = h0 − a·Q·|Q|`, rise `dP = rho·g·H`. Across the
    /// device `P_out = P_in + rho·g·H`, so its contribution to the series
    /// *drop* is `dp = −rho·g·H = rho·g·a·Q|Q| − rho·g·h0`: `alpha = rho·g·a`
    /// (≥0), `beta = −rho·g·h0` (the negative offset is the pressure jump). A
    /// stopped pump is `stopped_pump`: no head, and a locked rotor's resistance.
    pub fn pump(h0: f64, a: f64, rho: f64, g: f64) -> Self {
        Self {
            alpha: rho * g * a,
            beta: -rho * g * h0,
        }
    }

    /// A stopped centrifugal pump: a locked rotor, no head, a resistance
    /// (C35, docs/DESIGN.md §84). Its loss `ρ·g·k·a·Q|Q|` takes `k` from a
    /// radial pump's complete characteristics — `STOPPED_PUMP_FORWARD` for
    /// flow in the pumping direction, `STOPPED_PUMP_REVERSE` against it —
    /// chosen by the direction the edge last ran (`forward`).
    pub fn stopped_pump(a: f64, rho: f64, g: f64, forward: bool) -> Self {
        let k = if forward {
            STOPPED_PUMP_FORWARD
        } else {
            STOPPED_PUMP_REVERSE
        };
        Self {
            alpha: k * rho * g * a,
            beta: 0.0,
        }
    }

    /// Centrifugal compressor (M59.1, docs/DESIGN.md §64.3): polytropic head
    /// `H_p(Q) = head − a·Q·|Q|` [J/kg] at the suction volume flow `Q`, rise
    /// `dP = m·rho·H_p` with `rho` the SUCTION density and `m` the polytropic
    /// correction (`compressor_multiplier`). The pump's form with `g·h0 → head`
    /// and the multiplier on both terms: `alpha = m·rho·a`, `beta = −m·rho·head`.
    /// A stopped compressor passes `head = 0` and its resistance alone.
    pub fn compressor(head: f64, a: f64, rho: f64, multiplier: f64) -> Self {
        Self {
            alpha: multiplier * rho * a,
            beta: -multiplier * rho * head,
        }
    }

    /// Sharp-edged orifice discharging through an area `a` [m²] into a fluid of
    /// density `rho` [kg/m³] — the leak path's whole characteristic.
    ///
    /// Torricelli through a vena contracta: `Q = Cd·A·√(2·dp/ρ)`, so inverting
    /// to this file's form gives `alpha = ρ/(2·Cd²·A²)` and `beta = 0`.
    ///
    /// **`beta = 0` is structural here, and something depends on it.** The
    /// back-feed refusal (`network::finalize`) needs no tolerance precisely
    /// because `flow`'s sign is `sign(dp − beta)`: with `beta = 0` a leak edge
    /// carries mass inward *iff* the plant side is strictly below `P_ATM`, which
    /// is the physical condition itself rather than a threshold someone picked.
    /// An orifice given an elevation head, or composed in series with a pipe,
    /// would keep that refusal compiling and quietly make it fire at the wrong
    /// pressure — so the orifice edge is this branch ALONE, and
    /// `network::compile_edge` asserts the loader gave it no geometry to fold.
    ///
    /// `a = 0` (a dormant, undamaged leak) ⇒ `alpha = +∞`, which `flow` already
    /// reads as exactly zero flow and `compile_edge`'s `conducts` already reads
    /// as closed. A dormant leak needs no special case anywhere.
    pub fn orifice(a: f64, cd: f64, rho: f64) -> Self {
        Self {
            alpha: rho / (2.0 * cd * cd * a * a),
            beta: 0.0,
        }
    }

    /// Compose two branches in series: resistances and offsets add.
    pub fn in_series(self, other: Self) -> Self {
        Self {
            alpha: self.alpha + other.alpha,
            beta: self.beta + other.beta,
        }
    }

    /// The branch's pressure drop [Pa] at volumetric flow `q` [m³/s]: its own
    /// law, `Δp = alpha·Q·|Q| + beta` — `flow`'s inverse, exactly.
    #[inline]
    pub fn drop_at(&self, q: f64) -> f64 {
        self.alpha * q * q.abs() + self.beta
    }

    /// Volumetric flow from branch pressure drop, C¹-smooth through zero.
    /// Invert `dp − beta = alpha·Q·|Q|` ⇒
    /// `Q = smooth_signed_sqrt(dp − beta, eps)/sqrt(alpha)`.
    /// `alpha = +∞` (closed) ⇒ `Q = 0`.
    #[inline]
    pub fn flow(&self, dp: f64, eps: f64) -> f64 {
        smooth_signed_sqrt(dp - self.beta, eps) / self.alpha.sqrt()
    }

    /// `d(flow)/d(dp)` — the branch conductance `g_e ≥ 0` used in the Jacobian.
    /// `alpha = +∞` ⇒ `0`.
    #[inline]
    pub fn flow_ddp(&self, dp: f64, eps: f64) -> f64 {
        smooth_signed_sqrt_deriv(dp - self.beta, eps) / self.alpha.sqrt()
    }
}

/// The polytropic correction a compressor's rise takes over the incompressible
/// `rho·H` (M59.1, docs/DESIGN.md §64.3), dimensionless, `≥ 1`.
///
/// A polytropic compression from `P₁` through a head `H` [J/kg] reaches
/// `P₂/P₁ = (1 + x)^(1/σ)`, `x = σ·H·ρ₁/P₁`, `σ = (k−1)/k` — the polytropic
/// head relation, `(1/σ)·((P₂/P₁)^σ − 1) = H/(R·T₁·Z₁)` with `Z₁ = 1` and `R`
/// per kilogram (Ostromuhov, arXiv:1103.0524 (2011), eq. 64, read), so
/// `P₂ − P₁ = m·ρ₁·H` with `m = σ·((1 + x)^(1/σ) − 1)/x`, which tends to 1 as
/// `x → 0` (the incompressible fan law). `rho_over_p` is `ρ₁/P₁ = M/(R·T₁)`
/// [s²/m²] for an ideal gas, so `m` depends on the head and the suction
/// temperature and not on the suction pressure. Taken at the SHUTOFF head and
/// applied to the whole curve: exact at zero flow, about 1% low at a design
/// point where the head has fallen a fifth.
pub fn compressor_multiplier(head: f64, rho_over_p: f64, sigma: f64) -> f64 {
    let x = sigma * head * rho_over_p;
    if x > 0.0 {
        // (1 + x)^(1/σ) − 1 through ln_1p/exp_m1: exact at small x.
        sigma * ((x.ln_1p() / sigma).exp_m1()) / x
    } else {
        1.0
    }
}

// ---------------------------------------------------------------------------
// Compressible (gas) valve sizing — IEC 60534-2-1 / ISA-75.01. See
// docs/DESIGN.md §3a forks 4 and 6.
// ---------------------------------------------------------------------------

/// Width of the smoothstep band around the choke point, as a FRACTION of the
/// critical ratio `x_choke`. **Zero, and that is a finding rather than an
/// omission.**
///
/// DESIGN §3a fork 4 shipped choking on the premise that "a choke cap is a kink",
/// which would break this file's C¹ contract, and specified a smoothstep to
/// repair it. **The premise is false for this particular `Y`.** The standard's
/// expansion factor is built so the sizing curve meets the plateau with zero
/// slope: with `Y = 1 − x/(3·x_c)` and `x_s = x` below the choke,
///
/// ```text
/// d(Y·√x_s)/dx |_(x→x_c⁻)  =  −√x_c/(3x_c) + (1 − 1/3)/(2√x_c)  =  0
/// ```
///
/// and above the choke both factors are constant, so the derivative is 0 on that
/// side too. The frozen coefficient inherits it: `α_eff = α·x/(Y²·x_s)` has
/// `dα_eff/dx = 2.25·α/x_c` on **both** sides. Measured: the two one-sided limits
/// agree to round-off (5.6e-17 and 0.0 for the flow; equal to 1e-12 for `α`).
/// So the exact clamp is already C¹ — for the flow *and* for the assembled
/// Jacobian entry, which is the thing fork 4 was actually protecting.
///
/// A blend would therefore buy no continuity while introducing a fabricated
/// numerical parameter that biases the answer (`smooth_min` sits slightly BELOW
/// both arguments inside the band). That is the `cat_oil_ratio` argument, so the
/// shipped value is 0 and the model is exactly the published equation. The
/// parameter survives in the signatures because it is what makes the claim
/// falsifiable: a nonzero band must not move the answer, and C¹ must hold at
/// zero band.
///
/// Only the SECOND derivative jumps at the choke, and Newton needs C¹.
pub const CHOKE_BLEND: f64 = 0.0;

/// Bisection steps in `fold_gas_valve`'s inner solve — a FIXED COUNT, not a
/// tolerance.
///
/// A float-tolerance exit makes the iteration count depend on the iterate, which
/// is a determinism hazard the moment anything about the arithmetic shifts; a
/// fixed count is bit-reproducible by construction (rule 3). It costs nothing
/// anywhere else, because it runs only on a gas VALVE edge.
///
/// **This doc used to claim 60 halvings put the bracket "below 1e-18 of it, i.e.
/// to round-off, so this is exact rather than tight enough". That is true in
/// ABSOLUTE terms and false in relative ones**, and the correction is worth
/// keeping because the difference is where the scheme is weakest. The interval
/// halved is `[0, s_total]`, so the bracket is `s_total·2⁻⁶⁰` regardless of
/// where the root actually sits — and when `α_pipe ≫ α_valve` the root sits
/// many decades below `s_total` (at a ratio of 7e11 it is ~1e-12 of it), so the
/// RELATIVE resolution there is ~1e-6, not 1e-18.
///
/// It remains far more than enough, and that is now measured rather than
/// asserted (`solvers/tests/gas_valve_invariants.rs`): against a root resolved
/// in log space the shipped coefficient deviates by 3.97e-15 worst case over
/// the reachable parameter space, and the gates go green at 40 halvings and
/// fail at 32. The margin on 60 is real; the reasoning offered for it was not.
pub const GAS_VALVE_BISECTIONS: u32 = 60;

/// Ratio of specific heats to the standard's air datum: `F_k = γ/1.40`.
///
/// DERIVED from the slate rather than declared — `γ = cp/cv` with `cv` from
/// `Composition::mixture_cv`, which M5.3 already made phase-conditional. Nothing
/// to invent and nothing to put in a TOML file (DESIGN §3a fork 4).
#[inline]
pub fn specific_heat_ratio_factor(gamma: f64) -> f64 {
    gamma / 1.40
}

/// C¹ smooth minimum: exactly `min(a, b)` outside a band of half-width `w`, and
/// a quadratic blend inside it.
///
/// `min(a,b) − (w − |a−b|)²/(4w)`. Value and slope both match `min` at
/// `|a−b| = w` (the correction and its derivative vanish there), and the slope
/// passes smoothly through ½ at `a = b` instead of jumping 1 → 0. The blend is
/// one-sided-conservative: inside the band the result is slightly BELOW both
/// arguments, never above.
#[inline]
pub fn smooth_min(a: f64, b: f64, w: f64) -> f64 {
    let d = (a - b).abs();
    if d >= w || w <= 0.0 {
        a.min(b)
    } else {
        let slack = w - d;
        a.min(b) - slack * slack / (4.0 * w)
    }
}

/// The sizing pressure-drop ratio and the expansion factor at ratio `x`.
///
/// `x_s = smooth_min(x, x_choke)` and `Y = 1 − x_s/(3·x_choke)`, so `Y` runs from
/// 1 at zero drop to exactly **2/3** at and beyond the choke — the standard's
/// value, and independent of whatever `x_T` produced `x_choke`.
///
/// **The clamp is on `x_s`, which the sizing equation uses INSIDE the square root
/// as well as inside `Y`.** Scaling only `Y` would leave `√Δp` in the flow and
/// produce a model that reads as choked while having no plateau at all
/// (DESIGN §3a fork 6).
#[inline]
pub fn expansion(x: f64, x_choke: f64, blend: f64) -> (f64, f64) {
    // `x >= 0` always (callers pass the magnitude of a drop) and `blend < 1`, so
    // `|x − x_choke| >= x_choke > w` near zero and `x_s = x`: the band is never
    // straddled there and `x_s` cannot go negative.
    let x_s = smooth_min(x, x_choke, blend * x_choke);
    (x_s, 1.0 - x_s / (3.0 * x_choke))
}

/// Volumetric flow [m³/s] through a gas valve ALONE at its own pressure drop `s`
/// [Pa] ≥ 0, from the liquid branch that valve compiles to.
///
/// The standard's mass form is `W = C·N₆·Y·√(x·p₁·ρ₁)`, and `x·p₁ = Δp`
/// identically, so in this workspace's coherent-SI convention it is exactly the
/// liquid valve equation with `Δp` replaced by `x_s·p₁` and multiplied by `Y`:
///
/// ```text
/// Q_gas(s) = Y · Q_liquid(x_s·p_up) = Y · √(x_s·p_up / α_liquid)
/// ```
///
/// **This is why the parameter count stays at one.** `Cv` is the SAME coefficient
/// the standard uses for liquid sizing, so `α_liquid` here is `QuadraticBranch::
/// valve`'s, unchanged, and at `Y = 1` the two expressions coincide bit for bit.
/// A separate "gas Cv" field must not appear (DESIGN §3a fork 4).
#[inline]
pub fn gas_valve_flow(alpha_liquid: f64, s: f64, p_up: f64, x_choke: f64, blend: f64) -> f64 {
    let (x_s, y) = expansion(s / p_up, x_choke, blend);
    y * (x_s * p_up / alpha_liquid).sqrt()
}

/// A spring-loaded PSV's opening at inlet pressure `p_inlet` [Pa].
///
/// Shut at or below `set_pressure`, fully open at `set_pressure + accumulation`,
/// and a cubic smoothstep `t²(3 − 2t)` in between — whose derivative vanishes at
/// both ends, so the characteristic is C¹ where it meets both limits and this
/// file's contract survives an element whose area moves.
///
/// **Memoryless, and that is the whole design** (docs/DESIGN.md §3a fork 5). The
/// opening is a pure function of one pressure: no state, no tick history, no
/// tuning constants. A real PSV recloses BELOW its set pressure (blowdown
/// hysteresis) and can chatter; both need element state, and element state is
/// what turns a characteristic into a controller — which is the subsystem M5
/// declines to open. Given up deliberately, not overlooked.
///
/// It is the plant state, not the operator, that moves this — which makes it the
/// first element in the project whose area depends on the solve. It costs no new
/// machinery: M5.2 already recompiles every edge at every iterate, so an opening
/// read off the current pressure is exactly what that loop was built to carry.
#[inline]
pub fn relief_opening(p_inlet: f64, set_pressure: f64, accumulation: f64) -> f64 {
    if !accumulation.is_finite() || accumulation <= 0.0 {
        // Degenerate band: a step at the set pressure. Guarded rather than
        // permitted — the loader refuses it — so this is a floor, not a mode.
        return if p_inlet > set_pressure { 1.0 } else { 0.0 };
    }
    let t = ((p_inlet - set_pressure) / accumulation).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `d(opening)/d(p_inlet)` [1/Pa] of [`relief_opening`]: `6·t·(1 − t)/accumulation`.
///
/// **Exactly `0.0` outside the band**, because the smoothstep meets both limits
/// with a vanishing slope and `t` is clamped before it is used. That is what keeps
/// a plant whose PSV never lifts bit-identical to the solver before M26: the term
/// this feeds is skipped when it is zero (docs/DESIGN.md §30 fork 3).
///
/// Newton needs it because the opening is frozen into the compiled branch, so
/// the branch's own `flow_ddp` holds the opening fixed. On a vessel at a long
/// timestep the missing "opens wider" share is as large as everything else
/// holding the vessel, and leaving it out makes each Newton step overshoot by
/// about a whole step (§30, ledger row A14).
#[inline]
pub fn relief_opening_slope(p_inlet: f64, set_pressure: f64, accumulation: f64) -> f64 {
    if !accumulation.is_finite() || accumulation <= 0.0 {
        // The degenerate step has no derivative to offer; the loader refuses it.
        return 0.0;
    }
    let t = ((p_inlet - set_pressure) / accumulation).clamp(0.0, 1.0);
    6.0 * t * (1.0 - t) / accumulation
}

/// A check valve's opening at forward drive `drive` [Pa] across its branch (M30,
/// docs/DESIGN.md §33).
///
/// The relief valve's curve with its set point at zero: shut at or below no
/// forward drive, full lift at `full_open`, the cubic smoothstep between. One
/// shape for both pressure-actuated discs, so the two cannot drift apart in the
/// part that keeps this file's C¹ contract.
#[inline]
pub fn check_opening(drive: f64, full_open: f64) -> f64 {
    relief_opening(drive, 0.0, full_open)
}

/// `d(opening)/d(drive)` [1/Pa] of [`check_opening`]. Exactly `0.0` outside the
/// band, as [`relief_opening_slope`] is.
#[inline]
pub fn check_opening_slope(drive: f64, full_open: f64) -> f64 {
    relief_opening_slope(drive, 0.0, full_open)
}

/// About where `fold_gas_valve`'s `g(s)` meets `s_total`, and how far from there
/// its value is clear of rounding [Pa]; `None` where the numbers are too large
/// or small for the bound on rounding to hold. Only a place to look: the
/// bisection's answer does not depend on it (`replay`).
///
/// Unblended, `α_pipe·Q² = r·p₁·x_s·Y²` with `r = α_pipe/α_valve`: a cubic in
/// `s` up to the choke and flat past it, so `g` is concave and Newton's method
/// climbs to the root from `s_total/(1 + r)`, which is below it (`Y ≤ 1`).
fn gas_valve_share_near(
    alpha_pipe: f64,
    alpha_valve: f64,
    s_total: f64,
    p_up: f64,
    x_choke: f64,
) -> Option<(f64, f64)> {
    let ordinary = |v: f64| (1e-60..=1e60).contains(&v);
    let ratio = alpha_pipe / alpha_valve;
    // A pipe that loses nothing leaves the valve the whole drop: a root too.
    if ![alpha_valve, s_total, p_up, x_choke]
        .into_iter()
        .all(ordinary)
        || !(ratio == 0.0 || ordinary(ratio))
    {
        return None;
    }
    let choke = x_choke * p_up;
    let mut s = s_total / (1.0 + ratio);
    let mut slope = 1.0;
    for _ in 0..12 {
        let u = (s / choke).min(1.0);
        let y = 1.0 - u / 3.0;
        // d(u·Y²)/du = Y·(1 − u).
        slope = 1.0 + ratio * y * (1.0 - u);
        let step = (s_total - s - ratio * choke * u * y * y) / slope;
        s += step;
        // Newton squares its error: this step was the last that matters.
        if step.abs() <= 1e-9 * s {
            break;
        }
    }
    Some((s, 2.0 * PAST_ROUNDING * s_total / slope))
}

/// Fold a gas valve into the pipe it discharges through, as ONE
/// `QuadraticBranch` whose valve resistance is frozen at the current iterate.
///
/// **Why a fold needs an inner solve here and nowhere else in this project.**
/// Every other element is affine in `Q·|Q|`, so a series composition is `Σα, Σβ`
/// and inverts in closed form. The gas valve is not: `Y` and the choke clamp
/// depend on `x = Δp_valve/p₁`, the valve's OWN share of the drop, and a compiled
/// edge only knows the drop across the whole folded branch. The valve's share is
/// therefore the root of
///
/// ```text
/// g(s) = s + α_pipe·Q_gas(s)²  =  |dp − β| ,     s ∈ [0, |dp − β|]
/// ```
///
/// `g(0) = 0`, `g(S) ≥ S`, and `g` is strictly increasing (the `s` term alone is,
/// and `Q_gas` is non-decreasing once the choke is smoothed), so the root exists,
/// is unique, and bisection is unconditionally robust — no failure mode to report
/// and no divergence to diagnose. That is what makes an inner solve acceptable
/// here (DESIGN §3a fork 6).
///
/// Two alternatives were rejected in the note rather than discovered in code:
/// attributing the WHOLE branch drop to the valve applies a valve's `x_T` to a
/// pipe's friction, and taking `x` from one unchoked predictor pass converges to
/// a fixed point that is not the ISA solution at all — silently, since the
/// pressures stop moving and the solver reports convergence.
///
/// The result is exact rather than a secant fit: with
/// `α_eff = α_liquid·x/(Y²·x_s)` one has `α_eff·Q_gas(s)² = s` identically, so
/// `(α_pipe + α_eff)·Q² = s + α_pipe·Q² = S` and the returned branch's own
/// `flow(dp)` reproduces `Q_gas` — modulo `eps_dp`, which every branch in the
/// project already carries. That identity is asserted rather than trusted, since
/// every downstream reader consumes the BRANCH and not this function.
pub fn fold_gas_valve(
    pipe: QuadraticBranch,
    valve: QuadraticBranch,
    dp: f64,
    p_up: f64,
    x_choke: f64,
    blend: f64,
) -> QuadraticBranch {
    // A closed valve is α = +∞ and stays that way: `flow` yields exactly 0 by
    // IEEE arithmetic, and there is no drop to split.
    if !valve.alpha.is_finite() || valve.alpha <= 0.0 || !p_up.is_finite() || p_up <= 0.0 {
        return pipe.in_series(valve);
    }
    let s_total = (dp - pipe.beta).abs();
    if !s_total.is_finite() || s_total <= 0.0 {
        // Zero net drop: `x → 0`, so `x_s = x`, `Y = 1` and the valve degenerates
        // to its liquid self. Taking the limit rather than bisecting on an empty
        // interval also keeps the `x_s = 0` division below unreachable.
        return pipe.in_series(valve);
    }

    let g = |s: f64| s + pipe.alpha * gas_valve_flow(valve.alpha, s, p_up, x_choke, blend).powi(2);
    // The fixed bisection's own bits, its far midpoints answered by comparison
    // (`replay`).
    let known = gas_valve_share_near(pipe.alpha, valve.alpha, s_total, p_up, x_choke)
        .map_or(Known::NOTHING, |(guess, reach)| {
            Known::round(guess, reach, s_total, g)
        });
    let (lo, hi) = bisect((0.0, s_total), GAS_VALVE_BISECTIONS, known, |s| {
        g(s) < s_total
    });
    let s = 0.5 * (lo + hi);

    let (x_s, y) = expansion(s / p_up, x_choke, blend);
    // `x/x_s = s/(x_s·p_up)`, which is exactly 1 below the choke and grows in
    // proportion to the drop above it — the plateau, written as a coefficient.
    // Guarded at `x_s = 0` only for completeness: `s > 0` there implies `x_s > 0`.
    let ratio = if x_s > 0.0 { s / (x_s * p_up) } else { 1.0 };
    let alpha_eff = valve.alpha * ratio / (y * y);
    pipe.in_series(QuadraticBranch {
        alpha: alpha_eff,
        beta: 0.0,
    })
}

// ---------------------------------------------------------------------------
// Compressible (gas) leak orifice — the isentropic nozzle law (M37,
// docs/DESIGN.md §41).
// ---------------------------------------------------------------------------

/// The isentropic critical pressure-DROP ratio `x* = 1 − (2/(γ+1))^(γ/(γ−1))`:
/// the drop, as a fraction of the absolute upstream pressure, at which an ideal
/// nozzle chokes (the throat reaches sonic velocity). 0.4717 for `γ = 1.4`.
///
/// Derived, not declared: the textbook result for isentropic flow of a perfect
/// gas through a converging nozzle (Saint-Venant and Wantzel's law), with `γ`
/// taken from the slate as `fold_gas_service` takes it. Nothing to invent and
/// nothing in a TOML file.
#[inline]
pub fn isentropic_critical_drop_ratio(gamma: f64) -> f64 {
    // `−expm1(ln(r*))`: exact to round-off at every γ, including γ → 1⁺.
    -((gamma / (gamma - 1.0)) * (2.0 / (gamma + 1.0)).ln()).exp_m1()
}

/// The isentropic flow function `ψ(x) = γ/(γ−1)·(r^(2/γ) − r^((γ+1)/γ))`,
/// `r = 1 − x`, with `x` clamped at the choke `x*` — so that the mass flow of a
/// gas through a nozzle of effective area `Cd·A` from upstream state `(p, ρ)` is
///
/// ```text
/// ṁ = Cd·A·√(2·ρ·p·ψ(x))        (Saint-Venant–Wantzel; choked for x ≥ x*)
/// ```
///
/// **`ψ(x) → x` as `x → 0`**, which is Torricelli: `Cd·A·√(2·ρ·Δp)`. **And `ψ` has
/// zero slope at `x*`** — the unclamped `ψ` is MAXIMAL there, which is what makes
/// the throat sonic — so the clamp meets the plateau with no kink, and the
/// element is C¹ through the choke with no blend at all (the property
/// `CHOKE_BLEND` documents for the valve's `Y`, holding here for the same kind of
/// reason).
///
/// Computed as `e^{b·L}·expm1((a−b)·L)`, `L = ln(1 − x)`, `a = 2/γ`,
/// `b = (γ+1)/γ`, rather than as the difference of two powers: near `x = 0` both
/// powers are ≈ 1 and their difference would cancel to noise, which is exactly
/// the small-leak regime this function must reduce to Torricelli in.
#[inline]
pub fn isentropic_flow_function(x: f64, gamma: f64) -> f64 {
    let x_s = x.min(isentropic_critical_drop_ratio(gamma));
    let log_r = (-x_s).ln_1p();
    let a = 2.0 / gamma;
    let b = (gamma + 1.0) / gamma;
    gamma / (gamma - 1.0) * (b * log_r).exp() * ((a - b) * log_r).exp_m1()
}

/// A leak orifice in GAS service, as the branch `compile_edge` hands the solvers:
/// its liquid branch (`QuadraticBranch::orifice`, Torricelli) with an effective
/// resistance that reproduces the isentropic nozzle law at drop `dp`.
///
/// `Q = √(dp/α_eff)` must equal `ṁ/ρ` with `ṁ` from [`isentropic_flow_function`],
/// so `α_eff = α_liquid · x/ψ(x)`, `x = |dp|/p_up`. Below the choke `x/ψ` is a
/// compressibility correction that rises from exactly 1; above it `ψ` is the
/// plateau and `α_eff` grows in proportion to the drop — the mass flow stops
/// rising with the drop and rises only with the upstream state.
///
/// **Two properties the back-feed refusal (`network::finalize`) relies on are
/// kept by construction**: `beta = 0`, and the flow keeps the sign of `dp`
/// (`α_eff > 0` scales the magnitude only). **A dormant hole stays closed**:
/// `α_liquid = +∞` is returned untouched, before anything else is read. **A zero
/// drop is the liquid branch bit for bit**: the `x → 0` limit, taken rather than
/// evaluated as `0/0`.
///
/// `p_up` is the UPWIND absolute pressure and `rho` the upwind density
/// (`compile_edge` already evaluates it there), i.e. the stagnation state of
/// whichever end the gas leaves. The Jacobian freezes `α_eff` at the iterate, as
/// it does a gas valve's (`docs/DEFERRED.md` A18).
pub fn gas_orifice(liquid: QuadraticBranch, dp: f64, p_up: f64, gamma: f64) -> QuadraticBranch {
    if !liquid.alpha.is_finite() || liquid.alpha <= 0.0 || !p_up.is_finite() || p_up <= 0.0 {
        return liquid;
    }
    let x = dp.abs() / p_up;
    if !x.is_finite() || x <= 0.0 {
        return liquid;
    }
    // `ψ > 0` for every `x > 0` and `γ > 1` (both factors are positive). A
    // degenerate `γ` gives a non-finite or non-positive `α_eff`, which the caller
    // (`compile_edge`) refuses by name rather than handing to a solver.
    QuadraticBranch {
        alpha: liquid.alpha * (x / isentropic_flow_function(x, gamma)),
        beta: 0.0,
    }
}

/// Leung's ω-method mass flux at a throat pressure ratio `eta = P/P₀`,
/// normalised by `√(P₀/v₀)` (Leung, *AIChE J.* 32 (1986) 1743; API 520 Part I,
/// Annex C; M62.4d, docs/DESIGN.md §67.15):
///
/// ```text
///   g(η) = √(2·[(1 − η_s) + ω·η_s·ln(η_s/η) − (ω − 1)·(η_s − η)]) / (ω·(η_s/η − 1) + 1)
/// ```
///
/// the liquid's Bernoulli from `P₀` to where it boils, `η_s = P_s/P₀`, and the
/// ω equation of state `v/v_s = ω·(P_s/P − 1) + 1` below it: `√(2∫v dP)/v` at
/// the throat. Above `η_s` the stream is liquid, `g = √(2·(1 − η))`. A non-finite
/// or non-positive ratio, or an argument whose square root would be negative
/// (past where the expansion has no flow), is zero flux.
pub fn omega_flux(eta: f64, eta_s: f64, omega: f64) -> f64 {
    if !eta.is_finite() || eta <= 0.0 {
        return 0.0;
    }
    if eta >= eta_s {
        return (2.0 * (1.0 - eta)).max(0.0).sqrt();
    }
    let work = (1.0 - eta_s) + omega * eta_s * (eta_s / eta).ln() - (omega - 1.0) * (eta_s - eta);
    let volume = omega * (eta_s / eta - 1.0) + 1.0;
    // NaN fails both tests, so it is zero flux too.
    if work.is_nan() || volume.is_nan() || work <= 0.0 || volume <= 0.0 {
        return 0.0;
    }
    (2.0 * work).sqrt() / volume
}

/// Golden-section halvings of `omega_critical_ratio`'s bracket: 0.618⁸⁰ is
/// 2e-17, below an `f64`'s spacing on `(0, 1]`.
const OMEGA_CRITICAL_ITERATIONS: u32 = 80;

/// The critical pressure ratio `η_c` of Leung's ω jet: where `omega_flux` is
/// greatest on `(0, η_s]` — the throat a falling downstream pressure chokes
/// at. Found by golden-section search (Kiefer 1953; `g` is unimodal there), not
/// by Annex C's transcendental equations, which are its stationarity
/// condition: the maximum is a number either way, and the search needs no
/// separate equation for each inlet. At `ω = 1`, `η_s = 1` (an isothermal ideal
/// gas) it is `e^{−1/2}`.
pub fn omega_critical_ratio(eta_s: f64, omega: f64) -> f64 {
    let golden = 0.5 * (5.0_f64.sqrt() - 1.0);
    let (mut low, mut high) = (1e-12 * eta_s, eta_s);
    let mut left = high - golden * (high - low);
    let mut right = low + golden * (high - low);
    let (mut f_left, mut f_right) = (
        omega_flux(left, eta_s, omega),
        omega_flux(right, eta_s, omega),
    );
    for _ in 0..OMEGA_CRITICAL_ITERATIONS {
        if f_left < f_right {
            low = left;
            left = right;
            f_left = f_right;
            right = low + golden * (high - low);
            f_right = omega_flux(right, eta_s, omega);
        } else {
            high = right;
            right = left;
            f_right = f_left;
            left = high - golden * (high - low);
            f_left = omega_flux(left, eta_s, omega);
        }
    }
    0.5 * (low + high)
}

/// A leak orifice whose stream boils through it, as the branch `compile_edge`
/// hands the solvers (M62.4d, docs/DESIGN.md §67.15): its liquid branch
/// (`QuadraticBranch::orifice` at the upwind mixture density, Torricelli) with
/// an effective resistance that reproduces Leung's ω jet at drop `dp`.
///
/// The jet's flux at the throat `η_t = max(η_a, η_c)` — `η_a = 1 − |dp|/p_up`,
/// the downstream's ratio, and `η_c` where it chokes (`omega_critical_ratio`) —
/// against Torricelli's at the same drop, `r = g(η_t)/√(2·(1 − η_a))`, so
/// `α_eff = α/r²`: exactly the liquid branch while the stream stays liquid to
/// the downstream (`η_a ≥ η_s`). Like `gas_orifice`: `beta = 0` and the flow's
/// sign are kept, a dormant hole (`α = +∞`) and a zero drop return the liquid
/// branch untouched, and the Jacobian freezes `α_eff` at the iterate.
pub fn flashing_orifice(
    liquid: QuadraticBranch,
    dp: f64,
    p_up: f64,
    eta_s: f64,
    omega: f64,
) -> QuadraticBranch {
    if !liquid.alpha.is_finite() || liquid.alpha <= 0.0 || !p_up.is_finite() || p_up <= 0.0 {
        return liquid;
    }
    let drop = dp.abs() / p_up;
    if !drop.is_finite() || drop <= 0.0 {
        return liquid;
    }
    let eta_a = (1.0 - drop).max(0.0);
    if eta_a >= eta_s {
        return liquid;
    }
    let throat = eta_a.max(omega_critical_ratio(eta_s, omega));
    let ratio = omega_flux(throat, eta_s, omega) / (2.0 * drop).sqrt();
    QuadraticBranch {
        alpha: liquid.alpha / (ratio * ratio),
        beta: 0.0,
    }
}

/// The half-width of the band, as a share of a valve's inlet pressure [-],
/// across which a subcooled stream's start of boiling in the valve is rounded
/// (`flashing_valve_flux`, M62.6c, docs/DESIGN.md §67.20).
///
/// **A CONVERGENCE AID, measured, not physics.** Where a subcooled stream starts
/// to boil in a valve its flux turns a corner — the liquid's `√u` meets the ω
/// jet with a smaller slope, flat at once where the jet chokes at its bubble
/// pressure (high subcooling) — and a flow solve whose root sits near that
/// corner stalls, every step's merit flat (§67.20). Rounded over this band the
/// flux is C¹, and moves nowhere outside it.
pub const FLASHING_ONSET_BAND: f64 = 0.02;

/// A valve's normalised flux `G(u) = Q·√(α_v/P₀)` at a drop `u = s/P₀` [-]
/// (M62.6c, docs/DESIGN.md §67.20): the liquid's `√u` below the drop
/// `u_b = 1 − η_s` where its stream starts to boil, Leung's jet above it,
/// `g(max(1 − u, η_c))/√2` — the same function, `omega_flux` being the
/// liquid's Bernoulli above `η_s` — and on `[u_b − w, u_b + w]`, `w` the band
/// (`FLASHING_ONSET_BAND`, narrowed to `u_b/2` near zero drop), a cubic Hermite
/// from the liquid's value and slope to the jet's: C¹ at both ends, monotone by
/// Fritsch and Carlson's condition (*SIAM J. Numer. Anal.* 17 (1980) 238), its
/// two slopes scaled to `α² + β² ≤ 9` where they would not be. An inlet already
/// boiling (`η_s = 1`) has no corner and no band.
pub fn flashing_valve_flux(u: f64, eta_s: f64, omega: f64, eta_c: f64) -> f64 {
    let jet = |u: f64| omega_flux((1.0 - u).max(0.0).max(eta_c), eta_s, omega) / 2f64.sqrt();
    let onset = 1.0 - eta_s;
    let half = FLASHING_ONSET_BAND.min(0.5 * onset);
    if half <= 0.0 || u <= onset - half || u >= onset + half {
        return jet(u);
    }
    let (a, b) = (onset - half, onset + half);
    let h = b - a;
    let (y0, y1) = (a.sqrt(), jet(b));
    let d = 1e-3 * half;
    let mut m0 = 0.5 / a.sqrt();
    let mut m1 = (jet(b + d) - jet(b - d)) / (2.0 * d);
    let secant = (y1 - y0) / h;
    if secant > 0.0 {
        let (alpha, beta) = (m0 / secant, m1 / secant);
        let size = alpha * alpha + beta * beta;
        if size > 9.0 {
            let scale = 3.0 / size.sqrt();
            m0 *= scale;
            m1 *= scale;
        }
    }
    let t = (u - a) / h;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * y0
        + (t3 - 2.0 * t2 + t) * h * m0
        + (-2.0 * t3 + 3.0 * t2) * y1
        + (t3 - t2) * h * m1
}

/// A valve whose stream boils across it, composed with the pipe it discharges
/// through (M62.6b, docs/DESIGN.md §67.19): Leung's ω jet — the burst hole's
/// law, `flashing_orifice` — on the valve's OWN share of the drop.
///
/// `fold_gas_valve`'s arrangement, and for its reason: the jet depends on the
/// valve's drop as a share of its inlet pressure, and a compiled edge knows only
/// the drop across the whole folded branch. The valve's share `s` is the root of
///
/// ```text
/// g(s) = s + α_pipe·Q_v(s)²  =  |dp − β| ,   Q_v(s) = √(s/α_v)·r(s)
/// ```
///
/// `r(s) = G(u)/√u`, `u = s/p_up`, the valve's flux over the liquid law's at
/// that drop (`flashing_valve_flux`: the jet, its onset rounded on a subcooled
/// inlet, M62.6c) — exactly 1 while the stream stays liquid through the valve
/// short of the onset's band. `Q_v` is non-decreasing in `s` (it rises to the
/// choke and holds there; the rounding is monotone), so `g` is strictly
/// increasing and bisection finds the one root. The returned branch is
/// `α_eff = α_v/r²` in series with the pipe, which reproduces `Q_v` at the
/// root: a valve whose stream stays liquid through it, short of the band, is
/// the liquid fold, bit for bit.
///
/// `η_c` is found once, outside the bisection (`omega_critical_ratio` is a
/// search of its own). A closed valve and a zero drop return the liquid fold.
pub fn fold_flashing_valve(
    pipe: QuadraticBranch,
    valve: QuadraticBranch,
    dp: f64,
    p_up: f64,
    eta_s: f64,
    omega: f64,
) -> QuadraticBranch {
    if !valve.alpha.is_finite() || valve.alpha <= 0.0 || !p_up.is_finite() || p_up <= 0.0 {
        return pipe.in_series(valve);
    }
    let s_total = (dp - pipe.beta).abs();
    if !s_total.is_finite() || s_total <= 0.0 {
        return pipe.in_series(valve);
    }
    let eta_c = omega_critical_ratio(eta_s, omega);
    // Short of the onset's band the stream is liquid through the valve.
    let liquid_to = (1.0 - eta_s) - FLASHING_ONSET_BAND.min(0.5 * (1.0 - eta_s)).max(0.0);
    // The valve's flux over the liquid law's at a valve drop `s`.
    let ratio = |s: f64| -> f64 {
        let drop = s / p_up;
        if drop <= 0.0 || drop <= liquid_to {
            return 1.0;
        }
        flashing_valve_flux(drop, eta_s, omega, eta_c) / drop.sqrt()
    };
    let g = |s: f64| {
        let r = ratio(s);
        s + pipe.alpha * (s / valve.alpha) * r * r
    };
    let (mut lo, mut hi) = (0.0f64, s_total);
    for _ in 0..GAS_VALVE_BISECTIONS {
        let mid = 0.5 * (lo + hi);
        if g(mid) < s_total {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let r = ratio(0.5 * (lo + hi));
    if r == 1.0 {
        return pipe.in_series(valve);
    }
    pipe.in_series(QuadraticBranch {
        alpha: valve.alpha / (r * r),
        beta: 0.0,
    })
}

/// A valve whose stream arrives ALL VAPOUR on a plant that boils — steam —
/// composed with the pipe it discharges through (M63.3, docs/DESIGN.md §68.3):
/// the vapour an ideal gas of heat-capacity ratio `γ` through the valve.
///
/// - **`x_t = Some`**: the valve's own pressure differential ratio factor, the
///   ISA/IEC 60534-2-1 gas law a gas valve runs (`fold_gas_valve`, choked at
///   `F_k·x_T`) — the valve's pressure recovery in it: a globe valve's
///   `x_T ≈ 0.7` chokes at a LARGER drop than a nozzle and passes more.
/// - **`x_t = None`**: an ideal converging nozzle on the valve's share of the
///   drop, Saint-Venant–Wantzel (`fold_nozzle_valve`).
///
/// Until M63.3 such a valve ran Leung's ω jet on two isenthalpic flashes, an
/// isothermal gas (`ω = 1`), 9 % under the isentropic nozzle at `γ = 1.30`
/// (ledger row B67).
pub fn fold_vapour_valve(
    pipe: QuadraticBranch,
    valve: QuadraticBranch,
    dp: f64,
    p_up: f64,
    gamma: f64,
    x_t: Option<f64>,
) -> QuadraticBranch {
    match x_t {
        Some(x_t) => fold_gas_valve(
            pipe,
            valve,
            dp,
            p_up,
            specific_heat_ratio_factor(gamma) * x_t,
            CHOKE_BLEND,
        ),
        None => fold_nozzle_valve(pipe, valve, dp, p_up, gamma),
    }
}

/// An ideal converging nozzle on a valve's own share `s` of its branch's drop
/// (M63.3, docs/DESIGN.md §68.3): the valve's liquid law scaled, as
/// `gas_orifice` scales a hole's, by `r(s) = √(ψ(u)/u)`, `u = s/p_up` and `ψ`
/// the isentropic flow function — `ṁ = √(2ρ₀·P₀·ψ(u))` against the liquid
/// law's `√(2ρ₀·Δp)` at the same drop (Saint-Venant–Wantzel).
///
/// `fold_flashing_valve`'s arrangement, and for its reason: `ψ` reads the
/// valve's own share, the root of `g(s) = s + α_pipe·(s/α_v)·r(s)² = |dp − β|`.
/// `(s/α_v)·r² = ψ(u)·p_up/α_v` is non-decreasing (`ψ` rises to the choke and
/// is clamped flat past it, with zero slope there — C¹), so `g` is strictly
/// increasing and bisection finds its one root. `ψ(u) → u` as `u → 0`, so a
/// small drop is the liquid law; a closed valve and a zero drop return the
/// liquid fold.
pub fn fold_nozzle_valve(
    pipe: QuadraticBranch,
    valve: QuadraticBranch,
    dp: f64,
    p_up: f64,
    gamma: f64,
) -> QuadraticBranch {
    if !valve.alpha.is_finite() || valve.alpha <= 0.0 || !p_up.is_finite() || p_up <= 0.0 {
        return pipe.in_series(valve);
    }
    let s_total = (dp - pipe.beta).abs();
    if !s_total.is_finite() || s_total <= 0.0 {
        return pipe.in_series(valve);
    }
    // The valve's flux over the liquid law's, squared, at a valve drop `s`.
    let ratio_squared = |s: f64| -> f64 {
        let drop = s / p_up;
        if drop <= 0.0 {
            return 1.0;
        }
        isentropic_flow_function(drop, gamma) / drop
    };
    let g = |s: f64| s + pipe.alpha * (s / valve.alpha) * ratio_squared(s);
    let (mut lo, mut hi) = (0.0f64, s_total);
    for _ in 0..GAS_VALVE_BISECTIONS {
        let mid = 0.5 * (lo + hi);
        if g(mid) < s_total {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    pipe.in_series(QuadraticBranch {
        alpha: valve.alpha / ratio_squared(0.5 * (lo + hi)),
        beta: 0.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    /// `fold_gas_valve` to the bit against the 60 halvings it is defined by,
    /// each evaluated: valves far open to all but shut, deep choke to a sliver
    /// of a drop, a head in the pipe, blended or not.
    #[test]
    fn the_folded_valve_is_the_plain_bisections_bits() {
        let plain = |pipe: QuadraticBranch, valve: QuadraticBranch, dp: f64, p: f64, c: f64, w| {
            let total = (dp - pipe.beta).abs();
            let g = |s: f64| s + pipe.alpha * gas_valve_flow(valve.alpha, s, p, c, w).powi(2);
            let (mut lo, mut hi) = (0.0, total);
            for _ in 0..GAS_VALVE_BISECTIONS {
                let mid = 0.5 * (lo + hi);
                if g(mid) < total {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let s = 0.5 * (lo + hi);
            let (x_s, y) = expansion(s / p, c, w);
            let ratio = if x_s > 0.0 { s / (x_s * p) } else { 1.0 };
            valve.alpha * ratio / (y * y) + pipe.alpha
        };
        let mut checked = 0;
        for i in 0..40_000_u32 {
            // Low-discrepancy points (Weyl) over the decades.
            let at = |step: f64| (f64::from(i) * step).fract();
            let pipe = QuadraticBranch {
                alpha: if i % 97 == 0 {
                    0.0
                } else {
                    10f64.powf(2.0 + 10.0 * at(0.618_034))
                },
                beta: if i % 3 == 0 {
                    2e4 * (at(0.302_776) - 0.5)
                } else {
                    0.0
                },
            };
            let valve = QuadraticBranch {
                alpha: 10f64.powf(2.0 + 14.0 * at(0.414_214)),
                beta: 0.0,
            };
            let p_up = 10f64.powf(4.0 + 3.5 * at(0.732_051));
            let dp = p_up * 10f64.powf(-9.0 * at(0.236_068)) * if i % 2 == 0 { 1.0 } else { -1.0 };
            let blend = if i % 5 == 0 { 0.1 } else { 0.0 };
            let choke = 0.3 + 0.55 * at(0.645_751);
            let folded = fold_gas_valve(pipe, valve, dp, p_up, choke, blend).alpha;
            let expected = plain(pipe, valve, dp, p_up, choke, blend);
            // In series the pipe's share is added first or last: the same sum.
            assert_eq!(folded.to_bits(), expected.to_bits(), "case {i}");
            checked += 1;
        }
        assert_eq!(checked, 40_000);
    }

    /// **A valve whose stream stays liquid through it is the liquid fold, bit
    /// for bit** (M62.6b, docs/DESIGN.md §67.19): its drop never takes it under
    /// the pressure it boils at, so the jet's ratio is exactly 1.
    #[test]
    fn a_valve_whose_stream_stays_liquid_is_the_liquid_fold_bit_for_bit() {
        let pipe = QuadraticBranch::pipe(1.0e3, 2.0e3);
        let valve = QuadraticBranch {
            alpha: 5.0e3,
            beta: 0.0,
        };
        let folded = fold_flashing_valve(pipe, valve, 2.0e5, 10.0e5, 0.3, 5.0);
        let liquid = pipe.in_series(valve);
        assert_eq!(folded.alpha, liquid.alpha);
        assert_eq!(folded.beta, liquid.beta);
        // A closed valve stays closed.
        let shut = QuadraticBranch {
            alpha: f64::INFINITY,
            beta: 0.0,
        };
        assert_eq!(
            fold_flashing_valve(pipe, shut, 6.0e5, 10.0e5, 1.0, 1.0).alpha,
            f64::INFINITY
        );
    }

    /// **The folded valve is Leung's jet on its own share of the drop**: the
    /// branch's flow, the pipe taking `α_p·Q²` of the drive, leaves the valve
    /// a drop `s` at which `Q = √(s/α_v)·r(s)`, `r` the jet's flux over the
    /// liquid law's there — computed here from `omega_flux` directly.
    #[test]
    fn the_folded_valve_is_the_jet_on_its_own_share() {
        let (p_up, eta_s, omega) = (10.0e5, 1.0, 1.0);
        let pipe = QuadraticBranch::pipe(4.0e3, 0.0);
        let valve = QuadraticBranch {
            alpha: 6.0e3,
            beta: 0.0,
        };
        for dp in [0.5e5, 2.0e5, 4.0e5, 6.0e5, 9.0e5] {
            let q = fold_flashing_valve(pipe, valve, dp, p_up, eta_s, omega).flow(dp, 0.0);
            let s = dp - pipe.alpha * q * q;
            let drop = s / p_up;
            let throat = (1.0 - drop).max(omega_critical_ratio(eta_s, omega));
            let r = omega_flux(throat, eta_s, omega) / (2.0 * drop).sqrt();
            assert_relative_eq!(q, (s / valve.alpha).sqrt() * r, max_relative = 1e-9);
        }
    }

    /// **Past its choke a steam valve passes no more**: all vapour on the ω
    /// law (`ω = 1`, `η_s = 1`, an isothermal ideal gas), no pipe, the flow at
    /// every drop past `1 − e^{−1/2}` of the inlet pressure is the choked
    /// `e^{−1/2}·√(P₀/(2α_v))` — and below the choke it is less.
    #[test]
    fn past_its_choke_a_steam_valve_passes_no_more() {
        let p_up = 10.0e5;
        let none = QuadraticBranch::pipe(0.0, 0.0);
        let valve = QuadraticBranch {
            alpha: 6.0e3,
            beta: 0.0,
        };
        let choked = (-0.5f64).exp() * (p_up / (2.0 * valve.alpha)).sqrt();
        for dp in [4.5e5, 6.0e5, 9.0e5] {
            let q = fold_flashing_valve(none, valve, dp, p_up, 1.0, 1.0).flow(dp, 0.0);
            assert_relative_eq!(q, choked, max_relative = 1e-7);
        }
        let below = fold_flashing_valve(none, valve, 2.0e5, p_up, 1.0, 1.0).flow(2.0e5, 0.0);
        assert!(below < choked * (1.0 - 1e-3), "{below} against {choked}");
    }

    /// The valve's subcooled inlets the onset's rounding is gated on: a high
    /// subcooling that chokes at its bubble pressure at once (`η_c = η_s`, the
    /// flashing rundown's naphtha), a low one, and one so near boiling its band
    /// narrows to half its onset — `(η_s, ω)`.
    const SUBCOOLED: [(f64, f64); 3] = [(0.704, 28.9), (0.93, 4.0), (0.985, 2.0)];

    /// **The rounded onset moves nothing outside its band** (M62.6c,
    /// docs/DESIGN.md §67.20): below it the liquid's `√u`, above it the jet's
    /// flux, both to rounding.
    #[test]
    fn the_rounded_onset_moves_nothing_outside_its_band() {
        for (eta_s, omega) in SUBCOOLED {
            let eta_c = omega_critical_ratio(eta_s, omega);
            let onset = 1.0 - eta_s;
            let half = FLASHING_ONSET_BAND.min(0.5 * onset);
            for u in [0.2 * onset, onset - 1.01 * half] {
                assert_relative_eq!(
                    flashing_valve_flux(u, eta_s, omega, eta_c),
                    u.sqrt(),
                    max_relative = 1e-14
                );
            }
            for u in [onset + 1.01 * half, onset + 0.2, 0.9] {
                let jet = omega_flux((1.0 - u).max(eta_c), eta_s, omega) / 2f64.sqrt();
                assert_eq!(flashing_valve_flux(u, eta_s, omega, eta_c), jet);
            }
        }
    }

    /// **The rounded onset is C¹ and monotone**: its slope is continuous at both
    /// ends of the band (one-sided differences agree), and the flux never falls
    /// as the drop grows — what keeps the valve fold's inner root unique.
    #[test]
    fn the_rounded_onset_is_continuous_in_slope_and_never_falls() {
        for (eta_s, omega) in SUBCOOLED {
            let eta_c = omega_critical_ratio(eta_s, omega);
            let g = |u: f64| flashing_valve_flux(u, eta_s, omega, eta_c);
            let onset = 1.0 - eta_s;
            let half = FLASHING_ONSET_BAND.min(0.5 * onset);
            let h = 1e-7 * half;
            for end in [onset - half, onset + half] {
                let left = (g(end) - g(end - h)) / h;
                let right = (g(end + h) - g(end)) / h;
                assert!(
                    (left - right).abs() <= 1e-3 * left.abs().max(right.abs()).max(1e-12),
                    "(η_s {eta_s}, ω {omega}) at {end}: slope {left} then {right}"
                );
            }
            let mut previous = g(onset - 2.0 * half);
            for k in 1..=400 {
                let u = onset - 2.0 * half + 4.0 * half * k as f64 / 400.0;
                let here = g(u);
                assert!(here >= previous, "(η_s {eta_s}, ω {omega}): falls at {u}");
                previous = here;
            }
        }
    }

    /// **The gap M63.3 closed** (ledger row B67; steam through a valve or a
    /// hole is an ideal gas since, `fold_vapour_valve`, docs/DESIGN.md §68.3):
    /// the ω law takes all-vapour steam as an isothermal
    /// gas (`ω = 1` from two isenthalpic flashes, the line flash's), where a
    /// real steam nozzle expands isentropically. Its choked flux is 0.9086 of
    /// the isentropic nozzle's at steam's `γ = 1.30` (`cp_v = 2000 J/(kg·K)`,
    /// `R/M = 461.5`): `e^{−1/2}` against `√(2ψ*)` (Saint-Venant–Wantzel).
    #[test]
    fn a_steam_valve_chokes_nine_percent_under_an_isentropic_nozzle() {
        let gamma = 2000.0 / (2000.0 - 8.314_462_618 / 0.018015);
        let isentropic = (2.0 * isentropic_flow_function(1.0, gamma)).sqrt();
        let omega_law = omega_flux(omega_critical_ratio(1.0, 1.0), 1.0, 1.0);
        assert_relative_eq!(omega_law / isentropic, 0.9086, max_relative = 1e-3);
    }

    /// **The nozzle valve that took the ω law's place on steam** (M63.3,
    /// docs/DESIGN.md §68.3): alone, its flow is `√(ψ(u)·P₀/α_v)` at every drop
    /// `u` — the liquid law's `√(Δp/α_v)` at a small drop, the choked plateau
    /// past `x*` — and in series with a pipe the returned branch reproduces the
    /// valve's own law at the split its bisection found.
    #[test]
    fn a_nozzle_valve_is_saint_venant_wantzel_on_its_own_share() {
        let (gamma, p_up) = (1.30, 10.0e5);
        let none = QuadraticBranch::pipe(0.0, 0.0);
        let valve = QuadraticBranch {
            alpha: 6.0e3,
            beta: 0.0,
        };
        let law = |s: f64| (isentropic_flow_function(s / p_up, gamma) * p_up / valve.alpha).sqrt();
        for dp in [1.0e3, 2.0e5, 4.0e5, 6.0e5, 9.0e5] {
            let q = fold_nozzle_valve(none, valve, dp, p_up, gamma).flow(dp, 0.0);
            assert_relative_eq!(q, law(dp), max_relative = 1e-9);
        }
        let small = fold_nozzle_valve(none, valve, 1.0e3, p_up, gamma).flow(1.0e3, 0.0);
        assert_relative_eq!(small, (1.0e3 / valve.alpha).sqrt(), max_relative = 1e-3);
        let choked = law(9.0e5);
        assert_relative_eq!(law(6.0e5), choked, max_relative = 1e-12);
        assert!(law(4.0e5) < choked * (1.0 - 1e-3));

        let pipe = QuadraticBranch {
            alpha: 2.0e3,
            beta: 0.0,
        };
        for dp in [2.0e5, 8.0e5] {
            let q = fold_nozzle_valve(pipe, valve, dp, p_up, gamma).flow(dp, 0.0);
            let s = dp - pipe.alpha * q * q;
            assert!(s > 0.0 && s < dp, "the valve's share {s} of {dp}");
            assert_relative_eq!(q, law(s), max_relative = 1e-9);
        }
    }

    /// **The ω jet's two limits, exactly** (M62.4d, docs/DESIGN.md §67.15). At
    /// `ω = 1` from an inlet already boiling, `v/v₀ = P₀/P`: an isothermal ideal
    /// gas, whose choked flux is `√(P₀ρ₀)·e^{−1/2}` at `P/P₀ = e^{−1/2}` (Shapiro,
    /// *Compressible Fluid Flow*, 1953, the isothermal nozzle). At `ω = 0` the
    /// stream never expands: Torricelli, `g = √(2·(1 − η))`, at every ratio.
    #[test]
    fn the_omega_jet_is_an_isothermal_gas_at_one_and_a_liquid_at_zero() {
        // The flux is flat at its greatest, so where it is greatest is found to
        // about the root of an `f64`'s spacing (measured 2.8e-9) and the
        // greatest flux itself to rounding — which is what the jet reads.
        let critical = omega_critical_ratio(1.0, 1.0);
        assert_relative_eq!(critical, (-0.5f64).exp(), max_relative = 1e-7);
        assert_relative_eq!(
            omega_flux(critical, 1.0, 1.0),
            (-0.5f64).exp(),
            max_relative = 1e-14
        );
        for eta in [0.05, 0.3, 0.7, 0.99] {
            assert_relative_eq!(
                omega_flux(eta, 1.0, 0.0),
                (2.0 * (1.0 - eta)).sqrt(),
                max_relative = 1e-14
            );
        }
        // Subcooled to `η_s`, the liquid's Bernoulli above it, continuous there.
        assert_relative_eq!(
            omega_flux(0.6, 0.6, 5.0),
            (2.0f64 * 0.4).sqrt(),
            max_relative = 1e-14
        );
    }

    /// **The jet chokes**: past `η_c` a lower downstream adds no flow, and the
    /// branch's mass flow is the ω flux there; above the boiling pressure it is
    /// the liquid orifice bit for bit; a dormant hole stays shut.
    #[test]
    fn a_flashing_orifice_chokes_and_is_the_liquid_one_above_its_bubble_point() {
        let (area, rho, p_up) = (1e-3, 400.0, 10e5);
        let liquid = QuadraticBranch::orifice(area, ORIFICE_CD, rho);
        let (eta_s, omega) = (1.0, 8.0);
        let critical = omega_critical_ratio(eta_s, omega);
        let flux = |dp: f64| {
            let branch = flashing_orifice(liquid, dp, p_up, eta_s, omega);
            rho * branch.flow(dp, 0.0)
        };
        let choked = ORIFICE_CD * area * (p_up * rho).sqrt() * omega_flux(critical, eta_s, omega);
        for drop in [1.0 - critical + 0.01, 0.8, 0.95] {
            assert_relative_eq!(flux(drop * p_up), choked, max_relative = 1e-9);
        }
        let below = flux(0.5 * (1.0 - critical) * p_up);
        assert!(below < choked, "{below} is not below the choked {choked}");
        // Subcooled above the downstream: the liquid branch, bit for bit.
        let sub = flashing_orifice(liquid, 2e5, p_up, 0.5, omega);
        assert_eq!((sub.alpha, sub.beta), (liquid.alpha, liquid.beta));
        let shut = QuadraticBranch {
            alpha: f64::INFINITY,
            beta: 0.0,
        };
        assert_eq!(
            flashing_orifice(shut, 5e5, p_up, eta_s, omega).alpha,
            f64::INFINITY
        );
    }

    /// The air value by hand: `1 − (2/2.4)^3.5 = 1 − (5/6)^3.5`.
    #[test]
    fn the_critical_drop_ratio_for_air_is_the_textbook_one() {
        assert_relative_eq!(
            isentropic_critical_drop_ratio(1.4),
            1.0 - (5.0f64 / 6.0).powf(3.5),
            max_relative = 1e-14
        );
    }

    /// `ψ(x)/x → 1` as `x → 0` — the gas hole is Torricelli for a small drop —
    /// and the leading correction is `−3x/(2γ)`: expanding `r^a − r^b` to second
    /// order gives `(b−a)·x + (a−b)(a+b−1)·x²/2` with `b − a = (γ−1)/γ` and
    /// `a + b − 1 = 3/γ`. The cancellation-free form must still resolve it at 1e-12,
    /// where the difference of the two powers would be pure noise.
    #[test]
    fn the_flow_function_reduces_to_torricelli_at_small_drops() {
        let gamma = 1.3;
        for x in [1e-12f64, 1e-9, 1e-6, 1e-3] {
            let ratio = isentropic_flow_function(x, gamma) / x;
            assert_relative_eq!(
                ratio,
                1.0 - 3.0 * x / (2.0 * gamma),
                max_relative = x * x + 1e-14
            );
        }
    }

    /// C¹ through the choke with no blend: the one-sided slopes of `ψ` meet at
    /// zero, because the unclamped `ψ` is maximal at `x*`.
    #[test]
    fn the_flow_function_is_flat_where_it_meets_the_choke() {
        for gamma in [1.1f64, 1.3, 1.4, 1.67] {
            let xc = isentropic_critical_drop_ratio(gamma);
            let h = 1e-6;
            let below =
                (isentropic_flow_function(xc, gamma) - isentropic_flow_function(xc - h, gamma)) / h;
            let above =
                (isentropic_flow_function(xc + h, gamma) - isentropic_flow_function(xc, gamma)) / h;
            assert!(below.abs() < 1e-5, "γ = {gamma}: slope below {below:e}");
            assert_eq!(above, 0.0, "γ = {gamma}: the plateau is exactly flat");
        }
    }

    /// A zero drop is the liquid branch bit for bit; a dormant hole stays closed.
    #[test]
    fn a_gas_hole_at_zero_drop_or_zero_area_is_its_liquid_self() {
        let liquid = QuadraticBranch::orifice(1e-4, ORIFICE_CD, 5.0);
        let at_zero = gas_orifice(liquid, 0.0, 1e6, 1.3);
        assert_eq!(at_zero.alpha.to_bits(), liquid.alpha.to_bits());
        assert_eq!(at_zero.beta, 0.0);
        let dormant = QuadraticBranch::orifice(0.0, ORIFICE_CD, 5.0);
        assert!(gas_orifice(dormant, 9e5, 1e6, 1.3).alpha.is_infinite());
    }

    /// `beta = 0` and a resistance even in `dp`, so the flow keeps the sign of
    /// the drop — the two facts `network::finalize`'s back-feed refusal needs.
    #[test]
    fn a_gas_hole_is_odd_in_the_drop() {
        let liquid = QuadraticBranch::orifice(1e-4, ORIFICE_CD, 5.0);
        for dp in [1e3f64, 3e5, 9e5] {
            let fwd = gas_orifice(liquid, dp, 1e6, 1.3);
            let rev = gas_orifice(liquid, -dp, 1e6, 1.3);
            assert_eq!(fwd.beta, 0.0);
            assert_eq!(fwd.alpha.to_bits(), rev.alpha.to_bits());
            assert_eq!(fwd.flow(dp, 1.0), -rev.flow(-dp, 1.0));
        }
    }

    #[test]
    fn smooth_sqrt_matches_sqrt_away_from_zero() {
        // Far from the regularization region the smooth form must agree
        // with sign(x)·sqrt(|x|) to <0.1%.
        let eps = 1.0;
        for x in [1e4f64, 1e6, -1e4, -1e6] {
            let exact = x.signum() * x.abs().sqrt();
            assert_relative_eq!(smooth_signed_sqrt(x, eps), exact, max_relative = 1e-3);
        }
    }

    #[test]
    fn smooth_sqrt_finite_slope_at_zero() {
        let eps = 1.0;
        assert!(smooth_signed_sqrt_deriv(0.0, eps).is_finite());
        assert!(smooth_signed_sqrt_deriv(0.0, eps) > 0.0);
    }

    #[test]
    fn pipe_resistance_hand_calc() {
        // f=0.02, L=100 m, D=0.1 m, ρ=1000 kg/m³:
        // A = π·0.01/4 = 7.85398e-3 m²
        // k = 0.02·100·1000 / (2·0.1·A²) = 2000/(0.2·6.1685e-5) = 1.6211e8
        let k = pipe_resistance(0.02, 100.0, 0.1, 1000.0);
        assert_relative_eq!(k, 1.6211e8, max_relative = 1e-3);
    }

    #[test]
    fn branch_pipe_matches_pipe_flow() {
        // A QuadraticBranch pipe must reproduce the standalone pipe_flow away
        // from zero (no elevation ⇒ beta = 0).
        let k = 1.6211e8;
        let b = QuadraticBranch::pipe(k, 0.0);
        for dp in [1e5f64, -1e5, 3e6] {
            assert_relative_eq!(b.flow(dp, 1.0), pipe_flow(dp, k, 1.0), max_relative = 1e-12);
            assert_relative_eq!(
                b.flow_ddp(dp, 1.0),
                pipe_flow_ddp(dp, k, 1.0),
                max_relative = 1e-12
            );
        }
    }

    #[test]
    fn branch_closed_valve_is_zero_not_nan() {
        // opening = 0 ⇒ alpha = +∞ ⇒ flow and conductance are exactly 0.
        let b = QuadraticBranch::valve(1e-3, 0.0, 1.0);
        assert!(b.alpha.is_infinite());
        assert_eq!(b.flow(5e5, 1.0), 0.0);
        assert_eq!(b.flow_ddp(5e5, 1.0), 0.0);
        assert!(b.flow(5e5, 1.0).is_finite());
    }

    #[test]
    fn branch_pump_offset_and_shifted_oddness() {
        // Pump: beta = −rho·g·h0. At zero net drop the pump drives flow; the
        // combined branch is odd about dp = beta, NOT about 0.
        let (rho, g, h0, a) = (1000.0, 9.806_65, 20.0, 1.0e3);
        let b = QuadraticBranch::pump(h0, a, rho, g);
        let beta = -rho * g * h0;
        assert_relative_eq!(b.beta, beta, max_relative = 1e-12);
        assert!(b.alpha > 0.0);
        // Shifted oddness: flow(beta + d) = −flow(beta − d).
        for d in [1e4f64, 5e5, 2e6] {
            assert_relative_eq!(
                b.flow(beta + d, 1.0),
                -b.flow(beta - d, 1.0),
                max_relative = 1e-12
            );
        }
    }

    // -----------------------------------------------------------------------
    // Gas valve sizing (M5.4b). What each of these pins is stated, because the
    // magnitude gates are restatements of the formula and the others are not
    // (DESIGN §3a fork 6).
    // -----------------------------------------------------------------------

    /// A test fixture roughly at `gas_valve.toml`'s state: methane at 10 bar.
    fn gas_fixture() -> (QuadraticBranch, QuadraticBranch, f64, f64) {
        let rho = 6.582; // P·M̄/(R·T) at 10 bar, 293.15 K
        let cv_si = 25.0 / (3600.0 * 1e5_f64.sqrt());
        let valve = QuadraticBranch::valve(cv_si, 1.0, rho / 998.0);
        let pipe = QuadraticBranch::pipe(pipe_resistance(0.02, 10.0, 0.15, rho), 0.0);
        let x_choke = 0.670_91; // F_k·x_T for γ = 1.30455, x_T = 0.72
        (pipe, valve, x_choke, 1.0e6)
    }

    /// `Y` is exactly 2/3 at the choke and stays there beyond it.
    ///
    /// A specific number from the standard, and independent of whatever `x_T`
    /// produced `x_choke` — which is what makes it worth asserting separately
    /// from any magnitude.
    #[test]
    fn expansion_is_two_thirds_at_and_beyond_the_choke() {
        for x_choke in [0.14f64, 0.354, 0.671] {
            for x in [x_choke, 1.3 * x_choke, 10.0 * x_choke] {
                let (x_s, y) = expansion(x, x_choke, 0.0);
                assert_relative_eq!(y, 2.0 / 3.0, max_relative = 1e-12);
                // And the clamp is on `x_s` too, which is what gives a plateau
                // rather than merely a reduced coefficient.
                assert_relative_eq!(x_s, x_choke, max_relative = 1e-12);
            }
            // Below the choke nothing is clamped and Y < 1 strictly.
            let (x_s, y) = expansion(0.5 * x_choke, x_choke, 0.0);
            assert_relative_eq!(x_s, 0.5 * x_choke, max_relative = 1e-12);
            assert_relative_eq!(y, 1.0 - 1.0 / 6.0, max_relative = 1e-12);
        }
    }

    /// The exact clamp is C¹ — the property `CHOKE_BLEND = 0` rests on.
    ///
    /// Both the flow and the frozen `α_eff` meet the plateau with matching
    /// one-sided slopes, because the standard's `Y` is constructed that way. This
    /// is the gate DESIGN §3a fork 4 asked for under the name "Jacobian
    /// continuity across the choke point"; what changed is that no smoothing is
    /// needed to obtain it.
    #[test]
    fn the_exact_choke_clamp_is_c1_in_both_the_flow_and_the_coefficient() {
        let (pipe, valve, x_choke, p_up) = gas_fixture();
        let s_choke = x_choke * p_up;
        let h = 1e-6 * s_choke;

        let flow = |s: f64| gas_valve_flow(valve.alpha, s, p_up, x_choke, 0.0);
        let slope_below = (flow(s_choke - h) - flow(s_choke - 2.0 * h)) / h;
        let slope_above = (flow(s_choke + 2.0 * h) - flow(s_choke + h)) / h;
        // Both limits are ZERO, so compare against the curve's own scale rather
        // than to each other: a relative test on two near-zero numbers is noise.
        let scale = flow(s_choke) / s_choke;
        assert!(
            slope_below.abs() < 1e-4 * scale && slope_above.abs() < 1e-4 * scale,
            "flow slopes at the choke must both vanish: below {slope_below:.3e}, \
             above {slope_above:.3e}, scale {scale:.3e}"
        );

        // The coefficient's slope is NOT zero — it is 2.25·α/x_choke on both
        // sides, which is the stronger statement: the two branches happen to have
        // the same nonzero derivative rather than both being flat.
        let alpha_of = |dp: f64| fold_gas_valve(pipe, valve, dp, p_up, x_choke, 0.0).alpha;
        let below = (alpha_of(s_choke - h) - alpha_of(s_choke - 2.0 * h)) / h;
        let above = (alpha_of(s_choke + 2.0 * h) - alpha_of(s_choke + h)) / h;
        assert!(above > 0.0, "the coefficient must be rising past the choke");
        assert_relative_eq!(below, above, max_relative = 1e-3);
    }

    /// A nonzero blend band does not move the answer.
    ///
    /// The band-insensitivity gate DESIGN §3a fork 4 asks for, at two widths an
    /// order apart — and now with a stronger reading than it was written with:
    /// since the exact clamp is already C¹, the band is a perturbation that buys
    /// nothing, and this gate is what says so quantitatively.
    #[test]
    fn the_blend_band_does_not_move_the_answer() {
        let (pipe, valve, x_choke, p_up) = gas_fixture();
        for x in [0.3f64, 0.99, 1.05, 1.4] {
            let dp = x * x_choke * p_up;
            let exact = fold_gas_valve(pipe, valve, dp, p_up, x_choke, 0.0).alpha;
            for blend in [0.002f64, 0.02] {
                let blended = fold_gas_valve(pipe, valve, dp, p_up, x_choke, blend).alpha;
                let moved = (blended - exact).abs() / exact;
                assert!(
                    moved < 1e-4,
                    "blend {blend} at x/x_choke = {x} moved α by {moved:.3e}"
                );
            }
        }
    }

    /// The folded branch reproduces the inner solve's own flow.
    ///
    /// `α_eff = α_liquid·x/(Y²·x_s)` is constructed so that
    /// `α_eff·Q_gas(s)² = s` identically, hence `(α_pipe + α_eff)·Q² = S` and
    /// `branch.flow(dp)` IS `Q_gas`. **Every downstream reader consumes the
    /// branch and not `gas_valve_flow`**, so if these two ever part company the
    /// solver is running a different law from the one this file documents and
    /// nothing else would notice. Agreement to ~1e-12 is also what says the
    /// bisection ran to round-off, which is why no iteration-count sweep is
    /// needed.
    #[test]
    fn the_folded_branch_reproduces_the_inner_solve() {
        let (pipe, valve, x_choke, p_up) = gas_fixture();
        for x in [0.05f64, 0.5, 0.999, 1.0, 1.2, 1.34] {
            let dp = x * x_choke * p_up;
            let branch = fold_gas_valve(pipe, valve, dp, p_up, x_choke, 0.0);
            let q_branch = branch.flow(dp, 1e-9);
            // The valve's own share, recovered from the coefficient the fold
            // returned, then fed back through the sizing law.
            let s = (branch.alpha - pipe.alpha) * q_branch * q_branch;
            let q_law = gas_valve_flow(valve.alpha, s, p_up, x_choke, 0.0);
            assert_relative_eq!(q_branch, q_law, max_relative = 1e-10);
            // And the split it found actually balances the series.
            assert_relative_eq!(
                s + pipe.alpha * q_branch * q_branch,
                dp,
                max_relative = 1e-9
            );
        }
    }

    /// The gas fold degenerates to the ordinary liquid fold as `x → 0`, and does
    /// so at FIRST order in `x` — which is `Y`'s leading term.
    ///
    /// Two code paths agreeing, not either one read back, and the reason a "gas
    /// Cv" field must not exist: the standard uses one coefficient for both
    /// services, so the incompressible limit has to come out exactly.
    #[test]
    fn the_gas_fold_degenerates_to_the_liquid_fold_as_x_vanishes() {
        let (pipe, valve, x_choke, p_up) = gas_fixture();
        let liquid = pipe.in_series(valve).alpha;
        let mut previous: Option<(f64, f64)> = None;
        for x in [1e-2f64, 1e-3, 1e-4] {
            let dp = x * x_choke * p_up;
            let gas = fold_gas_valve(pipe, valve, dp, p_up, x_choke, 0.0).alpha;
            let deviation = (gas - liquid).abs() / liquid;
            assert!(
                deviation < 3.0 * x,
                "at x/x_choke = {x} the gas fold deviates from the liquid one by \
                 {deviation:.3e}, which is not first order"
            );
            if let Some((x_prev, dev_prev)) = previous {
                // Tenfold smaller x ⇒ tenfold smaller deviation, within 20%.
                let order = (dev_prev / deviation) / (x_prev / x);
                assert!(
                    (0.8..1.25).contains(&order),
                    "the degeneracy must be first order in x; measured ratio {order:.3}"
                );
            }
            previous = Some((x, deviation));
        }
    }

    /// A gas valve branch stays odd about `β`, so reverse flow is the mirror of
    /// forward flow rather than an unphysical `Y > 1`.
    ///
    /// The standard's equation is written for forward flow, and `x < 0` would
    /// give `Y > 1` — an expansion factor that INCREASES the flow, unbounded as
    /// the reversal deepens. `fold_gas_valve` evaluates `x` from `|dp − β|`, so
    /// the shifted oddness `elements.rs` has asserted since M1 survives.
    ///
    /// STATED LIMITATION, not an omission (DESIGN §3a fork 6): this means a gas
    /// valve chokes symmetrically in both directions. Right for a control valve;
    /// wrong for a PSV, which passes no reverse flow at all. Same register as
    /// fork 5's "no blowdown hysteresis".
    #[test]
    fn a_gas_valve_branch_is_odd_about_beta() {
        let (pipe_flat, valve, x_choke, p_up) = gas_fixture();
        let pipe = QuadraticBranch::pipe(pipe_flat.alpha, 2.0e4); // a real β
        for d in [1.0e5f64, 4.0e5, 9.0e5] {
            let fwd = fold_gas_valve(pipe, valve, pipe.beta + d, p_up, x_choke, 0.0);
            let rev = fold_gas_valve(pipe, valve, pipe.beta - d, p_up, x_choke, 0.0);
            assert_relative_eq!(fwd.alpha, rev.alpha, max_relative = 1e-12);
            assert_relative_eq!(
                fwd.flow(pipe.beta + d, 1e-9),
                -rev.flow(pipe.beta - d, 1e-9),
                max_relative = 1e-10
            );
        }
    }

    /// A closed gas valve is still exactly zero, never NaN — the M1 guarantee,
    /// re-asserted because the gas path adds a division by `Y²` and a bisection
    /// that a closed valve must not enter.
    #[test]
    fn a_closed_gas_valve_is_zero_not_nan() {
        let (pipe, _, x_choke, p_up) = gas_fixture();
        let shut = QuadraticBranch::valve(1e-3, 0.0, 1.0);
        let branch = fold_gas_valve(pipe, shut, 9.0e5, p_up, x_choke, 0.0);
        assert!(branch.alpha.is_infinite());
        assert_eq!(branch.flow(9.0e5, 1.0), 0.0);
        assert_eq!(branch.flow_ddp(9.0e5, 1.0), 0.0);
    }

    /// The PSV's opening curve: shut at set, full at set + accumulation, and a
    /// cubic smoothstep between — with a VANISHING slope at both ends.
    ///
    /// The flat ends are the point, not decoration. A linear ramp would give the
    /// same endpoints and the same monotone shape, and would put a slope
    /// discontinuity exactly where the valve cracks and where it saturates — two
    /// kinks in a characteristic this file promises to keep C¹, on the one element
    /// whose area moves with the iterate. Asserting the midpoint alone cannot tell
    /// the two apart (both give ½), so the slopes are what this gate checks.
    #[test]
    fn the_relief_opening_is_a_smoothstep_with_flat_ends() {
        let (set, band) = (20.0e5, 1.0e5);
        assert_eq!(relief_opening(set, set, band), 0.0);
        assert_eq!(relief_opening(set - 1.0e5, set, band), 0.0);
        assert_eq!(relief_opening(set + band, set, band), 1.0);
        assert_eq!(relief_opening(set + 5.0 * band, set, band), 1.0);
        // Monotone, and symmetric about the midpoint: t²(3−2t) + (1−t)²(1+2t) = 1.
        for t in [0.1f64, 0.25, 0.5, 0.75, 0.9] {
            let up = relief_opening(set + t * band, set, band);
            let down = relief_opening(set + (1.0 - t) * band, set, band);
            assert_relative_eq!(up + down, 1.0, max_relative = 1e-12);
            assert_relative_eq!(up, t * t * (3.0 - 2.0 * t), max_relative = 1e-12);
        }
        // Flat where it meets both limits — a linear ramp gives 1/band at both.
        let h = 1e-4 * band;
        let scale = 1.0 / band;
        for edge in [set, set + band] {
            let slope = (relief_opening(edge + h, set, band) - relief_opening(edge - h, set, band))
                / (2.0 * h);
            assert!(
                slope.abs() < 0.05 * scale,
                "the opening must meet its limit with a vanishing slope; at \
                 {edge:.0} Pa it is {slope:.3e} against a linear ramp's {scale:.3e}"
            );
        }
    }

    /// `F_k = γ/1.40`, and `γ = 1.40` is the air datum the standard normalizes to.
    #[test]
    fn the_specific_heat_ratio_factor_is_unity_for_air() {
        assert_relative_eq!(specific_heat_ratio_factor(1.40), 1.0, max_relative = 1e-15);
        assert_relative_eq!(
            specific_heat_ratio_factor(1.30),
            1.30 / 1.40,
            max_relative = 1e-15
        );
    }

    #[test]
    fn branch_series_composition_adds() {
        // pipe ∘ pump: alpha and beta add; invert round-trips to the same Q.
        let (rho, g) = (1000.0, 9.806_65);
        let pipe = QuadraticBranch::pipe(2.0e7, rho * g * 5.0); // 5 m rise
        let pump = QuadraticBranch::pump(30.0, 8.0e5, rho, g);
        let comp = pipe.in_series(pump);
        assert_relative_eq!(comp.alpha, pipe.alpha + pump.alpha, max_relative = 1e-12);
        assert_relative_eq!(comp.beta, pipe.beta + pump.beta, max_relative = 1e-12);
        // Forward-then-inverse: pick Q, compute dp = alpha·Q|Q| + beta, recover Q.
        let q = 0.05;
        let dp = comp.alpha * q * q.abs() + comp.beta;
        // eps → 0 limit: use a tiny eps so the smooth form ≈ exact sqrt.
        assert_relative_eq!(comp.flow(dp, 1e-6), q, max_relative = 1e-4);
    }
}
