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
use refinery_core::traits::{
    EnthalpyModel, HeldSplit, LineFlashModel, Settled, ThermoModel, TwoPhaseDensity, VapourShare,
};
use refinery_core::units::{JPerKg, Kelvin, KgPerM3, Pascal, PascalPerKelvin, R_GAS};

use crate::flash::FlashResult;
use crate::line_flash::{rachford_rice, safeguarded_root, temperature_root, EquilibriumLineFlash};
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
        (weight > 0.0).then(|| sum / weight)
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

/// Gas and liquid in one stream: `[fidelity] line_flash =
/// "equilibrium_with_gases"` (module docs).
pub struct EquilibriumWithGases {
    /// The model a stream with no gas in it is handed to, whole.
    condensing: EquilibriumLineFlash,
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
            condensing: EquilibriumLineFlash::default(),
            dissolving,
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
        for _ in 0..DISSOLVING_MAX_ROUNDS {
            for (gas, kg, _) in &dissolving_k {
                k[*gas] = *kg;
            }
            let (beta, liquid, vapour) =
                Self::rachford_rice_with_gases(z, &k, temperature, pressure)?;
            // Read each dissolving gas's K back from the liquid it gives.
            let mut moved = false;
            for entry in dissolving_k.iter_mut() {
                let gas = self
                    .dissolving_law(entry.0)
                    .expect("listed from self.dissolving");
                let total: f64 = liquid.iter().sum();
                let shares: Vec<f64> = liquid.iter().map(|amount| amount / total).collect();
                debug_assert!(total > 0.0, "a liquid cut's x is positive at any β");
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
                        (new - old).abs() <= K_CLOSE * old.abs() || entry.2 == Some(new)
                    }
                    (None, None) => true,
                    _ => false,
                };
                if !closed {
                    moved = true;
                }
                entry.2 = entry.1;
                entry.1 = next;
            }
            if !moved {
                return Ok(FlashResult {
                    vapour_fraction: beta,
                    liquid: MoleFractions::from_amounts(&liquid)?,
                    vapour: MoleFractions::from_amounts(&vapour)?,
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
    /// term (Rachford & Rice, *Trans. AIME* 195 (1952)). Returns `β` and the
    /// liquid's and vapour's compositions, not yet normalised (`x = z/(1 +
    /// β(K − 1))`, `y = K·x`, a never-dissolving gas's `y = z/β`): at `β = 1`
    /// the liquid is the incipient dew, as `flash_on_the_line`'s.
    #[allow(clippy::type_complexity)]
    fn rachford_rice_with_gases(
        z: &[f64],
        k: &[Option<f64>],
        temperature: Kelvin,
        pressure: Pascal,
    ) -> Result<(f64, Vec<f64>, Vec<f64>), SimError> {
        let n = z.len();
        let gas_feed: f64 = (0..n).filter(|&c| k[c].is_none()).map(|c| z[c]).sum();
        let beta = if gas_feed <= 0.0 {
            let finite: Vec<f64> = k.iter().map(|kc| kc.unwrap_or(1.0)).collect();
            rachford_rice(z, &finite, temperature, pressure)?
        } else {
            let term = |c: usize, beta: f64| -> f64 {
                match k[c] {
                    Some(kc) => z[c] * (kc - 1.0) / (1.0 + beta * (kc - 1.0)),
                    None => z[c] / beta,
                }
            };
            let objective = |beta: f64| -> f64 { (0..n).map(|c| term(c, beta)).sum() };
            let rounding = |beta: f64| -> f64 {
                n as f64 * f64::EPSILON * (0..n).map(|c| term(c, beta).abs()).sum::<f64>()
            };
            let slope = |beta: f64| -> f64 {
                -(0..n)
                    .map(|c| match k[c] {
                        Some(kc) => {
                            let denominator = 1.0 + beta * (kc - 1.0);
                            z[c] * (kc - 1.0) * (kc - 1.0) / (denominator * denominator)
                        }
                        None => z[c] / (beta * beta),
                    })
                    .sum::<f64>()
            };
            // `f(z_gas) ≥ 0`: each finite term is at least `−z/(1 − z_gas)`,
            // and they sum to at least −1 against the gas's +1.
            if objective(1.0) >= 0.0 {
                1.0
            } else {
                safeguarded_root(
                    &objective,
                    &slope,
                    &rounding,
                    (gas_feed, 1.0),
                    temperature,
                    pressure,
                )?
            }
        };
        let mut liquid = vec![0.0; n];
        let mut vapour = vec![0.0; n];
        for c in 0..n {
            match k[c] {
                Some(kc) => {
                    liquid[c] = z[c] / (1.0 + beta * (kc - 1.0));
                    vapour[c] = kc * liquid[c];
                }
                None => vapour[c] = z[c] / beta,
            }
        }
        Ok((beta, liquid, vapour))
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
        let excess = |t: f64| -> Result<f64, SimError> {
            let split = self.split(slate, &feed, Kelvin(t), pressure, thermo)?;
            let sensible = enthalpy
                .specific_enthalpy(slate, composition, Kelvin(t))?
                .value();
            Ok(sensible + split.latent - target)
        };
        let temperature = temperature_root(low, liquid_equivalent.value(), excess)?;
        let split = self.split(slate, &feed, Kelvin(temperature), pressure, thermo)?;
        let sensible = enthalpy
            .specific_enthalpy(slate, composition, Kelvin(temperature))?
            .value();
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

impl LineFlashModel for EquilibriumWithGases {
    fn name(&self) -> &'static str {
        "equilibrium_with_gases"
    }

    fn carries_vapour(&self) -> bool {
        true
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
                 line_flash = \"equilibrium_with_gases\" so far; let two supplies meet at a \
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
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! The gas-and-liquid flash against `tools/steptime/prototypes/m92_1/
    //! hand_flash.py`, an independent hand calculation (plain bisection and
    //! substitution), and the three answers' boundaries.

    use super::*;
    use crate::{ConstantEnthalpy, TroutonThermo};
    use refinery_core::components::PseudoComponent;
    use refinery_core::units::{JPerKgK, KgPerMol};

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
    fn slate() -> Slate {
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
    fn model() -> EquilibriumWithGases {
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

    /// 3.0 kg/s diesel, 11.5 kg/s gas oil, 2.06 kg/s hydrogen, as mass
    /// fractions.
    fn feed() -> Composition {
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
}
