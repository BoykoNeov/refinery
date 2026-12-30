//! A closed tank's gas space at equilibrium (M99, docs/DESIGN.md §99): the
//! pressure its gas and its liquid's vapour come to, and what they are together.
//!
//! One function, read by the loader (which finds the gas a declared pressure
//! means) and by the engine at the end of every tick.

use crate::components::{Composition, Slate};
use crate::error::SimError;
use crate::graph::TankState;
use crate::traits::ThermoModel;
use crate::units::{JPerKg, Kg, Pascal};

/// The least of a tank's capacity [-] under which its vent passes the gas alone:
/// a numerical bound. What the vent takes is settled before a tick is solved, and
/// a tank run dry has no liquid to evaporate.
const LEAST_LIQUID_SHARE: f64 = 0.01;

/// What stands over a tank's liquid.
#[derive(Debug, Clone, PartialEq)]
pub struct GasSpaceState {
    /// The pressure on the liquid [Pa]: the two partial pressures' sum.
    pub pressure: Pascal,
    /// The gas and the liquid's vapour mixed, mass fractions.
    pub mixture: Composition,
    /// The mixture's latent heat [J/kg]: its vapour's.
    pub latent: JPerKg,
}

/// The gas space over `tank`'s liquid holding `mass` of the gas `component`:
/// `P = P_bubble(T, x) + m·R·T/(M·V)`, and in the mixture each cut by its own
/// partial pressure, `x_c·K_c·P`.
///
/// # Errors
/// `SimError` as the thermo model's: a fidelity with no vapour-liquid
/// equilibrium has no answer.
pub fn settle(
    slate: &Slate,
    thermo: &dyn ThermoModel,
    tank: &TankState,
    component: usize,
    mass: Kg,
) -> Result<GasSpaceState, SimError> {
    let temperature = tank.temperature;
    let molar_mass = |c: usize| slate.get(c).molar_mass.value();
    let vapour = thermo.bubble_pressure(slate, &tank.composition, temperature)?;
    let gas = tank.gas_pressure(slate, mass, molar_mass(component));
    // Dalton.
    let pressure = Pascal(vapour.value() + gas.value());
    if !pressure.is_finite() || pressure.value() <= 0.0 {
        return Err(SimError::Numerical(format!(
            "a tank's gas space came to {} Pa: {} of its liquid's vapour and {} of {} kg of gas",
            pressure.value(),
            vapour.value(),
            gas.value(),
            mass.value()
        )));
    }
    let gas_alone = GasSpaceState {
        pressure,
        mixture: Composition::pure(slate.len(), component),
        latent: JPerKg(0.0),
    };
    if tank.mass.value() < LEAST_LIQUID_SHARE * tank.capacity(slate).value() {
        return Ok(gas_alone);
    }
    let fractions = tank.composition.fractions();
    let moles: f64 = fractions
        .iter()
        .enumerate()
        .map(|(c, w)| w / molar_mass(c))
        .sum();
    // Each member's mass in the space, over V/(R·T).
    let mut weights = vec![0.0; slate.len()];
    let mut latent = 0.0;
    for (c, w) in fractions.iter().enumerate().filter(|(_, w)| **w > 0.0) {
        let x = w / molar_mass(c) / moles;
        // Raoult's law, as the model's K states it.
        let partial = x * thermo.k_value(slate, c, temperature, pressure)? * pressure.value();
        weights[c] = partial * molar_mass(c);
        latent += partial * thermo.dh_vap(slate, c, temperature)?.value();
    }
    weights[component] += gas.value() * molar_mass(component);
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return Ok(gas_alone);
    }
    Ok(GasSpaceState {
        pressure,
        mixture: Composition::from_weights(&weights)?,
        latent: JPerKg(latent / total),
    })
}
