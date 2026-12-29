//! A reflux drum's off-gas (M95.1, docs/DESIGN.md §94): a vent on the drum that
//! carries what stands there, so the condenser is a partial one.
//!
//! What the vent passes is settled at the end of a tick from the drum it left
//! and stands for the next ([`OffGasState`]), as a make-up gas's two flows do
//! (§92): every trial pressure, the drum's balance and both pipes read one
//! stream. It is the drum's equilibrium vapour, `y = K·x` at the drum's
//! temperature and pressure: the drum's few cubic metres of vapour are renewed
//! within seconds, so it keeps no composition of its own (§93). Any make-up gas
//! goes with it by its share of the vapour space.

use refinery_core::components::{Composition, Slate};
use refinery_core::energy::T_REF;
use refinery_core::error::SimError;
use refinery_core::graph::{GasValve, HoldupState, OffGas, OffGasState, VentOpening};
use refinery_core::traits::ThermoModel;
use refinery_core::units::{JPerKg, Kelvin, KgPerSec, Pascal, Seconds, R_GAS};

use crate::cascade::{mixture_dh_vap, molar_mass};
use crate::molar::MoleFractions;

/// The most of any cut's moles in the drum the vent takes within one tick [-]:
/// a numerical bound, not physics. The stream is set before the tick is solved,
/// so without it a drum almost empty could be asked for more than it holds; a
/// drum with liquid in it is hundreds of ticks away from it.
const MOST_OF_THE_DRUM: f64 = 0.5;

/// The most of what the condenser is sent that may leave it uncondensed and
/// still be read off a condensing curve [-]: past it the curve has no length,
/// the dew point meeting the drum's temperature.
const MOST_UNCONDENSED: f64 = 0.95;

/// What a gas valve passes at `opening` [kg/s]: the ISA gas valve
/// (`elements::gas_valve_flow`, ISA-75.01; choked at `F_k·x_T`,
/// `F_k = γ/1.4`), the gas ideal at its inlet; nothing below the engine's least
/// opening or with no pressure to drive it.
pub(crate) fn gas_valve_mass_flow(
    valve: &GasValve,
    opening: f64,
    (inlet, outlet): (f64, f64),
    molar_mass: f64,
    temperature: f64,
    gamma: f64,
) -> f64 {
    if opening < crate::network::OPEN_EPS || inlet <= outlet {
        return 0.0;
    }
    // Ideal gas at the inlet: ρ = P·M/(R·T).
    let density = inlet * molar_mass / (R_GAS * temperature);
    let cv = valve.cv_max * opening;
    let alpha = (density / crate::network::RHO_WATER_REF) / (cv * cv);
    let x_choke = crate::elements::specific_heat_ratio_factor(gamma) * valve.x_t;
    density * crate::elements::gas_valve_flow(alpha, inlet - outlet, inlet, x_choke, 0.0)
}

/// The oil's vapour a tick's off-gas takes out of the drum: what the column's
/// step balances.
pub(crate) struct DrumVapour {
    /// Each component's [mol/s], and their sum.
    pub(crate) moles: Vec<f64>,
    pub(crate) total: f64,
    /// The heat it carries out [W], on the column's datum.
    pub(crate) heat: f64,
}

impl DrumVapour {
    /// `stream` less its make-up gas (`gas`: its index in the slate and the
    /// temperature it is held at), which is the overhead's and never the
    /// drum's liquid's. The heat is the stream's less that gas's own, so what
    /// the pipe carries is what the two gave up.
    pub(crate) fn of(slate: &Slate, stream: &OffGasState, gas: Option<(usize, f64)>) -> Self {
        let flow = stream.flow.value();
        let from_datum = |t: f64| t - T_REF.value();
        let mut heat = flow * stream.latent.value();
        let moles: Vec<f64> = stream
            .composition
            .fractions()
            .iter()
            .enumerate()
            .map(|(c, w)| {
                let component = slate.get(c);
                let sensible = |t: f64| flow * w * component.cp.value() * from_datum(t);
                heat += sensible(stream.temperature.value());
                match gas {
                    Some((index, held_at)) if index == c => {
                        heat -= sensible(held_at);
                        0.0
                    }
                    _ => flow * w / component.molar_mass.value(),
                }
            })
            .collect();
        Self {
            total: moles.iter().sum(),
            moles,
            heat,
        }
    }

    /// The oil's vapour in it [kg/s].
    pub(crate) fn mass(&self, slate: &Slate) -> f64 {
        self.moles
            .iter()
            .enumerate()
            .map(|(c, v)| v * slate.get(c).molar_mass.value())
            .sum()
    }
}

