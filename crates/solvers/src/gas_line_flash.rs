//! A gas and a liquid in one stream — the M92.1 line flash
//! (docs/DESIGN.md §89.1, `[fidelity] line_flash = "equilibrium_with_gases"`).
//!
//! Until M92 every connected part of a plant was all gas or all liquid
//! (§3a): a gas member never met a liquid cut in one stream. A plant that
//! selects this model lets it: the recycle hydrogen of a hydrocracker flowing
//! WITH the oil, as a real one does.
//!
//! **Three answers, chosen by what the stream holds** (by the slate's declared
//! phases, a material property, not a fidelity flag):
//!
//! - **no gas member** — `EquilibriumLineFlash`'s answer, through that model's
//!   own instance and memo: a plant that names this model and carries no gas
//!   in its liquid lines boils them bit for bit as `"equilibrium"` does;
//! - **no liquid member** — the answer `"none"` gives a gas: no vapour share,
//!   no latent heat; the stream is the gas it was declared;
//! - **both** — the flash here: every liquid cut's K from the plant's thermo
//!   model (`trouton`), each gas member's either from a published solubility
//!   law (`HenryLaw`, Guo et al. 2022) or, where the plant gives none, a gas
//!   that never dissolves.
//!
//! **The heat books** (M92.0 FINDINGS §3): a gas member is on the engine's
//! saturated-liquid datum by its sensible heat alone, `cp·(T − T_REF)`, as
//! every gas-only part of a plant already books it; it has NO latent heat,
//! dissolved or not (the heat of solution taken as zero, a stated choice:
//! §89.1). So `latent` is the condensing cuts' vapour's alone, and Trouton's
//! latent heat for a −253 °C boiler never enters a sum here.

use refinery_core::components::{Composition, Phase, Slate};
use refinery_core::error::SimError;
use refinery_core::graph::{DrumContents, DrumPhase};
use refinery_core::traits::{
    DrumHold, DrumStep, EnthalpyModel, HeldSplit, LineFlashModel, Settled, ThermoModel,
    TwoPhaseDensity, VapourShare,
};
use refinery_core::units::{
    CubicMeter, JPerKg, Kelvin, Kg, KgPerM3, Pascal, PascalPerKelvin, R_GAS,
};

use crate::flash::FlashResult;
use crate::line_flash::{
    rachford_rice, safeguarded_root, EquilibriumLineFlash, NoLineFlash, TEMPERATURE_MAX_EVALUATIONS,
};
use crate::molar::MoleFractions;

/// 0 °C on the kelvin scale: Guo's law is written in degrees Celsius.
const CELSIUS_ZERO: f64 = 273.15;

/// Rounds of the dissolving gas's K-value the isothermal flash may spend
/// before it is an `Err`, never a silent answer. Successive substitution on
/// `K = H(x, T)/P`: each round a Rachford–Rice solve, the gas's liquid share
/// read back. Measured on the M92.0 hydrocracker states: the K moves by a
/// factor of about 0.2 a round, so it closes to an f64 in under 30.
const DISSOLVING_MAX_ROUNDS: u32 = 200;

/// The dissolving gas's K counts as settled within this share of its last
/// value [-]. Not an f64's spacing: Rachford–Rice's root is closed to ITS
/// rounding, which leaves the K read back from the liquid wobbling among two
/// to four values 6–18 spacings apart (measured on the M92.1 plant, worst
/// where the liquid is a few parts in ten thousand of the moles). One part in
/// 10¹² is still a million times finer than the density slope the flow solve
/// differentiates at.
const K_CLOSE: f64 = 1e-12;

/// The longest secant step a dissolving gas's K takes, in multiples of what the
/// round left: a substitution that keeps 98 % of its error a round is closed in
/// one step, and a slope read off rounding noise goes nowhere.
const SECANT_REACH: f64 = 50.0;

/// A mixed stream's energy balances within this share of the energies in it
/// [-]: a few of an f64's spacings, the noise of the sums it is made of.
const ENERGY_CLOSE: f64 = 1e-14;

/// Steps a drum's pressure or its temperature may take before it is an `Err`
/// (M92.3a). A backstop: from the last tick's state a drum takes 3–5 of each.
const DRUM_MAX_STEPS: u32 = 60;

/// A drum's pressure is settled within this share of itself [-]: ten times the
/// flash's own `K_CLOSE`, the noise its two volumes carry.
const DRUM_PRESSURE_CLOSE: f64 = 1e-11;

/// A drum's temperature is settled within this many kelvin.
const DRUM_TEMPERATURE_CLOSE: f64 = 1e-9;

/// A gas's solubility in one liquid cut — Guo et al.'s modified Henry law
/// (R. Guo, X. Bai, Y. Lu et al., "Hydrogen solubility prediction for diesel
/// molecules based on a modified Henry equation", *Petroleum Science* 19
/// (2022) 363–374, doi:10.1016/j.petsci.2021.10.020, eqs. 1–2):
///
/// ```text
///   P* = H·x,   H = a + b·x + c·T      (T in °C in the paper)
/// ```
///
/// with `x` the gas's mole fraction in the liquid. The constants are the
/// paper's per-compound fits (its supporting information, mmc1.xlsx); a plant
/// gives each cut the fit of the model compound that stands in for it.
///
/// **Held above its data** (the user, 2026-12-08): the fits rest on 22–198 °C
/// of measurements, and above about 310 °C `a + c·T` turns negative, where the
/// law would keep gas dissolved at zero pressure (M92.0 FINDINGS §2b). Above
/// `held_above` — the compound's hottest measured point — the law is read at
/// `held_above`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HenryLaw {
    /// `a` [Pa]: the Henry coefficient's value at 0 °C and `x = 0`.
    pub a: Pascal,
    /// `b` [Pa]: its rise with the dissolved gas's own mole fraction.
    pub b: Pascal,
    /// `c` [Pa/K]: its change with temperature (negative in every fit: the
    /// gas dissolves MORE in hotter oil).
    pub c: PascalPerKelvin,
    /// The temperature [K] above which the law is read at this one.
    pub held_above: Kelvin,
}

impl HenryLaw {
    /// The coefficient's part that does not move with `x`, `a + c·T` [Pa],
    /// at `temperature` held to the law's data.
    fn intercept(&self, temperature: Kelvin) -> f64 {
        let celsius = temperature.value().min(self.held_above.value()) - CELSIUS_ZERO;
        self.a.value() + self.c.value() * celsius
    }
}

/// A gas member that dissolves, and its law in each liquid cut.
#[derive(Debug, Clone, PartialEq)]
pub struct DissolvingGas {
    /// The gas's index in the slate.
    pub gas: usize,
    /// Its law in each slate member, by index: `Some` on a liquid cut the
    /// plant gives a law, `None` elsewhere.
    pub laws: Vec<Option<HenryLaw>>,
}

impl DissolvingGas {
    /// The liquid's Henry coefficient [Pa] for this gas at `temperature`, the
    /// gas at `dissolved` of the liquid's moles, over a liquid of mole
    /// fractions `liquid`.
    ///
    /// **Linear addition of the per-cut constants, the engine's rule** (not
    /// Guo's): `H = Σ x'_j·H_j` over the cuts that carry a law, `x'_j` their
    /// shares of those cuts' moles. Guo mixes by averaging the cuts' BULK
    /// properties into its bulk-property correlation, which as printed does
    /// not reproduce its own fits (FINDINGS §2b), so it is not used. A cut
    /// with no law takes no part in the average. `None` when the liquid holds
    /// no cut with a law: the gas does not dissolve in it.
    fn coefficient(&self, liquid: &[f64], dissolved: f64, temperature: Kelvin) -> Option<f64> {
        let mut weight = 0.0;
        let mut sum = 0.0;
        for (law, share) in self.laws.iter().zip(liquid) {
            if let Some(law) = law {
                if *share > 0.0 {
                    weight += share;
                    sum += share * (law.intercept(temperature) + law.b.value() * dissolved);
                }
            }
        }
        (weight > 0.0).then_some(sum / weight)
    }
}

/// One mixed equilibrium state at `(T, P)`, in the numbers the settle and
/// the density read.
#[derive(Debug, Clone, Copy)]
struct MixedSplit {
    /// Vapour's share of the MASS [-], the gas included.
    mass_fraction: f64,
    /// The condensing cuts' latent heat carried by that vapour, per kilogram
    /// of the WHOLE stream [J/kg]: `(β/M̄) Σ_cond y_c·Δh_vap,c`.
    latent: f64,
    /// Ideal-gas vapour density `P·M̄_v/(R·T)` [kg/m³].
    vapour_density: f64,
    /// The liquid's density [kg/m³], a dissolved gas taking no volume.
    liquid_density: f64,
}

/// What a flash's rounds write over, allocated once a flash (M92.4d).
struct PhaseAmounts {
    /// `x_c` and `y_c`, not yet normalised.
    liquid: Vec<f64>,
    vapour: Vec<f64>,
    /// The K's of a stream with no never-dissolving gas.
    finite_k: Vec<f64>,
}

/// Gas and liquid in one stream: `[fidelity] line_flash =
/// "equilibrium_with_gases"` (module docs), and, built by `with_still_oil`,
/// `"none_with_gases"` (M92.5a, docs/DESIGN.md §89.14).
pub struct EquilibriumWithGases {
    /// The model a stream with no gas in it is handed to, whole:
    /// `"equilibrium"`'s, or `"none"`'s where an oil alone never boils.
    condensing: Box<dyn LineFlashModel>,
    /// The gas members that dissolve, each with its laws.
    dissolving: Vec<DissolvingGas>,
}

