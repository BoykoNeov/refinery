//! SI unit newtypes. A bare `f64` must never cross a public API boundary.
//!
//! Deliberately minimal: transparent wrappers with arithmetic where it is
//! dimensionally honest, `value()` escape hatch for math kernels. If this
//! becomes limiting, evaluate the `uom` crate — but only with a benchmark
//! and an ergonomics review, not by default.

use serde::{Deserialize, Serialize};

macro_rules! unit {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub f64);

        impl $name {
            pub const ZERO: Self = Self(0.0);
            #[inline]
            pub fn value(self) -> f64 { self.0 }
            #[inline]
            pub fn is_finite(self) -> bool { self.0.is_finite() }
        }

        impl core::ops::Add for $name {
            type Output = Self;
            #[inline] fn add(self, rhs: Self) -> Self { Self(self.0 + rhs.0) }
        }
        impl core::ops::Sub for $name {
            type Output = Self;
            #[inline] fn sub(self, rhs: Self) -> Self { Self(self.0 - rhs.0) }
        }
        impl core::ops::Mul<f64> for $name {
            type Output = Self;
            #[inline] fn mul(self, rhs: f64) -> Self { Self(self.0 * rhs) }
        }
        impl core::ops::Div<f64> for $name {
            type Output = Self;
            #[inline] fn div(self, rhs: f64) -> Self { Self(self.0 / rhs) }
        }
    };
}

unit!(
    /// Absolute pressure [Pa]. Kelvin
    Pascal
);
unit!(
    /// Temperature [K], absolute.
    Kelvin
);
unit!(
    /// A pressure's change per kelvin [Pa/K]: a dissolving gas's Henry
    /// coefficient moving with the solvent's temperature (M92.1,
    /// docs/DESIGN.md §89.1; Guo et al., *Petroleum Science* 19 (2022)
    /// 363, eq. 2's `c`).
    PascalPerKelvin
);
unit!(
    /// Mass flow [kg/s].
    KgPerSec
);
unit!(
    /// Mass [kg].
    Kg
);
unit!(
    /// Volume [m³].
    CubicMeter
);
unit!(
    /// Volumetric flow [m³/s].
    M3PerSec
);
unit!(
    /// Density [kg/m³].
    KgPerM3
);
unit!(
    /// Length [m].
    Meter
);
unit!(
    /// Area [m²].
    SquareMeter
);
unit!(
    /// Velocity [m/s] — a vapour's through a tray's areas (M73.1).
    MeterPerSec
);
unit!(
    /// Surface tension [N/m] — a tray's liquid (M73.1).
    NewtonPerMeter
);
unit!(
    /// Time [s].
    Seconds
);
unit!(
    /// Energy [J].
    Joule
);
unit!(
    /// Power [W].
    Watt
);
unit!(
    /// Specific heat capacity [J/(kg·K)].
    JPerKgK
);
unit!(
    /// Specific enthalpy [J/kg]. Used for a reaction's heat `Δh_rxn`.
    ///
    /// SIGN CONVENTION: positive = ENDOTHERMIC (heat ABSORBED by the reaction).
    /// A reactor holding its setpoint must then SUPPLY `ṁ·Δh_rxn` on top of the
    /// sensible change, which is why the reported physical duty is
    /// `sensible + ṁ·Δh_rxn` (docs/DESIGN.md §5, `traits::ReactionModel`). FCC
    /// cracking is endothermic, so its lumps carry a positive `Δh_rxn`.
    JPerKg
);
unit!(
    /// Overall heat transfer coefficient times area, `UA` [W/K].
    ///
    /// Deliberately ONE number rather than a separate `U` and `A`: at this
    /// fidelity nothing distinguishes them — no geometry, no wind, no insulation
    /// model, no radiation — so splitting them would invent two quantities the
    /// model cannot tell apart (docs/DESIGN.md §4a).
    WattPerKelvin
);
unit!(
    /// Heat per pascal [W/Pa]: how fast a balance in watts moves with a
    /// pressure — a column's overhead store, the heat its vapour takes to
    /// rise a pascal in a tick (M75.1, docs/DESIGN.md §80.2; M89.0, §86).
    WattPerPascal
);
unit!(
    /// A line's friction resistance on a mass flow [1/m⁴] (M90.1,
    /// docs/DESIGN.md §87): Darcy–Weisbach, `Δp = G·ṁ²/ρ`, `G = K/(2·A²)`
    /// with `K` the line's whole loss coefficient (`f·L/D` and its
    /// fittings') and `A` its bore (Ludwig, *Applied Process Design* vol. 1,
    /// 4th ed., Example 4-9) — a column's overhead line and condenser, one
    /// lumped resistance.
    PerMeter4
);
unit!(
    /// Heat capacity of a body [J/K] — mass times specific heat, lumped.
    ///
    /// One number for the same reason `WattPerKelvin` is one: a furnace's tube
    /// metal (M34, docs/DESIGN.md §37) is a single lumped body at this
    /// fidelity, so its mass and its steel's `cp` are never read apart.
    JPerK
);
unit!(
    /// Molar mass [kg/mol].
    KgPerMol
);
unit!(
    /// Molar enthalpy [J/mol]. Used for a component's heat of vaporization
    /// `Δh_vap` (`ThermoModel::dh_vap`, M7.4b).
    ///
    /// PER MOLE rather than per kilogram, and that is the mass ⇄ mole boundary
    /// showing up in the type system exactly as `MoleFractions` does inside the
    /// cascade (docs/DESIGN.md §5, fork 1). Vapour–liquid equilibrium is molar:
    /// the quantity a condenser duty multiplies is a molar flow, so a `JPerKg`
    /// here would be converted at every call site and the conversion would be a
    /// thing to remember rather than a thing that typechecks. `KgPerMol` is the
    /// only bridge between this and `JPerKg`.
    ///
    /// SIGN CONVENTION: positive, always — it is the heat ABSORBED turning one
    /// mole of saturated liquid into saturated vapour. Unlike `JPerKg`'s
    /// `Δh_rxn`, whose sign says which way a reaction runs, a vaporization has
    /// only one direction and a negative value would mean nothing.
    JPerMol
);