/// The make-up gas mixed into a drum's vapour space, as its vent finds it.
pub(crate) struct GasInDrum {
    pub(crate) component: usize,
    pub(crate) temperature: f64,
    /// Its share of the vapour space [-], and what is held [kg].
    pub(crate) share: f64,
    pub(crate) held: f64,
}

/// What a drum's vent passes through the next tick: off the drum `state` left
/// at `pressure`, its equilibrium vapour mixed with whatever make-up gas shares
/// its space. Of that gas, never more than is held; of the oil, see
/// [`MOST_OF_THE_DRUM`].
pub(crate) fn next_off_gas(
    slate: &Slate,
    thermo: &dyn ThermoModel,
    declared: &OffGas,
    state: &HoldupState,
    pressure: Pascal,
    tick: Seconds,
    gas: Option<&GasInDrum>,
) -> Result<OffGasState, SimError> {
    let temperature = state.drum_temperature;
    let x = MoleFractions::from_mass(&state.drum_composition, slate)?;
    let y = equilibrium_vapour(slate, thermo, x.fractions(), temperature, pressure)?;
    // The oil's moles and the gas's, a mole of the mixture at a time.
    let share = gas.map_or(0.0, |gas| gas.share);
    let mut mixed: Vec<f64> = y.iter().map(|y| y * (1.0 - share)).collect();
    let mut mean_temperature = temperature.value() * (1.0 - share);
    if let Some(gas) = gas {
        mixed[gas.component] += share;
        mean_temperature += gas.temperature * share;
    }
    let mixture = MoleFractions::from_amounts(&mixed)?.to_mass(slate)?;
    let opening = match declared.opens {
        VentOpening::Spring {
            set_pressure,
            accumulation,
        } => crate::elements::relief_opening(
            pressure.value(),
            set_pressure.value(),
            accumulation.value(),
        ),
        VentOpening::Positioned { opening } => opening,
    };
    let through = molar_mass(slate, &mixed);
    let asked = gas_valve_mass_flow(
        &declared.vent,
        opening,
        (pressure.value(), declared.flare_pressure.value()),
        through,
        mean_temperature,
        crate::network::vapour_gamma(slate, &mixture),
    ) / through;
    // What the drum has to give [mol/s], the most of it.
    let mass = state.drum_liquid.value();
    let mut oil = asked * (1.0 - share);
    for (c, (w, y)) in state
        .drum_composition
        .fractions()
        .iter()
        .zip(&y)
        .enumerate()
    {
        if *y > 0.0 {
            let held = mass * w / slate.get(c).molar_mass.value();
            oil = oil.min(MOST_OF_THE_DRUM * held / (tick.value() * y));
        }
    }
    let mut masses: Vec<f64> = y
        .iter()
        .enumerate()
        .map(|(c, y)| oil * y * slate.get(c).molar_mass.value())
        .collect();
    let mut latent_heat = 0.0;
    if oil > 0.0 {
        latent_heat = oil * mixture_dh_vap(slate, thermo, &y, temperature)?;
    }
    // The stream's temperature: the two mixed, each at its own.
    let mut capacity: f64 = masses
        .iter()
        .enumerate()
        .map(|(c, m)| m * slate.get(c).cp.value())
        .sum();
    let mut carried = capacity * temperature.value();
    if let Some(gas) = gas {
        let component = slate.get(gas.component);
        let vented = (asked * share * component.molar_mass.value()).min(gas.held / tick.value());
        masses[gas.component] += vented;
        capacity += vented * component.cp.value();
        carried += vented * component.cp.value() * gas.temperature;
    }
    let flow: f64 = masses.iter().sum();
    if !(flow.is_finite() && latent_heat.is_finite()) {
        return Err(SimError::Numerical(format!(
            "the column's off-gas read {flow} kg/s with its drum at {:.4} bar (docs/DESIGN.md \
             §94).",
            pressure.value() / 1.0e5
        )));
    }
    Ok(if flow > 0.0 {
        OffGasState {
            opening,
            flow: KgPerSec(flow),
            composition: Composition::from_weights(&masses)?,
            temperature: Kelvin(carried / capacity),
            latent: JPerKg(latent_heat / flow),
        }
    } else {
        OffGasState {
            opening: if opening < crate::network::OPEN_EPS {
                0.0
            } else {
                opening
            },
            flow: KgPerSec(0.0),
            composition: mixture,
            temperature,
            latent: JPerKg(0.0),
        }
    })
}