impl EquilibriumWithGases {
    /// The model, with the gases that dissolve and their laws.
    ///
    /// # Errors
    /// `SimError::Scenario` when a gas is named twice.
    pub fn new(dissolving: Vec<DissolvingGas>) -> Result<Self, SimError> {
        for (i, gas) in dissolving.iter().enumerate() {
            if dissolving[..i].iter().any(|other| other.gas == gas.gas) {
                return Err(SimError::Scenario(format!(
                    "slate member {} is given two dissolving laws",
                    gas.gas
                )));
            }
        }
        Ok(Self {
            condensing: Box::new(EquilibriumLineFlash::default()),
            dissolving,
        })
    }

    /// `"none_with_gases"`: a stream holding gas and liquid as `new`'s model
    /// carries it, every other stream as `"none"` does. For a plant that joins
    /// a crude unit whose lines do not boil to a reactor on mixed hydrogen
    /// (M92.5a, docs/DESIGN.md §89.14).
    ///
    /// # Errors
    /// As `new`.
    pub fn with_still_oil(dissolving: Vec<DissolvingGas>) -> Result<Self, SimError> {
        Ok(Self {
            condensing: Box::new(NoLineFlash),
            ..Self::new(dissolving)?
        })
    }

    /// What the stream holds: (a gas member, a liquid member).
    fn holds(slate: &Slate, composition: &Composition) -> (bool, bool) {
        let mut gas = false;
        let mut liquid = false;
        for (c, fraction) in composition.fractions().iter().enumerate() {
            if *fraction > 0.0 {
                match slate.get(c).phase {
                    Phase::Gas => gas = true,
                    Phase::Liquid => liquid = true,
                }
            }
        }
        (gas, liquid)
    }

    fn dissolving_law(&self, component: usize) -> Option<&DissolvingGas> {
        self.dissolving.iter().find(|gas| gas.gas == component)
    }

    /// The isothermal flash of a feed holding gas and liquid at `(T, P)`.
    ///
    /// The liquid cuts' K from `thermo`. A gas with a law: `K = H(x, T)/P`,
    /// the law's `P*` read as the gas's own partial pressure `y·P` (Guo takes
    /// the total pressure; where the vapour is nearly all the gas, as at a
    /// hydrocracker's separator, the two agree). `H` depends on the liquid's
    /// composition, so the K is found by successive substitution, each round
    /// a Rachford–Rice solve. A gas with no law, or no liquid cut to dissolve
    /// in, never enters the liquid: its Rachford–Rice term is `z/β`, the free-
    /// water flash's for water that is all vapour, on `[z_gas, 1]`.
    fn flash(
        &self,
        feed: &MoleFractions,
        slate: &Slate,
        thermo: &dyn ThermoModel,
        temperature: Kelvin,
        pressure: Pascal,
    ) -> Result<FlashResult, SimError> {
        let z = feed.fractions();
        let n = z.len();
        if feed.standing_water(slate).is_some() {
            return Err(SimError::Scenario(
                "a stream of gas and liquid holds free water: the three-state flash of oil, \
                 water and vapour does not yet take a gas member (docs/DESIGN.md §89.1)"
                    .to_string(),
            ));
        }
        // `None`: a gas that never dissolves. Liquid cuts' K from the thermo.
        let mut k: Vec<Option<f64>> = Vec::with_capacity(n);
        for c in 0..n {
            if slate.get(c).phase == Phase::Gas {
                k.push(None);
                continue;
            }
            let kc = thermo.k_value(slate, c, temperature, pressure)?;
            if !kc.is_finite() || kc <= 0.0 {
                return Err(SimError::NonFiniteState {
                    location: format!(
                        "thermo model '{}' returned K = {kc} for '{}' at {} K, {} Pa in a \
                         gas-and-liquid flash; a K-value must be finite and > 0",
                        thermo.name(),
                        slate.get(c).name,
                        temperature.value(),
                        pressure.value()
                    ),
                });
            }
            k.push(Some(kc));
        }
        // The dissolving gases' first K: the law at no dissolved gas, over
        // the feed's own liquid cuts.
        let liquid_cuts: Vec<f64> = (0..n)
            .map(|c| if k[c].is_some() { z[c] } else { 0.0 })
            .collect();
        // Each dissolving gas: its index, the K this round used, and the one
        // before it (a rounding two-cycle closes the substitution).
        let mut dissolving_k: Vec<(usize, Option<f64>, Option<f64>)> = Vec::new();
        for gas in &self.dissolving {
            if z[gas.gas] <= 0.0 {
                continue;
            }
            let coefficient = gas.coefficient(&liquid_cuts, 0.0, temperature);
            dissolving_k.push((gas.gas, coefficient.map(|h| h / pressure.value()), None));
        }
        // Where one gas dissolves its K is one number, and the substitution a
        // fixed point of one variable: a secant step on what each round leaves,
        // `g(K) − K`, closes it in 4–5 rounds where substituting took 17 on a
        // hydrocracker's streams (Wegstein, *Comm. ACM* 1 (1958) 9). `last` is
        // the round before: its K and what it left. The step is taken only
        // while the remainder shrinks, and no longer than `SECANT_REACH` of it;
        // otherwise the round substitutes. Several gases each take their own
        // secant, as Wegstein's method does with several unknowns (M92.4e): they
        // move one another only through how much vapour there is.
        let mut last: Vec<Option<(f64, f64)>> = vec![None; dissolving_k.len()];
        let mut substituted = vec![true; dissolving_k.len()];
        let mut start = None;
        let mut phases = PhaseAmounts {
            liquid: vec![0.0; n],
            vapour: vec![0.0; n],
            finite_k: Vec::with_capacity(n),
        };
        let mut shares = vec![0.0; n];
        for _ in 0..DISSOLVING_MAX_ROUNDS {
            #[cfg(test)]
            tests::ROUNDS.with(|rounds| rounds.set(rounds.get() + 1));
            for (gas, kg, _) in &dissolving_k {
                k[*gas] = *kg;
            }
            let beta =
                Self::rachford_rice_with_gases(z, &k, start, temperature, pressure, &mut phases)?;
            start = Some(beta);
            // `x_c = z_c/(1 − β + β·K_c)`: at the edge of condensing, and for a
            // cut whose own K is small, that sum is far below one, and β's last
            // digit moves the liquid, and with it this K, by more than
            // `K_CLOSE`. It can close no nearer than that (M92.3a: a
            // separator's gas flashed in its own outlet went round three K's
            // 1e-11 apart).
            let thinnest = (0..n)
                .filter(|&c| z[c] > 0.0)
                .filter_map(|c| k[c].map(|kc| 1.0 - beta + beta * kc))
                .fold(1.0_f64, f64::min);
            let close = K_CLOSE + 4.0 * f64::EPSILON / thinnest;
            // Read each dissolving gas's K back from the liquid it gives.
            let mut moved = false;
            let total: f64 = phases.liquid.iter().sum();
            debug_assert!(total > 0.0, "a liquid cut's x is positive at any β");
            for (share, amount) in shares.iter_mut().zip(&phases.liquid) {
                *share = amount / total;
            }
            for (g, entry) in dissolving_k.iter_mut().enumerate() {
                let gas = self
                    .dissolving_law(entry.0)
                    .expect("listed from self.dissolving");
                let next = gas
                    .coefficient(&shares, shares[entry.0], temperature)
                    .map(|h| h / pressure.value());
                if let Some(h_over_p) = next {
                    if !h_over_p.is_finite() || h_over_p <= 0.0 {
                        return Err(SimError::Numerical(format!(
                            "dissolving gas '{}' at {} K, {} Pa: its law gives K = {h_over_p}; \
                             a K-value must be finite and > 0",
                            slate.get(entry.0).name,
                            temperature.value(),
                            pressure.value()
                        )));
                    }
                }
                // Closed within `K_CLOSE` of the last, or back at the one before
                // it (a two-cycle closes however wide).
                let closed = match (entry.1, next) {
                    (Some(old), Some(new)) => {
                        (new - old).abs() <= close * old.abs()
                            || (substituted[g] && entry.2 == Some(new))
                    }
                    (None, None) => true,
                    _ => false,
                };
                if !closed {
                    moved = true;
                }
                let mut taken = next;
                substituted[g] = true;
                if let (false, Some(old), Some(new)) = (closed, entry.1, next) {
                    let left = new - old;
                    if let Some((before, left_before)) = last[g] {
                        let step = -left * (old - before) / (left - left_before);
                        if left.abs() < left_before.abs()
                            && step.abs() <= SECANT_REACH * left.abs()
                            && old + step > 0.0
                        {
                            taken = Some(old + step);
                            substituted[g] = false;
                        }
                    }
                    last[g] = Some((old, left));
                }
                entry.2 = entry.1;
                entry.1 = taken;
            }
            if !moved {
                return Ok(FlashResult {
                    vapour_fraction: beta,
                    liquid: MoleFractions::from_amounts(&phases.liquid)?,
                    vapour: MoleFractions::from_amounts(&phases.vapour)?,
                });
            }
        }
        Err(SimError::Numerical(format!(
            "gas-and-liquid flash at {} K, {} Pa: the dissolving gas's K did not settle within \
             {DISSOLVING_MAX_ROUNDS} rounds",
            temperature.value(),
            pressure.value()
        )))
    }