/// Standard gravity [m/s²].
pub const G: f64 = 9.806_65;
/// Universal gas constant [J/(mol·K)] (CODATA, exact since the 2019 SI).
///
/// Used only by the ideal-gas density law `ρ = P·M̄/(R·T)` (docs/DESIGN.md §3a).
/// `M̄` is the mixture's mean molar mass in kg/mol, so `R` is per MOLE and not
/// per kilogram — a specific gas constant `R/M̄` would have to be recomputed per
/// composition, which is exactly the slip this constant's units make loud.
pub const R_GAS: f64 = 8.314_462_618_153_24;
/// Standard atmospheric pressure.
pub const P_ATM: Pascal = Pascal(101_325.0);
/// Ambient default temperature.
pub const T_AMBIENT: Kelvin = Kelvin(293.15);

// Dimensionally honest cross-type ops used constantly by the engine:
impl core::ops::Mul<Seconds> for KgPerSec {
    type Output = Kg;
    #[inline]
    fn mul(self, dt: Seconds) -> Kg {
        Kg(self.0 * dt.0)
    }
}
impl core::ops::Div<KgPerM3> for KgPerSec {
    type Output = M3PerSec;
    #[inline]
    fn div(self, rho: KgPerM3) -> M3PerSec {
        M3PerSec(self.0 / rho.0)
    }
}
impl core::ops::Div<KgPerM3> for Kg {
    type Output = CubicMeter;
    #[inline]
    fn div(self, rho: KgPerM3) -> CubicMeter {
        CubicMeter(self.0 / rho.0)
    }
}