/// The vapour in equilibrium with `x` (mole fractions) at `temperature` and
/// `pressure`: `y = K·x`, normalised.
pub(crate) fn equilibrium_vapour(
    slate: &Slate,
    thermo: &dyn ThermoModel,
    x: &[f64],
    temperature: Kelvin,
    pressure: Pascal,
) -> Result<Vec<f64>, SimError> {
    let y = x
        .iter()
        .enumerate()
        .map(|(c, x)| Ok(x * thermo.k_value(slate, c, temperature, pressure)?))
        .collect::<Result<Vec<f64>, SimError>>()?;
    Ok(MoleFractions::from_amounts(&y)?.into_fractions())
}

/// What a partial condenser is sent, as its condensing side reads it: the drum's
/// liquid `x` and its vapour together, of which the share `uncondensed` leaves
/// as `vapour` at the drum's temperature.
pub(crate) struct PartlyCondensed {
    pub(crate) sent: MoleFractions,
    pub(crate) uncondensed: f64,
    pub(crate) vapour: Vec<f64>,
}

impl PartlyCondensed {
    /// The condenser sent `arriving` [mol/s], `off_gas` [mol/s] of it leaving
    /// uncondensed: the flash of what it was sent, at the drum's `temperature`
    /// and `pressure`, is by construction the drum's liquid and vapour.
    pub(crate) fn of(
        slate: &Slate,
        thermo: &dyn ThermoModel,
        x: &MoleFractions,
        (temperature, pressure): (Kelvin, Pascal),
        arriving: f64,
        off_gas: f64,
    ) -> Result<Self, SimError> {
        let uncondensed = if arriving * MOST_UNCONDENSED > off_gas {
            off_gas / arriving
        } else {
            MOST_UNCONDENSED
        };
        let vapour = equilibrium_vapour(slate, thermo, x.fractions(), temperature, pressure)?;
        let sent: Vec<f64> = x
            .fractions()
            .iter()
            .zip(&vapour)
            .map(|(x, y)| (1.0 - uncondensed) * x + uncondensed * y)
            .collect();
        Ok(Self {
            sent: MoleFractions::from_amounts(&sent)?,
            uncondensed,
            vapour,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::flash_isothermal;
    use crate::TroutonThermo;
    use refinery_core::components::PseudoComponent;
    use refinery_core::graph::{EdgeId, NodeId};
    use refinery_core::units::{Kg, KgPerMol, Watt};

    const PRESSURE: Pascal = Pascal(1.3e5);

    fn slate() -> Slate {
        let cuts = [(255.0, 0.04), (343.15, 0.095), (423.15, 0.13)];
        Slate::new(
            cuts.iter()
                .enumerate()
                .map(|(i, (tb, m))| PseudoComponent {
                    name: format!("cut{i}"),
                    tb: Kelvin(*tb),
                    molar_mass: KgPerMol(*m),
                    ..PseudoComponent::water()
                })
                .collect(),
        )
        .unwrap()
    }

    fn drum(slate: &Slate) -> (MoleFractions, Kelvin) {
        let x = MoleFractions::from_amounts(&[0.05, 0.55, 0.40]).unwrap();
        let bubble =
            crate::bubble::bubble_temperature(slate, &TroutonThermo::new(), &x, PRESSURE, "a drum")
                .unwrap();
        (x, bubble)
    }

    /// What a partial condenser was sent, flashed by the isothermal flash at the
    /// drum's temperature and pressure, is the drum's liquid, its vapour and the
    /// share that left: 3 mol/s of 20.
    #[test]
    fn what_was_sent_flashes_back_to_the_drum() {
        let slate = slate();
        let thermo = TroutonThermo::new();
        let (x, bubble) = drum(&slate);
        let part = PartlyCondensed::of(&slate, &thermo, &x, (bubble, PRESSURE), 20.0, 3.0).unwrap();
        assert_eq!(part.uncondensed, 0.15);
        let flash = flash_isothermal(&part.sent, &slate, &thermo, bubble, PRESSURE).unwrap();
        assert!((flash.vapour_fraction - 0.15).abs() < 1e-9);
        for c in 0..3 {
            assert!((flash.liquid.fractions()[c] - x.fractions()[c]).abs() < 1e-9);
            assert!((flash.vapour.fractions()[c] - part.vapour[c]).abs() < 1e-9);
        }
    }

    /// More off-gas than is sent, or nothing sent, still leaves a curve to read.
    #[test]
    fn the_uncondensed_share_is_bounded() {
        let slate = slate();
        let (x, bubble) = drum(&slate);
        for sent in [0.0, 1.0, 3.1] {
            let thermo = TroutonThermo::new();
            let part =
                PartlyCondensed::of(&slate, &thermo, &x, (bubble, PRESSURE), sent, 3.0).unwrap();
            assert_eq!(part.uncondensed, MOST_UNCONDENSED, "{sent}");
        }
    }

    fn valve() -> GasValve {
        GasValve {
            cv_max: 1500.0 / 3600.0 / 1.0e5_f64.sqrt(),
            x_t: 0.7,
            valve: NodeId(0),
            line: [EdgeId(0), EdgeId(1)],
        }
    }

    fn off(liquid: f64, gas: Option<&GasInDrum>) -> OffGasState {
        let slate = slate();
        let (x, bubble) = drum(&slate);
        let state = HoldupState {
            drum_liquid: Kg(liquid),
            drum_temperature: bubble,
            drum_composition: x.to_mass(&slate).unwrap(),
            stage_liquid: vec![],
            stage_composition: vec![],
            stage_temperature: vec![],
            tray_vapour: vec![],
            tray_vapour_density: vec![],
            tray_drops: vec![],
            settled_distillate: KgPerSec(0.0),
            settled_bottoms: KgPerSec(0.0),
            settled_reboiler: Watt(0.0),
            drum_integral: 0.0,
            base_integral: 0.0,
            held: false,
            last_bottoms: KgPerSec(0.0),
            last_reboiler: Watt(0.0),
            column_pressure: None,
            condenser_ua: None,
            drum_pressure: Some(PRESSURE),
            overhead_resistance: None,
            pressure_slope: None,
            make_up_gas: None,
            off_gas: None,
        };
        let declared = OffGas {
            vent: valve(),
            opens: VentOpening::Spring {
                set_pressure: Pascal(1.2e5),
                accumulation: Pascal(0.1e5),
            },
            flare_pressure: Pascal(1.01325e5),
        };
        let thermo = TroutonThermo::new();
        next_off_gas(
            &slate,
            &thermo,
            &declared,
            &state,
            PRESSURE,
            Seconds(0.5),
            gas,
        )
        .unwrap()
    }

    /// A drum nearly empty gives half of the cut it is shortest of and no more;
    /// a full one what the valve passes.
    #[test]
    fn an_almost_empty_drum_gives_no_more_than_half_of_any_cut() {
        let slate = slate();
        let (x, _) = drum(&slate);
        let held = x.to_mass(&slate).unwrap();
        let full = off(5000.0, None);
        assert!(full.flow.value() > 1.0);
        let short = off(1.0, None);
        for c in 0..3 {
            let (a, b) = (
                short.composition.fractions()[c],
                full.composition.fractions()[c],
            );
            assert!((a - b).abs() < 1e-12);
        }
        let shares: Vec<f64> = (0..3)
            .map(|c| {
                short.flow.value() * short.composition.fractions()[c] * 0.5 / held.fractions()[c]
            })
            .collect();
        let most = shares.iter().fold(0.0_f64, |a, b| a.max(*b));
        assert!((most - 0.5).abs() < 1e-12, "{shares:?}");
        assert_eq!(off(0.0, None).flow.value(), 0.0);
    }

    /// The make-up gas: never more than is held, and its own heat never the
    /// drum's to give: what the drum loses is the oil's vapour at its own
    /// temperature, whatever share of the space the gas has.
    #[test]
    fn the_make_up_gas_leaves_with_its_own_heat() {
        let slate = slate();
        let (_, bubble) = drum(&slate);
        let cp = |c: usize| slate.get(c).cp.value();
        let gas = GasInDrum {
            component: 0,
            temperature: 298.15,
            share: 0.3,
            held: 0.01,
        };
        let with = off(5000.0, Some(&gas));
        let (alone, flow) = (off(5000.0, None), with.flow.value());
        assert!(with.temperature.value() < bubble.value() && with.temperature.value() > 298.15);
        let vapour = DrumVapour::of(&slate, &alone, None);
        let by_hand = alone.flow.value()
            * (alone.latent.value()
                + (0..3)
                    .map(|c| {
                        alone.composition.fractions()[c] * cp(c) * (bubble.value() - T_REF.value())
                    })
                    .sum::<f64>());
        assert!((vapour.heat / by_hand - 1.0).abs() < 1e-12);
        assert!((vapour.mass(&slate) / alone.flow.value() - 1.0).abs() < 1e-12);
        // Of the mixed stream, the gas's 0.02 kg/s (0.01 kg in half a second).
        let oil = with.latent.value() * flow / (alone.latent.value() * alone.flow.value());
        let left = flow - oil * alone.flow.value();
        assert!((left - 0.02).abs() < 1e-9, "{left}");
    }
}