    /// Rachford–Rice over finite K's, with each never-dissolving gas a `z/β`
    /// term (Rachford & Rice, *Trans. AIME* 195 (1952)). Returns `β`, and in
    /// `phases` the liquid's and vapour's compositions, not yet normalised (`x = z/(1 +
    /// β(K − 1))`, `y = K·x`, a never-dissolving gas's `y = z/β`): at `β = 1`
    /// the liquid is the incipient dew, as `flash_on_the_line`'s. `start` is
    /// where the search begins, the last round's `β`; `None` the middle.
    fn rachford_rice_with_gases(
        z: &[f64],
        k: &[Option<f64>],
        start: Option<f64>,
        temperature: Kelvin,
        pressure: Pascal,
        phases: &mut PhaseAmounts,
    ) -> Result<f64, SimError> {
        let n = z.len();
        let gas_feed: f64 = (0..n).filter(|&c| k[c].is_none()).map(|c| z[c]).sum();
        let beta = if gas_feed <= 0.0 {
            phases.finite_k.clear();
            phases.finite_k.extend(k.iter().map(|kc| kc.unwrap_or(1.0)));
            rachford_rice(z, &phases.finite_k, start, temperature, pressure)?
        } else {
            let term = |c: usize, beta: f64| -> f64 {
                match k[c] {
                    Some(kc) => z[c] * (kc - 1.0) / (1.0 + beta * (kc - 1.0)),
                    None => z[c] / beta,
                }
            };
            let objective = |beta: f64| -> f64 { (0..n).map(|c| term(c, beta)).sum() };
            let at = |beta: f64| -> (f64, f64, f64) {
                let (mut value, mut slope, mut size) = (0.0, 0.0, 0.0);
                for (zc, kc) in z.iter().zip(k) {
                    let (term, steepness) = match kc {
                        Some(kc) => {
                            let denominator = 1.0 + beta * (kc - 1.0);
                            (
                                zc * (kc - 1.0) / denominator,
                                zc * (kc - 1.0) * (kc - 1.0) / (denominator * denominator),
                            )
                        }
                        None => (zc / beta, zc / (beta * beta)),
                    };
                    value += term;
                    slope += steepness;
                    size += term.abs();
                }
                (value, -slope, n as f64 * f64::EPSILON * size)
            };
            // `f(z_gas) ≥ 0`: each finite term is at least `−z/(1 − z_gas)`,
            // and they sum to at least −1 against the gas's +1.
            if objective(1.0) >= 0.0 {
                1.0
            } else {
                safeguarded_root(at, (gas_feed, 1.0), start, temperature, pressure)?
            }
        };
        for c in 0..n {
            (phases.liquid[c], phases.vapour[c]) = match k[c] {
                Some(kc) => {
                    let liquid = z[c] / (1.0 + beta * (kc - 1.0));
                    (liquid, kc * liquid)
                }
                // A gas the feed holds none of has no share in either phase,
                // where all is liquid (`β = 0`) too.
                None if z[c] <= 0.0 => (0.0, 0.0),
                None => (0.0, z[c] / beta),
            };
        }
        Ok(beta)
    }

    /// The mixed flash at `(T, P)` in the numbers the settle and the density
    /// read.
    fn split(
        &self,
        slate: &Slate,
        feed: &MoleFractions,
        temperature: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
    ) -> Result<MixedSplit, SimError> {
        let result = self.flash(feed, slate, thermo, temperature, pressure)?;
        Self::split_of(&result, slate, feed, temperature, pressure, thermo)
    }

    /// `split`'s numbers from a flash already made at `(T, P)`.
    fn split_of(
        result: &FlashResult,
        slate: &Slate,
        feed: &MoleFractions,
        temperature: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
    ) -> Result<MixedSplit, SimError> {
        let FlashResult {
            vapour_fraction: beta,
            liquid,
            vapour,
        } = result;
        let beta = *beta;
        let vapour_molar_mass = vapour.mean_molar_mass(slate).value();
        let liquid_molar_mass = liquid.mean_molar_mass(slate).value();
        let feed_molar_mass = feed.mean_molar_mass(slate).value();
        let mass_fraction = beta * vapour_molar_mass
            / (beta * vapour_molar_mass + (1.0 - beta) * liquid_molar_mass);
        // The condensing cuts' latent heat in the vapour, per kilogram of the
        // whole stream: β moles of vapour per mole of feed, 1/M̄ moles of feed
        // per kilogram, Σ y_c·Δh_vap,c [J/mol] over the LIQUID cuts only — a
        // gas member has no latent heat on this datum (module docs).
        let mut latent_molar = 0.0;
        for (c, y) in vapour.fractions().iter().enumerate() {
            if *y > 0.0 && slate.get(c).phase == Phase::Liquid {
                latent_molar += y * thermo.dh_vap(slate, c, temperature)?.value();
            }
        }
        let latent = beta * latent_molar / feed_molar_mass;
        // Ideal gas, ρ = P·M̄/(R·T) (docs/DESIGN.md §3a).
        let vapour_density = pressure.value() * vapour_molar_mass / (R_GAS * temperature.value());
        // A dissolved gas takes no volume (`Composition::condensed_density`:
        // hydrogen's partial molar volume in oil is some 20–30 cm³/mol, about
        // 2 % of a gas oil's liquid at x = 0.2; §89.1).
        let liquid_density = liquid.to_mass(slate)?.condensed_density(slate).value();
        let split = MixedSplit {
            mass_fraction,
            latent,
            vapour_density,
            liquid_density,
        };
        if [
            split.mass_fraction,
            split.latent,
            split.vapour_density,
            split.liquid_density,
        ]
        .iter()
        .any(|v| !v.is_finite())
            || split.latent < 0.0
            || split.vapour_density <= 0.0
            || split.liquid_density <= 0.0
        {
            return Err(SimError::Numerical(format!(
                "gas-and-liquid flash at {:.3} K, {:.1} Pa: vapour share {}, latent heat {} J/kg, \
                 densities {} / {} kg/m³ — a flash must give finite, positive properties",
                temperature.value(),
                pressure.value(),
                split.mass_fraction,
                split.latent,
                split.vapour_density,
                split.liquid_density
            )));
        }
        Ok(split)
    }

    /// The isenthalpic flash of a stream holding gas and liquid: its
    /// temperature and vapour at `pressure`, from its liquid-equivalent
    /// temperature (`VapourShare::liquid_equivalent`: the temperature its
    /// enthalpy would have with nothing condensable boiled — its gas carried
    /// at its sensible heat, as always).
    ///
    /// `h(T) + latent(T) = H`, `H = h(T_le)`, searched over `[T_low, T_le]`.
    /// The top: `latent ≥ 0`, so the excess is `≥ 0` at `T_le`. The bottom —
    /// not the bubble point, which a stream with gas in it does not have in
    /// any useful sense — is where `h(T_low) = H − Σ_cond w_c·λ_c`, every
    /// liquid cut boiled: with Trouton's latent heats independent of the
    /// temperature (`TroutonThermo::dh_vap`), the excess there is `(boiled −
    /// all)·λ ≤ 0`. Where a cut's latent heat moves with temperature (a
    /// `cp_vapour` cut) and that fails, the search answers the bottom end.
    ///
    /// **The latent heat booked is `H − h(T*)`, from the energy**, so the
    /// books close to rounding by construction; the vapour's MASS share is
    /// the flash's at `T*` (a gas in the vapour carries no latent heat, so
    /// the M53 trick of dividing the energy by one latent heat does not
    /// apply). At the root the two describe the same vapour.
    fn settle_mixed(
        &self,
        slate: &Slate,
        composition: &Composition,
        liquid_equivalent: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<(Settled, MixedSplit), SimError> {
        let feed = MoleFractions::from_mass(composition, slate)?;
        let target = enthalpy
            .specific_enthalpy(slate, composition, liquid_equivalent)?
            .value();
        let mut all_boiled = 0.0;
        for (c, fraction) in composition.fractions().iter().enumerate() {
            if *fraction > 0.0 && slate.get(c).phase == Phase::Liquid {
                let molar_mass = slate.get(c).molar_mass.value();
                all_boiled +=
                    fraction * thermo.dh_vap(slate, c, liquid_equivalent)?.value() / molar_mass;
            }
        }
        let low = enthalpy
            .temperature_from_enthalpy(slate, composition, target - all_boiled, 1.0)?
            .value();
        // Every trial's flash is kept, so the one the search stops on is the
        // answer's (M92.4d).
        let excess = |t: f64| -> Result<(f64, (f64, MixedSplit)), SimError> {
            let split = self.split(slate, &feed, Kelvin(t), pressure, thermo)?;
            let sensible = enthalpy
                .specific_enthalpy(slate, composition, Kelvin(t))?
                .value();
            Ok((sensible + split.latent - target, (sensible, split)))
        };
        let rounding = ENERGY_CLOSE * (target.abs() + all_boiled);
        let (temperature, (sensible, split)) =
            energy_root(low, liquid_equivalent.value(), rounding, excess)?;
        let latent = (target - sensible).max(0.0);
        let vapour = (split.mass_fraction > 0.0).then_some(VapourShare {
            mass_fraction: split.mass_fraction,
            latent: JPerKg(latent),
            liquid_equivalent,
        });
        Ok((
            Settled {
                temperature: Kelvin(temperature),
                vapour,
            },
            split,
        ))
    }
}

/// The root of `excess` on `[low, high]`, increasing, with what `excess` read
/// there: `temperature_root`'s search and its answers at the ends, stopped as
/// soon as the energy balances within `rounding` [J/kg] (M92.4d, docs/DESIGN.md
/// §89.10). That one closes its bracket to an f64, and half its flashes come
/// after the balance is down to its own noise; boiling plants are anchored on
/// it, so it stays theirs.
fn energy_root<T>(
    low: f64,
    high: f64,
    rounding: f64,
    excess: impl Fn(f64) -> Result<(f64, T), SimError>,
) -> Result<(f64, T), SimError> {
    let (mut low, mut high) = (low, high);
    let (mut high_excess, at_high) = excess(high)?;
    if high_excess <= rounding {
        return Ok((high, at_high));
    }
    let (mut low_excess, at_low) = excess(low)?;
    if low_excess >= -rounding {
        return Ok((low, at_low));
    }
    // Which end moved last: `-1` the low, `1` the high, `0` before the first.
    let mut moved_last = 0i32;
    let (mut width_two_ago, mut width_one_ago) = (high - low, high - low);
    for _ in 0..TEMPERATURE_MAX_EVALUATIONS {
        let width = high - low;
        let secant = (low * high_excess - high * low_excess) / (high_excess - low_excess);
        let inside = secant > low && secant < high;
        let middle = if inside && width <= 0.5 * width_two_ago {
            secant
        } else {
            0.5 * (low + high)
        };
        let (middle_excess, at_middle) = excess(middle)?;
        if middle_excess.abs() <= rounding || width <= 2.0 * f64::EPSILON * high {
            return Ok((middle, at_middle));
        }
        if middle_excess < 0.0 {
            low = middle;
            low_excess = middle_excess;
            if moved_last == -1 {
                high_excess *= 0.5;
            }
            moved_last = -1;
        } else {
            high = middle;
            high_excess = middle_excess;
            if moved_last == 1 {
                low_excess *= 0.5;
            }
            moved_last = 1;
        }
        width_two_ago = width_one_ago;
        width_one_ago = width;
    }
    Err(SimError::Numerical(format!(
        "gas-and-liquid flash: the temperature search did not close [{low}, {high}] K within \
         {TEMPERATURE_MAX_EVALUATIONS} evaluations"
    )))
}

/// A drum's inventory flashed at one temperature and pressure.
enum Trial {
    Phases(Box<DrumContents>),
    /// No gas is left over the liquid.
    AllLiquid,
    /// No liquid is left under the gas.
    AllGas,
}

/// A drum's inventory at one temperature, filling its volume.
enum Filled {
    /// Both phases, or the gas over an empty liquid.
    Phases(Box<DrumContents>),
    Full,
}

impl EquilibriumWithGases {
    /// `mass` kilograms of `feed` flashed at `(T, P)`: the two phases, or
    /// which of them is missing.
    #[allow(clippy::too_many_arguments)] // one argument per input the flash reads
    fn phases_at(
        &self,
        slate: &Slate,
        feed: &MoleFractions,
        mass: f64,
        temperature: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<Trial, SimError> {
        let result = self.flash(feed, slate, thermo, temperature, pressure)?;
        if result.vapour_fraction <= 0.0 {
            return Ok(Trial::AllLiquid);
        }
        if result.vapour_fraction >= 1.0 {
            return Ok(Trial::AllGas);
        }
        let split = Self::split_of(&result, slate, feed, temperature, pressure, thermo)?;
        let gas = result.vapour.to_mass(slate)?;
        // Per kilogram of the gas phase; the flash's is of the whole.
        let gas_latent = split.latent / split.mass_fraction;
        let sensible = enthalpy
            .specific_enthalpy(slate, &gas, temperature)?
            .value();
        let gas_liquid_equivalent =
            enthalpy.temperature_from_enthalpy(slate, &gas, sensible + gas_latent, 1.0)?;
        Ok(Trial::Phases(Box::new(DrumContents {
            pressure,
            gas: DrumPhase {
                mass: Kg(split.mass_fraction * mass),
                composition: gas,
                density: KgPerM3(split.vapour_density),
            },
            liquid: DrumPhase {
                mass: Kg((1.0 - split.mass_fraction) * mass),
                composition: result.liquid.to_mass(slate)?,
                density: KgPerM3(split.liquid_density),
            },
            gas_latent: JPerKg(gas_latent),
            gas_liquid_equivalent,
        })))
    }

    /// `mass` kilograms of `feed`, all gas at `(T, P)` (M92.3b, docs/DESIGN.md
    /// §89.6), over an empty liquid that keeps `start`'s composition and
    /// density. The evaporated cuts carry their latent heat, as in `split_of`.
    #[allow(clippy::too_many_arguments)] // one argument per input the flash reads
    fn gas_alone(
        &self,
        slate: &Slate,
        feed: &MoleFractions,
        mass: f64,
        temperature: Kelvin,
        pressure: Pascal,
        start: &DrumContents,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<DrumContents, SimError> {
        let composition = feed.to_mass(slate)?;
        let molar_mass = feed.mean_molar_mass(slate).value();
        let mut latent = 0.0;
        for (c, y) in feed.fractions().iter().enumerate() {
            if *y > 0.0 && slate.get(c).phase == Phase::Liquid {
                latent += y * thermo.dh_vap(slate, c, temperature)?.value() / molar_mass;
            }
        }
        let sensible = enthalpy
            .specific_enthalpy(slate, &composition, temperature)?
            .value();
        let gas_liquid_equivalent =
            enthalpy.temperature_from_enthalpy(slate, &composition, sensible + latent, 1.0)?;
        Ok(DrumContents {
            pressure,
            gas: DrumPhase {
                mass: Kg(mass),
                composition,
                // Ideal gas, ρ = P·M̄/(R·T) (docs/DESIGN.md §3a).
                density: KgPerM3(pressure.value() * molar_mass / (R_GAS * temperature.value())),
            },
            liquid: DrumPhase {
                mass: Kg(0.0),
                ..start.liquid.clone()
            },
            gas_latent: JPerKg(latent),
            gas_liquid_equivalent,
        })
    }

    /// The pressure at which `mass` kilograms of `feed` fill `volume` at
    /// `temperature`, from `guess`.
    ///
    /// Substitution on Boyle's law, `P' = P·V_gas(P)/(V − V_liquid(P))`:
    /// exact in one step where nothing dissolves or evaporates. A gas that
    /// dissolves makes the step overshoot, by as much again in a nearly full
    /// drum, so later steps are a secant's on the two logarithms' difference,
    /// held between the trials on either side of the answer.
    #[allow(clippy::too_many_arguments)] // one argument per input the flash reads
    fn fill_at(
        &self,
        slate: &Slate,
        feed: &MoleFractions,
        mass: f64,
        volume: CubicMeter,
        temperature: Kelvin,
        start: &DrumContents,
        guess: Pascal,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<Filled, SimError> {
        // The whole as liquid, its gas dissolved and taking no volume, and its
        // molar mass as gas: what a trial with one phase is held against.
        let whole = feed.to_mass(slate)?;
        let all_liquid = mass / whole.condensed_density(slate).value();
        let molar_mass = feed.mean_molar_mass(slate).value();
        let mut log_p = guess.value().ln();
        // The two phases' volume falls as the pressure rises, so every trial
        // is a bound on the answer from one side.
        let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut last: Option<(f64, f64)> = None;
        for _ in 0..DRUM_MAX_STEPS {
            let pressure = Pascal(log_p.exp());
            let next =
                match self.phases_at(slate, feed, mass, temperature, pressure, thermo, enthalpy)? {
                    // Dissolved whole at this pressure: too high a trial, unless
                    // the liquid alone overfills the drum.
                    Trial::AllLiquid => {
                        if all_liquid >= volume.value() {
                            return Ok(Filled::Full);
                        }
                        high = log_p;
                        last = None;
                        f64::NAN
                    }
                    // Evaporated whole: too low a trial, unless the gas is thinner
                    // than the drum already.
                    Trial::AllGas => {
                        let gas =
                            mass * R_GAS * temperature.value() / (molar_mass * pressure.value());
                        if gas <= volume.value() {
                            // Thinner yet, it is all gas still: the ideal
                            // gas's own pressure in the whole drum.
                            let pressure = Pascal(pressure.value() * gas / volume.value());
                            return self
                                .gas_alone(
                                    slate,
                                    feed,
                                    mass,
                                    temperature,
                                    pressure,
                                    start,
                                    thermo,
                                    enthalpy,
                                )
                                .map(|contents| Filled::Phases(Box::new(contents)));
                        }
                        low = log_p;
                        last = None;
                        f64::NAN
                    }
                    Trial::Phases(contents) => {
                        let room = volume.value() - contents.liquid_volume().value();
                        if room <= 0.0 {
                            return Ok(Filled::Full);
                        }
                        let gap = (contents.gas_volume().value() / room).ln();
                        if gap.abs() <= DRUM_PRESSURE_CLOSE {
                            return Ok(Filled::Phases(contents));
                        }
                        if gap > 0.0 {
                            low = log_p;
                        } else {
                            high = log_p;
                        }
                        let step = match last {
                            // `d gap/d ln P` is −1 where nothing dissolves, and
                            // steeper as more does; a secant slope flatter than
                            // that, or rising, is the flash's rounding, and Boyle's
                            // step stands.
                            Some((at, was)) if (gap - was) / (log_p - at) < -0.3 => {
                                -gap * (log_p - at) / (gap - was)
                            }
                            _ => gap,
                        };
                        last = Some((log_p, gap));
                        log_p + step
                    }
                };
            // Kept inside the bounds: halfway between them, or half or twice
            // the pressure where one is still open.
            log_p = if next > low && next < high {
                next
            } else {
                match (low.is_finite(), high.is_finite()) {
                    (true, true) => 0.5 * (low + high),
                    (true, false) => low + std::f64::consts::LN_2,
                    _ => high - std::f64::consts::LN_2,
                }
            };
        }
        Err(SimError::Numerical(format!(
            "its pressure did not settle within {DRUM_MAX_STEPS} steps at {} K",
            temperature.value()
        )))
    }
}

impl LineFlashModel for EquilibriumWithGases {
    /// The drum's temperature and pressure (M92.3a, docs/DESIGN.md §89.5).
    ///
    /// The first law for a rigid drum, on the engine's datum. Real: `U = H −
    /// P·V`, `dU = Σ ṁ·h dt + Q dt`, so `dH = Σ ṁ·h dt + Q dt + V·dP`. The
    /// engine's liquid enthalpy carries no `P/ρ` term, in the drum or in a
    /// stream, so the liquid's own share cancels on both sides and what is left
    /// is the gas's: `dH = Σ ṁ·h dt + Q dt + V_gas·dP`. The gas space's mean
    /// volume over the tick makes that exact for `d(P·V_gas) = P̄·dV_gas +
    /// V̄_gas·dP`: liquid that rises compresses the gas, and warms it.
    fn hold_drum(
        &self,
        slate: &Slate,
        step: &DrumStep<'_>,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<DrumHold, SimError> {
        let mass: f64 = step.masses.iter().sum();
        let composition = Composition::from_weights(step.masses)?;
        let feed = MoleFractions::from_mass(&composition, slate)?;
        let capacity = mass
            * enthalpy
                .spot_cp(slate, &composition, step.temperature)?
                .value();
        let (p_start, v_start) = (step.start.pressure.value(), step.start.gas_volume().value());
        let mut temperature = step.temperature.value();
        let mut guess = step.start.pressure;
        let mut last: Option<(f64, f64)> = None;
        for _ in 0..DRUM_MAX_STEPS {
            let contents = match self.fill_at(
                slate,
                &feed,
                mass,
                step.volume,
                Kelvin(temperature),
                step.start,
                guess,
                thermo,
                enthalpy,
            )? {
                Filled::Phases(contents) => contents,
                Filled::Full => return Ok(DrumHold::Full),
            };
            guess = contents.pressure;
            let held = mass
                * enthalpy
                    .specific_enthalpy(slate, &composition, Kelvin(temperature))?
                    .value()
                + contents.gas.mass.value() * contents.gas_latent.value();
            let squeeze = 0.5
                * (v_start + contents.gas_volume().value())
                * (contents.pressure.value() - p_start);
            let excess = held - step.enthalpy - squeeze;
            // The sensible capacity, until a secant has the real one, which
            // the oil evaporating raises and `V·dP` lowers.
            let slope = match last {
                Some((at, was)) => {
                    let secant = (excess - was) / (temperature - at);
                    if secant > 0.1 * capacity && secant < 100.0 * capacity {
                        secant
                    } else {
                        capacity
                    }
                }
                None => capacity,
            };
            let correction = -excess / slope;
            if correction.abs() <= DRUM_TEMPERATURE_CLOSE {
                return Ok(DrumHold::Holds {
                    temperature: Kelvin(temperature),
                    contents: *contents,
                });
            }
            last = Some((temperature, excess));
            temperature += correction;
            if !temperature.is_finite() || temperature <= 0.0 {
                return Err(SimError::Numerical(format!(
                    "no temperature above absolute zero closes its heat balance (tried \
                     {temperature} K)"
                )));
            }
        }
        Err(SimError::Numerical(format!(
            "its temperature did not settle within {DRUM_MAX_STEPS} steps, last at \
             {temperature} K"
        )))
    }

    /// Bisection on the logarithm of the gas's mass per kilogram of oil: the
    /// liquid's share of the volume falls as gas is added.
    fn fill_drum(
        &self,
        slate: &Slate,
        oil: &Composition,
        gas: &Composition,
        temperature: Kelvin,
        pressure: Pascal,
        volume: CubicMeter,
        liquid_volume: CubicMeter,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<(Vec<f64>, DrumContents), SimError> {
        let target = liquid_volume.value() / volume.value();
        let weights = |log_ratio: f64| -> Vec<f64> {
            oil.fractions()
                .iter()
                .zip(gas.fractions())
                .map(|(o, g)| o + log_ratio.exp() * g)
                .collect()
        };
        let at = |log_ratio: f64| -> Result<Trial, SimError> {
            let masses = weights(log_ratio);
            let feed = MoleFractions::from_mass(&Composition::from_weights(&masses)?, slate)?;
            self.phases_at(
                slate,
                &feed,
                masses.iter().sum(),
                temperature,
                pressure,
                thermo,
                enthalpy,
            )
        };
        // From no gas to speak of to nothing but gas.
        let (mut low, mut high) = (1e-9_f64.ln(), 1e9_f64.ln());
        let mut found = None;
        for _ in 0..200 {
            let mid = 0.5 * (low + high);
            if mid <= low || mid >= high {
                break;
            }
            match at(mid)? {
                Trial::AllLiquid => low = mid,
                Trial::AllGas => high = mid,
                Trial::Phases(contents) => {
                    let share = contents.liquid_volume().value()
                        / (contents.liquid_volume().value() + contents.gas_volume().value());
                    if share > target {
                        low = mid;
                    } else {
                        high = mid;
                    }
                    found = Some((mid, contents));
                }
            }
        }
        let Some((log_ratio, contents)) = found else {
            return Err(SimError::Scenario(format!(
                "no mixture of the oil and the gas stands as both phases at {:.2} °C and {:.3} bar",
                temperature.value() - CELSIUS_ZERO,
                pressure.value() / 1e5
            )));
        };
        // Per kilogram of oil until here: scaled to fill the drum.
        let scale =
            volume.value() / (contents.liquid_volume().value() + contents.gas_volume().value());
        let mut contents = *contents;
        contents.gas.mass = contents.gas.mass * scale;
        contents.liquid.mass = contents.liquid.mass * scale;
        Ok((
            weights(log_ratio).iter().map(|w| w * scale).collect(),
            contents,
        ))
    }

    fn name(&self) -> &'static str {
        if self.condensing.carries_vapour() {
            "equilibrium_with_gases"
        } else {
            "none_with_gases"
        }
    }

    fn carries_vapour(&self) -> bool {
        true
    }

    fn boils_oil(&self) -> bool {
        self.condensing.carries_vapour()
    }

    /// The condensing model's memo is its own: forwarded.
    fn begin_tick(&self) {
        self.condensing.begin_tick();
    }

    /// A supply of liquid boils as `"equilibrium"`'s does; a supply of gas is
    /// the gas it was declared. **A supply holding both is refused** (M92.1
    /// carries single-phase supplies; their meeting at a junction is where
    /// gas and liquid first share a stream).
    fn supply(
        &self,
        slate: &Slate,
        composition: &Composition,
        temperature: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<Option<VapourShare>, SimError> {
        match Self::holds(slate, composition) {
            (false, _) => {
                self.condensing
                    .supply(slate, composition, temperature, pressure, thermo, enthalpy)
            }
            (true, false) => Ok(None),
            (true, true) => Err(SimError::Scenario(
                "a supply holding both a gas and a liquid cut: supplies are one phase on \
                 a plant that carries gas and liquid in one stream so far; let two supplies meet at a \
                 junction instead (docs/DESIGN.md §89.1)"
                    .to_string(),
            )),
        }
    }

    fn settle(
        &self,
        slate: &Slate,
        composition: &Composition,
        liquid_equivalent: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<Settled, SimError> {
        match Self::holds(slate, composition) {
            (false, _) => self.condensing.settle(
                slate,
                composition,
                liquid_equivalent,
                pressure,
                thermo,
                enthalpy,
            ),
            (true, false) => Ok(Settled {
                temperature: liquid_equivalent,
                vapour: None,
            }),
            (true, true) => self
                .settle_mixed(
                    slate,
                    composition,
                    liquid_equivalent,
                    pressure,
                    thermo,
                    enthalpy,
                )
                .map(|(settled, _)| settled),
        }
    }

    /// A catalyst bed's stream at its own temperature (M92.2c, docs/DESIGN.md
    /// §89.4), by what the stream holds, as `settle`:
    ///
    /// - **both** — this model's flash at `(T, P)`: `split`'s numbers, and
    ///   each gas member's partial pressure `y·P` in the vapour it gives;
    /// - **no gas member** — the condensing model's supply flash at `(T, P)`,
    ///   the isothermal flash `settle` would settle a boiling oil against;
    ///   the liquid's density is the whole stream's condensed one (a bed of
    ///   oil boiling away is past what this slice models, and its hydrogen
    ///   partial pressure is zero, so nothing reacts);
    /// - **no liquid cut** — all vapour, no latent heat, no liquid.
    fn held_split(
        &self,
        slate: &Slate,
        composition: &Composition,
        temperature: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<Option<HeldSplit>, SimError> {
        let n = slate.len();
        let held = match Self::holds(slate, composition) {
            (true, true) => {
                let feed = MoleFractions::from_mass(composition, slate)?;
                let result = self.flash(&feed, slate, thermo, temperature, pressure)?;
                let split = Self::split_of(&result, slate, &feed, temperature, pressure, thermo)?;
                let gas_partial_pressure = (0..n)
                    .map(|c| match slate.get(c).phase {
                        Phase::Gas => Pascal(result.vapour.fractions()[c] * pressure.value()),
                        Phase::Liquid => Pascal(0.0),
                    })
                    .collect();
                HeldSplit {
                    vapour_mass_fraction: split.mass_fraction,
                    latent: JPerKg(split.latent),
                    gas_partial_pressure,
                    liquid_density: Some(KgPerM3(split.liquid_density)),
                }
            }
            (false, _) => {
                let boiled = self.condensing.supply(
                    slate,
                    composition,
                    temperature,
                    pressure,
                    thermo,
                    enthalpy,
                )?;
                HeldSplit {
                    vapour_mass_fraction: boiled.map_or(0.0, |v| v.mass_fraction),
                    latent: boiled.map_or(JPerKg(0.0), |v| v.latent),
                    gas_partial_pressure: vec![Pascal(0.0); n],
                    liquid_density: Some(composition.condensed_density(slate)),
                }
            }
            (true, false) => {
                let feed = MoleFractions::from_mass(composition, slate)?;
                HeldSplit {
                    vapour_mass_fraction: 1.0,
                    latent: JPerKg(0.0),
                    gas_partial_pressure: feed
                        .fractions()
                        .iter()
                        .map(|y| Pascal(y * pressure.value()))
                        .collect(),
                    liquid_density: None,
                }
            }
        };
        Ok(Some(held))
    }

    /// **Always answered for a stream holding both** — even when every bit of
    /// its gas is dissolved and nothing boils: the caller's single-phase
    /// density (`Composition::density_at`) has no answer for a stream of gas
    /// and liquid.
    fn density(
        &self,
        slate: &Slate,
        composition: &Composition,
        liquid_equivalent: Kelvin,
        pressure: Pascal,
        thermo: &dyn ThermoModel,
        enthalpy: &dyn EnthalpyModel,
    ) -> Result<Option<TwoPhaseDensity>, SimError> {
        match Self::holds(slate, composition) {
            (false, _) => self.condensing.density(
                slate,
                composition,
                liquid_equivalent,
                pressure,
                thermo,
                enthalpy,
            ),
            (true, false) => Ok(None),
            (true, true) => {
                let (settled, split) = self.settle_mixed(
                    slate,
                    composition,
                    liquid_equivalent,
                    pressure,
                    thermo,
                    enthalpy,
                )?;
                let q = settled.vapour.map_or(0.0, |v| v.mass_fraction);
                // Homogeneous equilibrium: 1/ρ = q/ρ_v + (1 − q)/ρ_l (Wallis
                // 1969, ch. 2), as `EquilibriumLineFlash::density`.
                let liquid_volume = (1.0 - q) / split.liquid_density;
                let specific_volume = q / split.vapour_density + liquid_volume;
                Ok(Some(TwoPhaseDensity {
                    mixture: KgPerM3(1.0 / specific_volume),
                    liquid_volume_share: liquid_volume / specific_volume,
                    vapour: KgPerM3(q / specific_volume),
                }))
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    //! The gas-and-liquid flash against `tools/steptime/prototypes/m92_1/
    //! hand_flash.py`, an independent hand calculation (plain bisection and
    //! substitution), and the three answers' boundaries.

    use super::*;
    use crate::{ConstantEnthalpy, TroutonThermo};
    use refinery_core::components::PseudoComponent;
    use refinery_core::energy::T_REF;
    use refinery_core::units::{JPerKgK, KgPerMol};

    thread_local! {
        /// Rounds of a dissolving gas's substitution, for the tests to count.
        pub(super) static ROUNDS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// The secant step finds the law's own fixed point, `y·P = H(x, T)·x`,
    /// everywhere a hydrocracker's streams go, and in few rounds: substituted
    /// alone they took 17 each on such a plant (M92.4c, docs/DESIGN.md §89.9).
    #[test]
    fn the_dissolved_gas_closes_its_law_in_few_rounds() {
        let (model, slate) = (model(), slate());
        let (mut flashes, mut two_phase) = (0, 0);
        ROUNDS.with(|rounds| rounds.set(0));
        for celsius in [20.0, 50.0, 150.0, 250.0, 340.0, 400.0, 450.0] {
            for bar in [2.0, 20.0, 80.0, 150.0, 200.0] {
                for share in [0.001, 0.01, 0.05, 0.1, 0.5, 0.95] {
                    let oil = 1.0 - share;
                    let mass = Composition::from_weights(&[0.4 * oil, 0.6 * oil, share]);
                    let feed = MoleFractions::from_mass(&mass.unwrap(), &slate).unwrap();
                    let (t, p) = (Kelvin(celsius + 273.15), Pascal(bar * 1e5));
                    let flashed = model
                        .flash(&feed, &slate, &TroutonThermo::new(), t, p)
                        .unwrap();
                    flashes += 1;
                    let beta = flashed.vapour_fraction;
                    if beta <= 0.0 || beta >= 1.0 {
                        continue;
                    }
                    two_phase += 1;
                    let (x, y) = (flashed.liquid.fractions(), flashed.vapour.fractions());
                    let h = model.dissolving[0].coefficient(x, x[2], t).unwrap();
                    let held = h * x[2] / (y[2] * p.value()) - 1.0;
                    assert!(held.abs() < 1e-9, "{celsius} C {bar} bar {share}: {held}");
                    for c in 0..3 {
                        let z = beta * y[c] + (1.0 - beta) * x[c];
                        assert!((z - feed.fractions()[c]).abs() < 1e-12);
                    }
                }
            }
        }
        assert!(two_phase > 100, "{two_phase} of {flashes} in two phases");
        let each = f64::from(ROUNDS.with(|rounds| rounds.get())) / f64::from(flashes);
        assert!(each < 6.0, "{each} rounds a flash");
    }

    /// Methane beside the hydrogen (M92.4e, docs/DESIGN.md §89.11): each gas
    /// closes its own law in few rounds, whatever the other does, and a gas the
    /// slate knows but the stream does not hold changes nothing.
    #[test]
    fn two_dissolved_gases_close_their_laws_in_few_rounds() {
        let (one, one_slate) = (model(), slate());
        let (model, slate) = with_methane();
        let (mut flashes, mut two_phase, mut most) = (0, 0, 0);
        let mut all = 0;
        for celsius in [20.0, 50.0, 150.0, 250.0, 340.0, 400.0, 450.0] {
            for bar in [2.0, 20.0, 80.0, 150.0, 200.0] {
                for share in [1e-6, 0.001, 0.01, 0.05, 0.1, 0.5, 0.95] {
                    let (t, p) = (Kelvin(celsius + 273.15), Pascal(bar * 1e5));
                    let oil = 1.0 - share;
                    let at = |methane: f64| {
                        let held = [0.4 * oil, 0.6 * oil, share * (1.0 - methane)];
                        let mass = Composition::from_weights(&[
                            held[0],
                            held[1],
                            held[2],
                            share * methane,
                        ]);
                        let feed = MoleFractions::from_mass(&mass.unwrap(), &slate).unwrap();
                        ROUNDS.with(|rounds| rounds.set(0));
                        let flashed = model.flash(&feed, &slate, &TroutonThermo::new(), t, p);
                        (feed, flashed.unwrap(), ROUNDS.with(|rounds| rounds.get()))
                    };
                    for methane in [0.01, 0.25, 0.7, 0.99, 1.0] {
                        let (feed, flashed, rounds) = at(methane);
                        flashes += 1;
                        all += rounds;
                        most = most.max(rounds);
                        let beta = flashed.vapour_fraction;
                        if beta <= 0.0 || beta >= 1.0 {
                            continue;
                        }
                        two_phase += 1;
                        let (x, y) = (flashed.liquid.fractions(), flashed.vapour.fractions());
                        for gas in &model.dissolving {
                            if x[gas.gas] <= 0.0 {
                                continue;
                            }
                            let h = gas.coefficient(x, x[gas.gas], t).unwrap();
                            let held = h * x[gas.gas] / (y[gas.gas] * p.value()) - 1.0;
                            assert!(held.abs() < 1e-9, "{celsius} C {bar} bar {share}: {held}");
                        }
                        for c in 0..4 {
                            let z = beta * y[c] + (1.0 - beta) * x[c];
                            assert!((z - feed.fractions()[c]).abs() < 1e-12);
                        }
                    }
                    let (_, none, _) = at(0.0);
                    let mass = Composition::from_weights(&[0.4 * oil, 0.6 * oil, share]).unwrap();
                    let feed = MoleFractions::from_mass(&mass, &one_slate).unwrap();
                    let alone = one
                        .flash(&feed, &one_slate, &TroutonThermo::new(), t, p)
                        .unwrap();
                    let alike = |a: f64, b: f64| assert!((a - b).abs() < 1e-11, "{a} / {b}");
                    alike(none.vapour_fraction, alone.vapour_fraction);
                    for c in 0..3 {
                        alike(none.liquid.fractions()[c], alone.liquid.fractions()[c]);
                        alike(none.vapour.fractions()[c], alone.vapour.fractions()[c]);
                    }
                }
            }
        }
        assert!(two_phase > 400, "{two_phase} of {flashes} in two phases");
        let each = f64::from(all) / f64::from(flashes);
        println!("{each} rounds a flash, {most} at most, {two_phase} of {flashes}");
        assert!(each < 7.0, "{each} rounds a flash");
        assert!(most < 25, "{most} rounds in the worst flash");
    }

    /// `slate` and `model` with methane: its constants fitted to the IUPAC
    /// Solubility Data Series 27/28 (`tools/steptime/prototypes/m92_4/
    /// methane_fit.py`), diesel standing in as n-hexadecane, gas oil as
    /// n-eicosane.
    fn with_methane() -> (EquilibriumWithGases, Slate) {
        let mut members: Vec<PseudoComponent> = slate().iter().cloned().collect();
        members.push(PseudoComponent {
            name: "methane".into(),
            tb: Kelvin(-161.5 + 273.15),
            molar_mass: KgPerMol(0.016043),
            cp: JPerKgK(2_230.0),
            ..members[2].clone()
        });
        let law = |a: f64, c: f64| {
            Some(HenryLaw {
                a: Pascal(a * 1e6),
                b: Pascal(27.585361e6),
                c: PascalPerKelvin(c * 1e6),
                held_above: Kelvin(150.05 + 273.15),
            })
        };
        let mut dissolving = model().dissolving;
        dissolving[0].laws.push(None);
        dissolving.push(DissolvingGas {
            gas: 3,
            laws: vec![
                law(15.675396, 0.05565053),
                law(15.293633, 0.04179294),
                None,
                None,
            ],
        });
        (
            EquilibriumWithGases::new(dissolving).unwrap(),
            Slate::new(members).unwrap(),
        )
    }

    fn cut(name: &str, tb_c: f64, molar_mass: f64, density: f64, cp: f64) -> PseudoComponent {
        PseudoComponent {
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
        }
    }

    /// Diesel and gas oil (the joined plant's cuts) and hydrogen.
    pub(crate) fn slate() -> Slate {
        Slate::new(vec![
            cut("diesel", 300.0, 0.22, 850.0, 2500.0),
            cut("gas_oil", 380.0, 0.30, 900.0, 2400.0),
            PseudoComponent {
                name: "hydrogen".into(),
                tb: Kelvin(-252.87 + 273.15),
                molar_mass: KgPerMol(0.002016),
                density: None,
                cp: JPerKgK(14_300.0),
                cp_shape: None,
                phase: Phase::Gas,
                dh_vap: None,
                cp_vapour: None,
                free_water: false,
            },
        ])
        .unwrap()
    }

    /// Guo 2022's fits (mmc1.xlsx): diesel stands in as n-octadecane, gas oil
    /// as n-eicosane, each held at 150.05 °C, its hottest point in Fig. 2.
    pub(crate) fn model() -> EquilibriumWithGases {
        let law = |a: f64, b: f64, c: f64| HenryLaw {
            a: Pascal(a * 1e6),
            b: Pascal(b * 1e6),
            c: PascalPerKelvin(c * 1e6),
            held_above: Kelvin(150.05 + 273.15),
        };
        EquilibriumWithGases::new(vec![DissolvingGas {
            gas: 2,
            laws: vec![
                Some(law(97.8515548924796, 85.4328148338669, -0.316860607148077)),
                Some(law(117.557178296422, 97.048355832364, -0.371143835278972)),
                None,
            ],
        }])
        .unwrap()
    }

    /// `"none_with_gases"` (M92.5a, docs/DESIGN.md §89.14): a stream of both
    /// is `"equilibrium_with_gases"`'s to the bit; an oil alone, which that
    /// model boils at 400 °C and 1 bar, stays the liquid it was.
    #[test]
    fn still_oil_boils_only_where_gas_is() {
        let still = EquilibriumWithGases {
            condensing: Box::new(crate::NoLineFlash),
            dissolving: model().dissolving,
        };
        let (boils, slate) = (model(), slate());
        let (thermo, enthalpy) = (TroutonThermo::new(), ConstantEnthalpy);
        let (t, p) = (Kelvin(673.15), Pascal(1e5));
        let settle = |model: &EquilibriumWithGases, stream: &Composition| {
            model
                .settle(&slate, stream, t, p, &thermo, &enthalpy)
                .unwrap()
        };
        assert_eq!(settle(&still, &feed()), settle(&boils, &feed()));
        let oil = Composition::from_weights(&[3.0, 11.5, 0.0]).unwrap();
        assert!(settle(&boils, &oil).vapour.is_some());
        let settled = settle(&still, &oil);
        assert_eq!((settled.temperature, settled.vapour), (t, None));
        let density = still
            .density(&slate, &oil, t, p, &thermo, &enthalpy)
            .unwrap();
        assert!(density.is_none());
        assert_eq!((still.boils_oil(), boils.boils_oil()), (false, true));
        assert_eq!(
            (still.name(), boils.name()),
            ("none_with_gases", "equilibrium_with_gases")
        );
        assert!(still.carries_vapour());
    }

    /// 3.0 kg/s diesel, 11.5 kg/s gas oil, 2.06 kg/s hydrogen, as mass
    /// fractions.
    pub(crate) fn feed() -> Composition {
        Composition::from_weights(&[3.0, 11.5, 2.06]).unwrap()
    }

    fn close(found: f64, expected: f64, what: &str) {
        assert!(
            (found - expected).abs() <= 1e-9 * expected.abs().max(1e-12),
            "{what}: {found} against the hand calculation's {expected}"
        );
    }

    /// The hand reference's three states: the bed (395 °C, 150 bar, the law
    /// held), the separator (65 °C, inside the law's data) and the bed
    /// depressured to 2 bar (all vapour; the incipient dew's hydrogen).
    #[test]
    fn the_flash_matches_the_hand_calculation() {
        let slate = slate();
        let model = model();
        let z = MoleFractions::from_mass(&feed(), &slate).unwrap();
        for (kelvin, pascal, beta, x_h2) in [
            (668.15, 150e5, 0.952596096228405, 0.191267372257677),
            (338.15, 150e5, 0.943343357929911, 0.145783680271983),
            (668.15, 2e5, 1.0, 0.045583223176062),
        ] {
            let found = model
                .flash(
                    &z,
                    &slate,
                    &TroutonThermo::new(),
                    Kelvin(kelvin),
                    Pascal(pascal),
                )
                .unwrap();
            close(found.vapour_fraction, beta, "vapour fraction");
            close(found.liquid.fractions()[2], x_h2, "hydrogen in the liquid");
        }
        let split = model
            .split(
                &slate,
                &z,
                Kelvin(338.15),
                Pascal(150e5),
                &TroutonThermo::new(),
            )
            .unwrap();
        close(split.mass_fraction, 0.123333517566404, "vapour mass share");
    }

    /// The settle closes the energy to rounding, its vapour carries the
    /// latent heat the flash gives at the settled temperature, and hydrogen
    /// contributes none.
    #[test]
    fn the_settle_closes_the_books() {
        let slate = slate();
        let model = model();
        let thermo = TroutonThermo::new();
        let composition = feed();
        for (le, pascal) in [
            (700.0, 150e5),
            (668.15, 150e5),
            (420.0, 150e5),
            (668.15, 10e5),
        ] {
            let settled = model
                .settle(
                    &slate,
                    &composition,
                    Kelvin(le),
                    Pascal(pascal),
                    &thermo,
                    &ConstantEnthalpy,
                )
                .unwrap();
            let vapour = settled.vapour.expect("hydrogen is mostly vapour");
            let target = ConstantEnthalpy
                .specific_enthalpy(&slate, &composition, Kelvin(le))
                .unwrap()
                .value();
            let sensible = ConstantEnthalpy
                .specific_enthalpy(&slate, &composition, settled.temperature)
                .unwrap()
                .value();
            assert!(
                (sensible + vapour.latent.value() - target).abs() <= 1e-9 * target.abs(),
                "books: {sensible} + {} against {target}",
                vapour.latent.value()
            );
            let z = MoleFractions::from_mass(&composition, &slate).unwrap();
            let split = model
                .split(&slate, &z, settled.temperature, Pascal(pascal), &thermo)
                .unwrap();
            assert!(
                (split.latent - vapour.latent.value()).abs() <= 1e-6 * split.latent.max(1.0),
                "the energy's latent heat {} against the flash's {} at {} K",
                vapour.latent.value(),
                split.latent,
                settled.temperature.value()
            );
            assert!(settled.temperature.value() < le);
            assert!(vapour.mass_fraction > 0.12 && vapour.mass_fraction <= 1.0);
        }
    }

    /// A stream with no gas is `"equilibrium"`'s to the bit; one with no
    /// liquid is the gas it was declared.
    #[test]
    fn a_one_phase_stream_is_the_older_models_answer() {
        let slate = slate();
        let model = model();
        let thermo = TroutonThermo::new();
        let oil = Composition::from_weights(&[0.3, 0.7, 0.0]).unwrap();
        let reference = EquilibriumLineFlash::default();
        for (le, pascal) in [(668.15, 1.5e5), (668.15, 150e5), (560.0, 0.4e5)] {
            let ours = model
                .settle(
                    &slate,
                    &oil,
                    Kelvin(le),
                    Pascal(pascal),
                    &thermo,
                    &ConstantEnthalpy,
                )
                .unwrap();
            let theirs = reference
                .settle(
                    &slate,
                    &oil,
                    Kelvin(le),
                    Pascal(pascal),
                    &thermo,
                    &ConstantEnthalpy,
                )
                .unwrap();
            assert_eq!(ours, theirs);
            assert_eq!(
                model
                    .density(
                        &slate,
                        &oil,
                        Kelvin(le),
                        Pascal(pascal),
                        &thermo,
                        &ConstantEnthalpy
                    )
                    .unwrap(),
                reference
                    .density(
                        &slate,
                        &oil,
                        Kelvin(le),
                        Pascal(pascal),
                        &thermo,
                        &ConstantEnthalpy
                    )
                    .unwrap()
            );
        }
        let gas = Composition::pure(3, 2);
        let settled = model
            .settle(
                &slate,
                &gas,
                Kelvin(340.0),
                Pascal(150e5),
                &thermo,
                &ConstantEnthalpy,
            )
            .unwrap();
        assert_eq!(
            settled,
            Settled {
                temperature: Kelvin(340.0),
                vapour: None
            }
        );
        assert_eq!(
            model
                .density(
                    &slate,
                    &gas,
                    Kelvin(340.0),
                    Pascal(150e5),
                    &thermo,
                    &ConstantEnthalpy
                )
                .unwrap(),
            None
        );
        assert!(model
            .supply(
                &slate,
                &feed(),
                Kelvin(340.0),
                Pascal(150e5),
                &thermo,
                &ConstantEnthalpy
            )
            .is_err());
    }

    /// A trace of hydrogen in cold oil dissolves whole: nothing boils, and
    /// the density is still answered — the liquid's, the gas taking no room.
    #[test]
    fn hydrogen_dissolved_whole_still_has_a_density() {
        let slate = slate();
        let model = model();
        let thermo = TroutonThermo::new();
        let trace = Composition::from_weights(&[3.0, 11.5, 0.0001]).unwrap();
        let settled = model
            .settle(
                &slate,
                &trace,
                Kelvin(338.15),
                Pascal(150e5),
                &thermo,
                &ConstantEnthalpy,
            )
            .unwrap();
        assert_eq!(settled.temperature, Kelvin(338.15));
        assert!(settled.vapour.is_none());
        let density = model
            .density(
                &slate,
                &trace,
                Kelvin(338.15),
                Pascal(150e5),
                &thermo,
                &ConstantEnthalpy,
            )
            .unwrap()
            .expect("a stream of gas and liquid is always answered");
        // The cuts' volumes alone: 1/ρ = Σ w/ρ over the oil, the hydrogen's
        // mass counted, its volume not.
        let expected = 1.0 / ((3.0 / 14.5001) / 850.0 + (11.5 / 14.5001) / 900.0);
        close(density.mixture.value(), expected, "liquid density");
        assert_eq!(density.liquid_volume_share, 1.0);
    }

    /// Above a law's hottest point it is read there: the K at 500 °C is the
    /// K at 150.05 °C for the same liquid.
    #[test]
    fn the_law_is_held_above_its_data() {
        let law = model().dissolving[0].clone();
        let liquid = [0.2, 0.6, 0.2];
        let at = |celsius: f64| {
            law.coefficient(&liquid, 0.2, Kelvin(celsius + 273.15))
                .unwrap()
        };
        assert_eq!(at(500.0), at(150.05));
        assert!(
            at(100.0) > at(150.05),
            "c is negative: H falls as the oil heats"
        );
        assert_eq!(law.coefficient(&[0.0, 0.0, 1.0], 1.0, Kelvin(400.0)), None);
    }

    fn drum_mass(contents: &DrumContents, c: usize) -> f64 {
        contents.gas.mass.value() * contents.gas.composition.fractions()[c]
            + contents.liquid.mass.value() * contents.liquid.composition.fractions()[c]
    }

    /// A drum of gas oil under a gas that dissolves in nothing (M92.3a,
    /// docs/DESIGN.md §89.5), by hand: filling, a sealed drum heated (its gas
    /// at `cv = cp − R/M`), and oil pumped in, which compresses the gas.
    #[test]
    fn a_drum_matches_the_hand_calculation() {
        let slate = slate();
        let model = EquilibriumWithGases::new(Vec::new()).unwrap();
        let (thermo, enthalpy) = (TroutonThermo::new(), ConstantEnthalpy);
        let (volume, level_volume) = (CubicMeter(10.0), CubicMeter(4.0));
        let (t0, p0) = (Kelvin(320.0), Pascal(100.0e5));
        let oil = Composition::pure(3, 1);
        let (masses, start) = model
            .fill_drum(
                &slate,
                &oil,
                &Composition::pure(3, 2),
                t0,
                p0,
                volume,
                level_volume,
                &thermo,
                &enthalpy,
            )
            .unwrap();
        // 4 m³ of oil at 900 kg/m³; 6 m³ of gas at P·M/(R·T).
        let (oil_mass, gas_mass) = (3600.0, 6.0 * 100.0e5 * 0.002016 / (R_GAS * 320.0));
        let near = |found: f64, expected: f64, relative: f64, what: &str| {
            assert!(
                (found / expected - 1.0).abs() < relative,
                "{what}: {found}, by hand {expected}"
            );
        };
        // 1e-6: gas oil's own vapour, some 1e-8 of the gas by mole.
        near(masses[1], oil_mass, 1e-6, "the oil");
        near(masses[2], gas_mass, 1e-5, "the gas");
        let h0 = enthalpy
            .specific_enthalpy(&slate, &Composition::from_weights(&masses).unwrap(), t0)
            .unwrap()
            .value()
            * masses.iter().sum::<f64>()
            + start.gas.mass.value() * start.gas_latent.value();
        let hold = |masses: &[f64], h: f64| {
            let step = DrumStep {
                masses,
                volume,
                enthalpy: h,
                temperature: t0,
                start: &start,
            };
            match model.hold_drum(&slate, &step, &thermo, &enthalpy).unwrap() {
                DrumHold::Holds {
                    temperature,
                    contents,
                } => (temperature.value(), contents),
                other => panic!("{other:?}"),
            }
        };
        let gas_cv = 14_300.0 - R_GAS / 0.002016;
        // Sealed and heated by 50 MJ.
        let (t, contents) = hold(&masses, h0 + 50.0e6);
        let rise = 50.0e6 / (oil_mass * 2400.0 + gas_mass * gas_cv);
        near(t - 320.0, rise, 1e-4, "the rise");
        near(
            contents.pressure.value(),
            100.0e5 * (320.0 + rise) / 320.0,
            1e-6,
            "the heated pressure",
        );
        // 0.1 m³ more oil, at the drum's own temperature: the gas takes the
        // work P̄·ΔV, and all the drum shares its warmth.
        let more = [masses[0], masses[1] + 90.0, masses[2]];
        let (t, contents) = hold(&more, h0 + 90.0 * 2400.0 * (320.0 - T_REF.value()));
        let squeezed = 100.0e5 * 6.0 / 5.9;
        let rise =
            0.5 * (100.0e5 + squeezed) * 0.1 / ((oil_mass + 90.0) * 2400.0 + gas_mass * gas_cv);
        near(t - 320.0, rise, 2e-3, "the warming by compression");
        near(
            contents.pressure.value(),
            squeezed * (320.0 + rise) / 320.0,
            1e-6,
            "the squeezed pressure",
        );
    }

    /// Over the drum's whole range: a filled drum holds itself, its phases are
    /// what the flash gives at its own state, and its parts add up.
    #[test]
    fn a_filled_drum_holds_itself() {
        let (slate, model) = (slate(), model());
        let (thermo, enthalpy) = (TroutonThermo::new(), ConstantEnthalpy);
        let volume = CubicMeter(10.0);
        let oil = Composition::from_weights(&[1.0, 3.0, 0.0]).unwrap();
        for t in [300.0, 400.0, 600.0] {
            for bar in [5.0, 60.0, 180.0] {
                for share in [0.01, 0.4, 0.94] {
                    let (masses, start) = model
                        .fill_drum(
                            &slate,
                            &oil,
                            &Composition::pure(3, 2),
                            Kelvin(t),
                            Pascal(bar * 1e5),
                            volume,
                            CubicMeter(share * 10.0),
                            &thermo,
                            &enthalpy,
                        )
                        .unwrap();
                    let what = format!("{t} K, {bar} bar, {share} liquid");
                    assert!(
                        (start.liquid_volume().value() / (share * 10.0) - 1.0).abs() < 1e-9,
                        "{what}"
                    );
                    let mass: f64 = masses.iter().sum();
                    for (c, held) in masses.iter().enumerate() {
                        let found = drum_mass(&start, c);
                        assert!((found - held).abs() < 1e-9 * mass, "{what}: {c}");
                    }
                    let whole = Composition::from_weights(&masses).unwrap();
                    let h = mass
                        * enthalpy
                            .specific_enthalpy(&slate, &whole, Kelvin(t))
                            .unwrap()
                            .value()
                        + start.gas.mass.value() * start.gas_latent.value();
                    // Started 3 K off: the same state is found again.
                    let step = DrumStep {
                        masses: &masses,
                        volume,
                        enthalpy: h,
                        temperature: Kelvin(t + 3.0),
                        start: &start,
                    };
                    let DrumHold::Holds {
                        temperature,
                        contents,
                    } = model.hold_drum(&slate, &step, &thermo, &enthalpy).unwrap()
                    else {
                        panic!("{what}: not held");
                    };
                    assert!((temperature.value() - t).abs() < 1e-7, "{what}");
                    assert!(
                        (contents.pressure.value() / start.pressure.value() - 1.0).abs() < 1e-8,
                        "{what}"
                    );
                }
            }
        }
    }

    /// Past the brim there is no such drum, and the model says so; empty of
    /// liquid it is a drum of gas (M92.3b, docs/DESIGN.md §89.6).
    #[test]
    fn a_drum_past_its_ends() {
        let (slate, model) = (slate(), model());
        let (thermo, enthalpy) = (TroutonThermo::new(), ConstantEnthalpy);
        let (masses, start) = model
            .fill_drum(
                &slate,
                &Composition::pure(3, 1),
                &Composition::pure(3, 2),
                Kelvin(340.0),
                Pascal(120.0e5),
                CubicMeter(10.0),
                CubicMeter(5.0),
                &thermo,
                &enthalpy,
            )
            .unwrap();
        let ask = |masses: &[f64]| {
            let whole = Composition::from_weights(masses).unwrap();
            let h = masses.iter().sum::<f64>()
                * enthalpy
                    .specific_enthalpy(&slate, &whole, Kelvin(340.0))
                    .unwrap()
                    .value();
            let step = DrumStep {
                masses,
                volume: CubicMeter(10.0),
                enthalpy: h,
                temperature: Kelvin(340.0),
                start: &start,
            };
            model.hold_drum(&slate, &step, &thermo, &enthalpy).unwrap()
        };
        // 11 m³ of oil in 10; and oil enough to evaporate whole.
        assert_eq!(ask(&[0.0, 9900.0, masses[2]]), DrumHold::Full);
        // The gas alone, by hand: P·V = n·R·T, the oil's trace evaporated in it.
        let DrumHold::Holds {
            temperature,
            contents,
        } = ask(&[0.0, 1e-9, masses[2]])
        else {
            panic!("not held");
        };
        assert_eq!(contents.liquid.mass.value(), 0.0);
        assert_eq!(contents.liquid.density, start.liquid.density);
        let ideal = masses[2] / 0.002016 * R_GAS * temperature.value() / 10.0;
        assert!((contents.pressure.value() / ideal - 1.0).abs() < 1e-9);
        assert!(contents.gas_latent.value() > 0.0);
    }

    /// The settle's search stops where the older one does (M92.4d, docs/
    /// DESIGN.md §89.10): the temperature `temperature_root` closes on, over a
    /// hydrocracker's range, in at most two thirds of its flashes.
    #[test]
    fn the_settle_stops_at_the_older_searchs_root() {
        let (slate, model, feed) = (slate(), model(), feed());
        let (thermo, enthalpy) = (TroutonThermo::new(), ConstantEnthalpy);
        let moles = MoleFractions::from_mass(&feed, &slate).unwrap();
        let h = |t: f64| {
            enthalpy
                .specific_enthalpy(&slate, &feed, Kelvin(t))
                .unwrap()
                .value()
        };
        let (mut ours, mut theirs) = (0u32, 0u32);
        for le in [320.0, 450.0, 600.0, 700.0] {
            for bar in [5.0, 40.0, 150.0] {
                let pressure = Pascal(bar * 1e5);
                let excess = |t: f64| -> Result<f64, SimError> {
                    let split = model.split(&slate, &moles, Kelvin(t), pressure, &thermo)?;
                    Ok(h(t) + split.latent - h(le))
                };
                let count = std::cell::Cell::new(0u32);
                let old = crate::line_flash::temperature_root(250.0, le, |t| {
                    count.set(count.get() + 1);
                    excess(t)
                })
                .unwrap();
                theirs += count.replace(0);
                let (new, ()) = energy_root(250.0, le, ENERGY_CLOSE * 2e6, |t| {
                    count.set(count.get() + 1);
                    Ok((excess(t)?, ()))
                })
                .unwrap();
                ours += count.get();
                assert!((new - old).abs() < 1e-9, "{le} K, {bar} bar: {new} / {old}");
            }
        }
        assert!(3 * ours <= 2 * theirs, "{ours} flashes against {theirs}");
    }
}
