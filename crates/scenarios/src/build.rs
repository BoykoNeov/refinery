//! `build_engine`: a parsed `ScenarioFile` to a runnable `Engine`.
//!
//! Unit conversion happens at this boundary and nowhere else (CLAUDE.md rule
//! 4): the file speaks bar, °C and Kv; everything past `node_kind` is SI.

use refinery_core::components::{Composition, CpShape, Phase, PseudoComponent, Slate};
use refinery_core::energy::T_REF;
use refinery_core::engine::{Engine, EngineConfig};
use refinery_core::error::SimError;
use refinery_core::graph::{
    Actuator, BedWall, Blowdown, CascadeSpec, CatalystBed, ColumnDraw, ControlAction, ControlLoop,
    ControlMode, ControlledValue, EdgeId, FurnaceCoil, FurnaceTubes, HeatExchangerCoupling,
    HydrogenConsumption, HydrogenKinetics, HydrogenLeak, LeakRole, LiquidGuard, LoopId,
    MeasuredVariable, MeasurementPoint, MixedHydrogen, Node, NodeId, NodeKind, OnPumpStop, Pipe,
    PlantGraph, PumpSuction, QuenchCheck, QuenchReading, SeparatorState, SetpointRange, TankState,
    Trip, TripAction, TripDirection, TripId, TripReset, TripState, TubeState, VesselState,
    WallState, COMPRESSOR_LIQUID_LIMIT, COMPRESSOR_LIQUID_TO_FAILURE, SEPARATOR_FULL_SHARE,
};
use refinery_core::stream::Stream;
use refinery_core::traits::{
    BoilOffModel, ColumnPressureLevel, CondenserRating, Controller, EnthalpyModel, FlowSolver,
    LineFlashModel, ReactionModel, SeparationModel, ThermoModel,
};
use refinery_core::units::{
    CubicMeter, JPerK, JPerKg, JPerKgK, JPerMol, Kelvin, Kg, KgPerM3, KgPerMol, KgPerSec, Meter,
    Seconds, SquareMeter, Watt, WattPerKelvin, P_ATM, T_AMBIENT,
};
use std::collections::BTreeMap;

use crate::schema::{
    bar_to_pa, c_to_k, default_friction_factor, kv_to_cv_si, ActuatorDef, ComponentDef, ControlDef,
    ExchangerDef, MeasurementDef, NodeDef, OnPumpStopDef, PipeDef, ScenarioFile, TripActionDef,
    TripDef,
};
use crate::validate::{
    boils_on_the_line, carries_gas_and_liquid, gas_reaches, plant_phases, plant_phases_with_gases,
    require_bed_reactor_plant, require_blowdown_cushion, require_cells_where_liquid,
    require_compatible_fidelity, require_declared_iff_used, require_gas_machines,
    require_gas_valve_x_t, require_no_gas_at_liquid_units, require_pump_suction_answerable,
    require_supplies_below_boiling, seed_component_index, validate_node_def, validate_pipe_def,
    validate_topology, GAS_AND_LIQUID, GAS_IN_STILL_OIL,
};

/// Build a runnable engine from a scenario. Steps:
/// 1. Build the Slate (water-only until M3's [components] table exists).
/// 2. Instantiate nodes in file order (unit conversion at this boundary),
///    then pipes, resolving names → NodeIds; unknown names are errors.
/// 3. Validate topology: pumps/valves have exactly 1 in + 1 out edge;
///    every node reachable; at least one pressure-fixing node per
///    connected component (otherwise the hydraulic problem is singular —
///    fail at load with a clear message, not at solve with divergence).
/// 4. Select solver impls from [fidelity]; unknown names are errors
///    listing valid options.
pub fn build_engine(scenario: &ScenarioFile) -> Result<Engine, SimError> {
    // Step 0: fidelity combinations that cannot work, before anything is built.
    // It runs FIRST rather than beside the model selection in step 4, because a
    // cascade column's own config is validated in step 2a and a mis-paired plant
    // would otherwise be told about its draws when the real fault is its thermo.
    require_compatible_fidelity(scenario)?;

    // The boil-off model is selected HERE rather than with the other four in
    // step 4, because it is the one fidelity key that changes the plant's
    // TOPOLOGY: a model that can boil needs a vent edge per holdup to carry the
    // vapour out (docs/DESIGN.md §14 fork 4), and those edges must exist before
    // the topology is validated. Selecting once and carrying the box down is
    // what keeps "which model is this" and "does this model need vents" from
    // becoming two answers to one question.
    let (boiloff, vents_holdups) = select_boiloff(&scenario.fidelity.boiloff)?;

    // Step 1: slate. An absent [[components]] table means the water-only slate,
    // which is what every scenario written before M3 meant — that default is
    // what keeps those files bit-identical rather than merely still-loading.
    let slate = build_slate(&scenario.components)?;

    // Step 2: instantiate nodes in file order (IndexMap preserves it, so node
    // ids are deterministic), then pipes — resolving names → NodeIds. Unit
    // conversion happens here, at the human-friendly ↔ SI boundary.
    let mut graph = PlantGraph::new();
    for (name, def) in &scenario.nodes {
        validate_node_def(name, def)?;
        let kind = match def {
            NodeDef::Separator { .. } => separator_kind(name, def, scenario, &slate)?,
            _ => node_kind(name, def, &slate)?,
        };
        graph.add_node(Node {
            name: name.clone(),
            kind,
            heat_input: Watt::ZERO,
        });
    }
    // Step 2a: resolve column draws now that every node exists — a draw may name
    // an outlet defined later in the file, exactly like an exchanger coupling.
    // This is where a draw's outlet must be a pressure-fixing node (the
    // free-node-on-a-draw-line rejection, DESIGN §5); the pipe-level topology
    // (one pipe per draw, correct direction) is checked in `validate_topology`
    // once the pipes exist.
    resolve_column_draws(&mut graph, scenario)?;
    // Step 2a': each hydrogen pass's bed, for the same reason (M59.1).
    resolve_hydrogen_passes(&mut graph, scenario)?;
    // Step 2a'': each furnace coil's cells ahead of its furnace (M62.4c,
    // docs/DESIGN.md §67.14): built before the pipes, so a pipe into the
    // furnace lands on its first cell.
    let coil_inlets = build_coil_cells(&mut graph, scenario, &slate)?;

    for pipe in &scenario.pipes {
        validate_pipe_def(pipe)?;
        let from = graph.find_node(&pipe.from).ok_or_else(|| {
            SimError::Scenario(format!(
                "pipe '{}' references unknown 'from' node '{}'",
                pipe.name, pipe.from
            ))
        })?;
        let to = graph.find_node(&pipe.to).ok_or_else(|| {
            SimError::Scenario(format!(
                "pipe '{}' references unknown 'to' node '{}'",
                pipe.name, pipe.to
            ))
        })?;
        // Into a furnace whose coil has cells: into its first cell.
        let to = coil_inlets.get(&to).copied().unwrap_or(to);
        let whole = Pipe {
            name: pipe.name.clone(),
            length: Meter(pipe.length_m),
            diameter: Meter(pipe.diameter_m),
            friction_factor: pipe.friction_factor,
            elevation_change: Meter(pipe.elevation_change_m),
            leak: LeakRole::None,
            ambient_ua: WattPerKelvin(pipe.ambient_exchange_ua_w_per_k),
            // The solver overwrites mass_flow each tick, and transport
            // overwrites the temperature. Seed representative T/P at
            // ambient / atmospheric.
            stream: Stream::stagnant(slate.len(), T_AMBIENT, P_ATM),
        };
        // Every furnace's OUTLET pipe carries the hole its tubes burst into (M37,
        // docs/DESIGN.md §42), built here, dormant, exactly as a declared
        // `leak_to` is — the shape of the plant cannot change mid-run. A pipe
        // that already declares one shares it; one that does not vents to the
        // plant's outside (`burnout_atmosphere_for`). Every catalyst bed's
        // outlet carries the hole its wall fails into the same way (M58,
        // docs/DESIGN.md §63.1).
        // A hydrogen pass's outlet carries the wall's second hole when the
        // pass declares what its hydrogen releases burning (M59.4, §64.7).
        let furnace_outlet = matches!(
            scenario.nodes.get(&pipe.from),
            Some(
                NodeDef::Furnace { .. }
                    | NodeDef::BedReactor { .. }
                    | NodeDef::BedHydrogen {
                        fluid_heating_value_mj_per_kg: Some(_),
                        ..
                    }
            )
        );
        let atmosphere = match (&pipe.leak_to, furnace_outlet) {
            (Some(declared), _) => Some(declared.clone()),
            (None, true) => Some(burnout_atmosphere_for(&mut graph, scenario, vents_holdups)?),
            (None, false) => None,
        };
        match atmosphere {
            None => {
                graph.add_pipe(from, to, whole);
            }
            Some(atmosphere) => {
                let hole = split_for_leak(
                    &mut graph,
                    &scenario.nodes,
                    pipe,
                    from,
                    to,
                    whole,
                    &atmosphere,
                )?;
                let bed = match graph.node(from).kind {
                    NodeKind::BedHydrogen { bed, .. } => Some(bed),
                    _ => None,
                };
                match bed {
                    // Passes are resolved (step 2a'), so the bed is known.
                    Some(bed) => {
                        if let NodeKind::BedReactor {
                            wall:
                                BedWall {
                                    hydrogen_leak: Some(leak),
                                    ..
                                },
                            ..
                        } = &mut graph.node_mut(bed).kind
                        {
                            leak.hole = Some(hole);
                        }
                    }
                    None => match &mut graph.node_mut(from).kind {
                        NodeKind::Furnace { tubes, .. } => tubes.hole = Some(hole),
                        NodeKind::BedReactor { wall, .. } => wall.hole = Some(hole),
                        _ => {}
                    },
                }
            }
        }
    }

    // Each separator's two outlets, now that the pipes exist (M92.3a,
    // docs/DESIGN.md §89.5).
    resolve_separator_outlets(&mut graph, scenario)?;
    // Step 2a''': each column's steam inlet, now that its pipe exists (M62.6,
    // docs/DESIGN.md §67.18) — before the topology is validated, which counts
    // it as the column's second inlet.
    resolve_steam_inlets(&mut graph, scenario)?;
    // Step 2a'''': each pumparound loop's line, back into its column (M72.2,
    // docs/DESIGN.md §77.2) — before the topology is validated, which counts
    // a loop's two pipes at its column.
    resolve_loop_lines(&mut graph, scenario)?;
    // Step 2a''''': each column's relief valve on the map and its line to the
    // flare (M75.3.2, docs/DESIGN.md §80.6) — before the topology is
    // validated, which counts the line's pipe at its column.
    resolve_column_reliefs(&mut graph, scenario)?;
    // And its make-up gas's two valves and their lines (M94, §92).
    resolve_make_up_gas(&mut graph, &slate, scenario)?;
    // And its drum's off-gas vent (M95.1, §94).
    resolve_off_gas(&mut graph, scenario)?;
    // And each closed tank's gas, its two valves and their lines (M99, §99).
    resolve_gas_spaces(&mut graph, &slate, scenario)?;

    // Step 2b: thermally pair the exchanger sides, after every node exists so
    // both ends of a coupling can be resolved regardless of file order.
    build_couplings(&mut graph, &scenario.exchangers)?;

    // Step 2c: the boil-off vents, when the selected model can boil. Before
    // `validate_topology`, so the vents are part of the plant it validates
    // rather than edges that appear behind its back.
    if vents_holdups {
        build_boiloff_vents(&mut graph, slate.len(), &scenario.nodes)?;
    } else {
        // `vent_to` names where a vent GOES, and this plant builds none. Refused
        // rather than ignored, for `PuncturePipe`'s reason (M6.0): a key nothing
        // reads is a file that looks configured and is not. It cannot be refused
        // inside `build_boiloff_vents`, which is exactly the function that is not
        // called here.
        for (name, def) in &scenario.nodes {
            if let NodeDef::Tank {
                vent_to: Some(destination),
                ..
            } = def
            {
                return Err(SimError::Scenario(format!(
                    "tank '{name}' declares vent_to = '{destination}', but this plant's                      `[fidelity] boiloff` selects a model that never boils, so it has no                      vent edges at all for the key to route. Select a model that vents, or                      drop the key (docs/DESIGN.md §16 fork 2)"
                )));
            }
        }
    }

    // Step 2d: every tank's overflow (M23, docs/DESIGN.md §27 fork 2). AFTER the
    // vents, which is load-bearing rather than tidy: built first, the overflow
    // edges take the ids the vents had, and the five boil-off plants' published
    // edge ids move.
    build_overflow_edges(&mut graph, slate.len())?;

    // Step 3: validate topology at load — a clear error here beats solve-time
    // divergence for the same structural fault.
    validate_topology(&graph, &slate)?;
    // Step 3′: each draw that runs through pumps and coolers to its store, its
    // line resolved now that the pipes are wired and their degrees checked
    // (M62.4b, docs/DESIGN.md §67.13).
    resolve_draw_lines(&mut graph)?;

    // Step 3a: the single-phase connected-component guard, which also tells each
    // pipe which phase it carries. Seeding the stream's composition needs the
    // topology, so it happens here rather than in the pipe loop above; the value
    // is a tick-1 density seed only (see `seed_component_index`).
    // A plant carrying gas and liquid in one stream (M92.1, docs/DESIGN.md
    // §89.1) has no all-one-phase parts to find: what each node carries is
    // what reaches it from the supplies.
    guard_compressors(&mut graph, scenario)?;
    let phases = if carries_gas_and_liquid(&scenario.fidelity.line_flash) {
        let phases = plant_phases_with_gases(&graph, &slate)?;
        if boils_on_the_line(&scenario.fidelity.line_flash) {
            require_cells_where_liquid(&graph, &phases, None)?;
        } else {
            let gas = gas_reaches(&graph, &slate)?;
            require_cells_where_liquid(&graph, &phases, Some(&gas))?;
            require_no_gas_at_liquid_units(&graph, &gas)?;
        }
        phases
    } else {
        plant_phases(&graph, &slate)?
    };
    require_gas_valve_x_t(
        &graph,
        &phases,
        boils_on_the_line(&scenario.fidelity.line_flash)
            || carries_gas_and_liquid(&scenario.fidelity.line_flash),
    )?;
    // A catalyst bed needs a reaction model it can ask at an infinite residence
    // time, and a liquid to measure that time in (M57.1, docs/DESIGN.md §62.2).
    require_bed_reactor_plant(&graph, &phases, &scenario.fidelity.reactions)?;
    // A hydrogen pass and a compressor carry a gas (M59.1, docs/DESIGN.md §64).
    require_gas_machines(&graph, &phases)?;
    require_blowdown_cushion(&graph, &phases)?;
    for eid in graph.edge_ids().collect::<Vec<_>>() {
        let (src, tgt) = graph.endpoints(eid);
        // The lines at a compressor liquid may reach start full of gas (M92.4b,
        // docs/DESIGN.md §89.8): full of liquid the machine makes no head, and
        // on a line nothing else moves it would never find out otherwise.
        let machine = |node: NodeId| matches!(graph.node(node).kind, NodeKind::Compressor { .. });
        let phase = if machine(src) || machine(tgt) {
            Phase::Gas
        } else {
            phases[src.0 as usize]
        };
        // A column's make-up gas stands in its own lines (M94, §92).
        // Its drum's off-gas line stands in the oil's, as its relief's does.
        // A closed tank's gas in its own (M99, §99).
        let index = graph
            .gas_line_owner(eid)
            .and_then(|owner| {
                graph
                    .column_make_up_gas(owner)
                    .map(|gas| gas.component)
                    .or_else(|| graph.gas_space(owner).map(|space| space.component))
            })
            .unwrap_or_else(|| seed_component_index(&slate, phase));
        graph.pipe_mut(eid).stream.composition = Composition::pure(slate.len(), index);
    }

    // Step 3b: the control loops, after every node exists so a loop may name an
    // actuator defined later in the file, exactly like an exchanger coupling or a
    // column draw. It runs after `plant_phases` because a loop's seeded
    // measurement is a real read of the finished plant, not a placeholder.
    // A column's pressure loop is built only where its column runs at
    // "controlled": below it, the loop's keys are unread and its condenser's
    // faceplate says so (M89.1, docs/DESIGN.md §86.1).
    let column_level = column_pressure_level(scenario)?;
    let drop_level = overhead_drop_level(scenario)?;
    let controls = declare_column_loops(&mut graph, scenario, column_level, drop_level)?;
    build_controls(&mut graph, &slate, &controls, &scenario.pipes)?;
    // A loop's cooler is its column's to drive (M72.2, docs/DESIGN.md §77.2).
    for control in graph.controls() {
        if let Some(node) = control.actuator.node() {
            if let Some((column, _)) = graph.loop_cooler(node) {
                return Err(SimError::Scenario(format!(
                    "control loop '{}' drives cooler '{}', the pumparound loop cooler of \
                     column '{}': its duty is the column's, set each tick to bring the loop \
                     to its return temperature (docs/DESIGN.md §77.2). Set the return \
                     temperature instead",
                    control.name,
                    graph.node(node).name,
                    graph.node(column).name
                )));
            }
        }
    }

    // Step 3c: the trips (M22), after every node exists, for the same reason.
    build_trips(&mut graph, &slate, &scenario.trips, &scenario.pipes)?;

    // Step 4: select solver impls from [fidelity]; unknown names are errors
    // listing the valid options.
    // The flow solver's name is checked here, in its old place, so a file with
    // two bad names is told about this one first, as it always was; the solver
    // itself is built after the line flash it reads densities through (M53).
    if !matches!(scenario.fidelity.flow.as_str(), "newton" | "simple") {
        return Err(SimError::Scenario(format!(
            "unknown flow solver '{}' (valid: newton, simple)",
            scenario.fidelity.flow
        )));
    }
    let thermo = select_thermo(&scenario.fidelity.thermo)?;
    let reactions: Box<dyn ReactionModel> = match scenario.fidelity.reactions.as_str() {
        "none" => Box::new(refinery_solvers::NoReactions),
        // The FCC placeholder table (M4.1). Both reacting fidelities resolve
        // their lumps against the slate by name, so an absent lump is a
        // load-time error, not a solve-time surprise.
        "lookup" => Box::new(refinery_solvers::SimpleLookup::fcc_demo(&slate)?),
        // FCC 4-lump Arrhenius kinetics (M4.2), integrated with fixed-count RK4
        // over the reactor's `tau_s`.
        "fcc" => Box::new(refinery_solvers::FourLump::fcc(&slate)?),
        // Four-lump VGO hydrocracking (M57.2), solved exactly at every
        // residence time, so it may sit in a catalyst bed (docs/DESIGN.md §62.3).
        "hydrocracking" => Box::new(refinery_solvers::Hydrocracking::song_2017(&slate)?),
        // The same network over the slate's own cuts, by boiling range (M91.1,
        // docs/DESIGN.md §88.1), the cuts named in `[hydrocracking_cuts]`.
        "hydrocracking_cuts" => {
            let Some(table) = &scenario.hydrocracking_cuts else {
                return Err(SimError::Scenario(
                    "reactions = \"hydrocracking_cuts\" needs a [hydrocracking_cuts] table \
                     naming the cuts that take part, by range (docs/DESIGN.md §88.1)"
                        .into(),
                ));
            };
            let shares = |range: &BTreeMap<String, f64>| {
                range
                    .iter()
                    .map(|(cut, share)| (cut.clone(), *share))
                    .collect()
            };
            let cuts = refinery_solvers::CutRanges {
                feed: table.feed.clone(),
                distillate: shares(&table.distillate),
                naphtha: shares(&table.naphtha),
                gas: shares(&table.gas),
            };
            Box::new(refinery_solvers::HydrocrackingCuts::song_2017(
                &slate, &cuts,
            )?)
        }
        other => {
            return Err(SimError::Scenario(format!(
                "unknown reaction model '{other}' (valid: none, lookup, fcc, hydrocracking, \
                 hydrocracking_cuts)"
            )))
        }
    };
    if scenario.hydrocracking_cuts.is_some() && reactions.name() != "hydrocracking_cuts" {
        return Err(SimError::Scenario(format!(
            "a [hydrocracking_cuts] table with reactions = \"{}\": only the cracker over cuts \
             reads it, so it would change nothing (docs/DESIGN.md §88.1)",
            scenario.fidelity.reactions
        )));
    }
    order_uptake(scenario, &slate, reactions.as_ref())?;

    // Read on every plant, so an unknown or unread level is refused whatever
    // the separation; only the heat-balance cascade holds liquid, so only it
    // carries the model (M89.0, docs/DESIGN.md §86).
    let column_pressure = column_pressure_model(column_level);
    let condenser_rating = condenser_rating_model(condenser_rating(scenario)?);
    let separation: Box<dyn SeparationModel> = match scenario.fidelity.separation.as_str() {
        // M3.2's boiling-range splitter, and the default (see `Fidelity`).
        "cut_point" => Box::new(refinery_solvers::CutPointSplitter),
        // The M7.3 equilibrium-stage cascade. Its pairing with `thermo` is
        // already settled by `require_compatible_fidelity` in step 0.
        "cascade" => Box::new(refinery_solvers::StageCascade::new()),
        // The M60 heat-balance cascade: the same stages, each stage's vapour from
        // its own energy balance, so a feed hot from its furnace is admitted
        // (docs/DESIGN.md §65). Validated exactly as `"cascade"` is.
        "heat_balance" => Box::new(
            refinery_solvers::HeatBalanceCascade::with_column_pressure(column_pressure)
                .rated_by(condenser_rating),
        ),
        other => {
            return Err(SimError::Scenario(format!(
                "unknown separation model '{other}' (valid: cut_point, cascade, heat_balance)"
            )))
        }
    };

    // The heat-capacity seam (M16.2). Every pairing it cannot work in was
    // already refused in step 0, in both directions, so this match only has to
    // name the model.
    let enthalpy = select_enthalpy(&scenario.fidelity.heat_capacity)?;

    // The line flash (M53, docs/DESIGN.md §58), held TWICE from one key: the
    // engine's sweep settles each node on it, and the flow solver reads each
    // two-phase edge's density through its own instance, with its own copies of
    // the two property seams. All four are stateless, so the copies cannot
    // disagree; `select_*` is the one place each name is read.
    let line_flash = select_line_flash(&scenario.fidelity.line_flash, scenario, &slate)?;
    let solver_flash = refinery_solvers::network::OwnedLineFlash::new(
        select_line_flash(&scenario.fidelity.line_flash, scenario, &slate)?,
        select_thermo(&scenario.fidelity.thermo)?,
        select_enthalpy(&scenario.fidelity.heat_capacity)?,
    );
    let flow: Box<dyn FlowSolver> = match scenario.fidelity.flow.as_str() {
        "newton" => {
            Box::new(refinery_solvers::NewtonFlowSolver::default().with_line_flash(solver_flash))
        }
        _ => Box::new(refinery_solvers::SimpleFlowSolver::default().with_line_flash(solver_flash)),
    };

    // Step 5: a pump's suction limit needs a liquid and a thermo model that has
    // a bubble pressure (M50, docs/DESIGN.md §55) — the first check that needs
    // the built model rather than its name.
    require_pump_suction_answerable(&graph, &phases, thermo.as_ref(), &slate)?;
    // And a supply must not boil at its own declared pressure (M52,
    // docs/DESIGN.md §57) — the rule the supply commands keep at runtime.
    require_supplies_below_boiling(&graph, thermo.as_ref(), line_flash.as_ref(), &slate)?;
    // The gas each closed tank's declared pressure means, over its liquid's own
    // vapour (M99, docs/DESIGN.md §99).
    fill_gas_spaces(&mut graph, thermo.as_ref(), &slate)?;

    let config = EngineConfig {
        dt: refinery_core::units::Seconds(scenario.simulation.dt),
    };
    Ok(Engine::new(
        graph, slate, config, flow, thermo, reactions, separation, boiloff, enthalpy, line_flash,
    ))
}

/// The thermo model a `[fidelity] thermo` name selects.
fn select_thermo(name: &str) -> Result<Box<dyn ThermoModel>, SimError> {
    match name {
        "constant" => Ok(Box::new(refinery_solvers::ConstantThermo)),
        // Raoult over a Clausius–Clapeyron vapour pressure with Trouton's rule
        // for Δh_vap (M7.2). Selectable from M7.3, when the cascade gave a
        // K-value its first consumer — see `Fidelity::thermo`.
        "trouton" => Ok(Box::new(refinery_solvers::TroutonThermo::new())),
        other => Err(SimError::Scenario(format!(
            "unknown thermo model '{other}' (valid: constant, trouton)"
        ))),
    }
}

/// The heat-capacity model a `[fidelity] heat_capacity` name selects (M16.2).
/// Every pairing it cannot work in was refused in step 0, in both directions,
/// so this only has to name the model.
fn select_enthalpy(name: &str) -> Result<Box<dyn EnthalpyModel>, SimError> {
    match name {
        "constant" => Ok(Box::new(refinery_solvers::ConstantEnthalpy)),
        "linear" => Ok(Box::new(refinery_solvers::LinearCpEnthalpy)),
        other => Err(SimError::Scenario(format!(
            "unknown heat capacity model '{other}' (valid: constant, linear)"
        ))),
    }
}

/// The line flash a `[fidelity] line_flash` name selects (M53,
/// docs/DESIGN.md §58). What a plant selecting `"equilibrium"` may hold was
/// settled in step 0 (`require_line_flash_plant`).
///
/// `"equilibrium_with_gases"` (M92.1, docs/DESIGN.md §89.1) is built with the
/// slate's dissolving laws, from each liquid cut's `gas_solubility` entries:
/// called twice (the engine's and the flow solver's instance), it builds the
/// same model twice from the same file.
pub(crate) fn select_line_flash(
    name: &str,
    scenario: &ScenarioFile,
    slate: &Slate,
) -> Result<Box<dyn LineFlashModel>, SimError> {
    match name {
        "none" => Ok(Box::new(refinery_solvers::NoLineFlash)),
        "equilibrium" => Ok(Box::new(refinery_solvers::EquilibriumLineFlash::default())),
        GAS_AND_LIQUID => Ok(Box::new(refinery_solvers::EquilibriumWithGases::new(
            dissolving_gases(scenario, slate)?,
        )?)),
        GAS_IN_STILL_OIL => Ok(Box::new(
            refinery_solvers::EquilibriumWithGases::with_still_oil(dissolving_gases(
                scenario, slate,
            )?)?,
        )),
        other => Err(SimError::Scenario(format!(
            "unknown line flash model '{other}' (valid: none, equilibrium, {GAS_AND_LIQUID}, \
             {GAS_IN_STILL_OIL})"
        ))),
    }
}

/// Each gas member some cut dissolves, with its law in every cut (M92.1):
/// slate order, so the model is the same whichever instance asks.
fn dissolving_gases(
    scenario: &ScenarioFile,
    slate: &Slate,
) -> Result<Vec<refinery_solvers::DissolvingGas>, SimError> {
    use refinery_core::units::{Kelvin, Pascal, PascalPerKelvin};
    let mut gases = Vec::new();
    for (gas, member) in slate.iter().enumerate() {
        let mut laws = vec![None; slate.len()];
        let mut any = false;
        for (cut, def) in scenario.components.iter().enumerate() {
            for entry in def.gas_solubility.iter().filter(|e| e.gas == member.name) {
                // Guo's law in MPa and °C, carried in Pa and K.
                laws[cut] = Some(refinery_solvers::HenryLaw {
                    a: Pascal(entry.a_mpa * 1e6),
                    b: Pascal(entry.b_mpa * 1e6),
                    c: PascalPerKelvin(entry.c_mpa_per_k * 1e6),
                    held_above: Kelvin(entry.held_above_c + 273.15),
                });
                any = true;
            }
        }
        if any {
            gases.push(refinery_solvers::DissolvingGas { gas, laws });
        }
    }
    Ok(gases)
}

/// Select the boil-off model, and say whether it needs vent edges.
///
/// **Two answers from one match, deliberately.** The topology a plant is built
/// with and the model it runs must agree about whether a holdup can boil: build
/// the vents without the model and the plant carries three dead edges; select
/// the model without the vents and the first boiling tank fails the tick with
/// nowhere to put its vapour (`Engine::tick` refuses exactly that). Returning
/// the pair makes the agreement structural rather than a convention two call
/// sites keep.
/// The column-pressure level `[fidelity] column_pressure` and a frontend's
/// cap select (M89.0, M89.1; docs/DESIGN.md §86): the lowest of the two and
/// the highest level any column on the plant declares — `"controlled"`
/// where a column's pressure loop is declared, `"limit"` where a
/// `condenser_limit` is, else `"held"`. A file's level that no column
/// declares the keys for is refused, naming the keys; a cap is never refused
/// for lowering nothing. An unknown level is refused either way.
fn column_pressure_level(scenario: &ScenarioFile) -> Result<ColumnPressureLevel, SimError> {
    let parse = |key: &str, name: &str| {
        ColumnPressureLevel::parse(name).ok_or_else(|| {
            let valid: Vec<&str> = ColumnPressureLevel::ALL.iter().map(|l| l.name()).collect();
            SimError::Scenario(format!(
                "unknown {key} '{name}' (valid: {})",
                valid.join(", ")
            ))
        })
    };
    // The highest level the plant's own columns declare the keys for.
    let declared = if scenario
        .controls
        .iter()
        .any(|def| column_loop_column(scenario, def).is_some())
    {
        ColumnPressureLevel::Controlled
    } else if scenario.nodes.values().any(|node| {
        matches!(node, NodeDef::Column { cascade: Some(def), .. } if def.condenser_limit.is_some())
    }) {
        ColumnPressureLevel::Limit
    } else {
        ColumnPressureLevel::Held
    };
    let mut level = declared;
    if let Some(name) = &scenario.fidelity.column_pressure {
        let written = parse("column_pressure", name)?;
        if written > declared {
            let needs = match written {
                ColumnPressureLevel::Controlled => {
                    "a pressure loop on a column's condenser (a [[controls]] loop whose \
                     measurement and actuator are the column)"
                }
                _ => "condenser_limit",
            };
            return Err(SimError::Scenario(format!(
                "[fidelity] column_pressure = \"{name}\", but no column on this plant declares \
                 {needs}: nothing would read the level (docs/DESIGN.md §86) — declare it on a \
                 column that holds liquid, or drop the key"
            )));
        }
        level = written;
    }
    if let Some(name) = &scenario.fidelity.column_pressure_cap {
        level = level.min(parse("column pressure cap", name)?);
    }
    Ok(level)
}

/// The rating `[fidelity] condenser_rating` and a frontend's cap select
/// for a condenser on its cooling water (M89.2, docs/DESIGN.md §86.2): the
/// lowest of the two and the highest the plant supports — `"zones"` where a
/// column's condenser declares `water_flow_kg_per_s`, else
/// `"one_temperature"`, which nothing then reads. `"zones"` written on a
/// plant with no condenser on its water is refused, naming the key; a cap is
/// never refused. An unknown rating is refused either way.
fn condenser_rating(scenario: &ScenarioFile) -> Result<CondenserRating, SimError> {
    let parse = |key: &str, name: &str| {
        CondenserRating::parse(name).ok_or_else(|| {
            let valid: Vec<&str> = CondenserRating::ALL.iter().map(|r| r.name()).collect();
            SimError::Scenario(format!(
                "unknown {key} '{name}' (valid: {})",
                valid.join(", ")
            ))
        })
    };
    let watered = scenario.nodes.values().any(|node| {
        matches!(
            node,
            NodeDef::Column { cascade: Some(def), .. }
                if def.condenser_limit.as_ref().is_some_and(|c| c.water_flow_kg_per_s.is_some())
        )
    });
    let mut rating = if watered {
        CondenserRating::Zones
    } else {
        CondenserRating::OneTemperature
    };
    if let Some(name) = &scenario.fidelity.condenser_rating {
        let written = parse("condenser_rating", name)?;
        if written > rating {
            return Err(SimError::Scenario(format!(
                "[fidelity] condenser_rating = \"{name}\", but no column on this plant declares \
                 condenser_limit.water_flow_kg_per_s: nothing would read the rating \
                 (docs/DESIGN.md §86.2) — declare its condenser's water, or drop the key"
            )));
        }
        rating = written;
    }
    if let Some(name) = &scenario.fidelity.condenser_rating_cap {
        rating = rating.min(parse("condenser rating cap", name)?);
    }
    Ok(rating)
}

/// The model of a condenser rating (M89.2, docs/DESIGN.md §86.2).
fn condenser_rating_model(
    rating: CondenserRating,
) -> Box<dyn refinery_core::traits::CondenserRatingModel> {
    match rating {
        CondenserRating::OneTemperature => Box::new(refinery_solvers::OneTemperatureRating),
        CondenserRating::Zones => Box::new(refinery_solvers::ZonesRating::default()),
    }
}

/// The model of a column-pressure level (M89.0, docs/DESIGN.md §86).
fn column_pressure_model(
    level: ColumnPressureLevel,
) -> Box<dyn refinery_core::traits::ColumnPressureModel> {
    match level {
        ColumnPressureLevel::Held => Box::new(refinery_solvers::HeldPressure),
        ColumnPressureLevel::Limit => Box::new(refinery_solvers::CondenserLimitPressure),
        ColumnPressureLevel::Controlled => Box::new(refinery_solvers::ControlledPressure),
    }
}

/// The column a control loop's actuator names, if it names one (M89.1,
/// docs/DESIGN.md §86.1): a column's pressure loop, whose actuator is the
/// column's condenser.
fn column_loop_column(scenario: &ScenarioFile, def: &ControlDef) -> Option<String> {
    match &def.actuator {
        ActuatorDef::Node(name)
            if matches!(scenario.nodes.get(name), Some(NodeDef::Column { .. })) =>
        {
            Some(name.clone())
        }
        _ => None,
    }
}

/// Each column's pressure loop declared on its condenser (M89.1,
/// docs/DESIGN.md §86.1), and the loops to build. A loop on a column needs
/// the column's `condenser_limit` and may not be a cascade's secondary; its
/// condenser declares `"controlled"` whatever level it runs at. At
/// `"controlled"` the loop is built, its condenser's free share starting at
/// a PI loop's `initial_output`; below it the loop is left out — its keys
/// unread, its condenser all free, M75's exactly — and the faceplate's
/// `level` says so.
///
/// **An overhead drop** (M90.1, docs/DESIGN.md §87) is read only on a column
/// whose loop is built and with `drop` at `"lumped"`: the loop is what reads
/// the drum. A drop on a condenser with no pressure loop is refused.
fn declare_column_loops(
    graph: &mut PlantGraph,
    scenario: &ScenarioFile,
    level: ColumnPressureLevel,
    drop: OverheadDropLevel,
) -> Result<Vec<ControlDef>, SimError> {
    let mut kept = Vec::with_capacity(scenario.controls.len());
    for def in &scenario.controls {
        let Some(column) = column_loop_column(scenario, def) else {
            kept.push(def.clone());
            continue;
        };
        if let Some(primary) = scenario.controls.iter().find(
            |other| matches!(&other.actuator, ActuatorDef::Loop(link) if link.name == def.name),
        ) {
            return Err(SimError::Scenario(format!(
                "control loop '{}' drives column '{column}''s pressure loop '{}' as a cascade: a \
                 column's pressure loop is no cascade's secondary (docs/DESIGN.md §86.1)",
                primary.name, def.name
            )));
        }
        let id = graph.find_node(&column).ok_or_else(|| {
            SimError::Scenario(format!("internal: column '{column}' is not on the graph"))
        })?;
        let condenser = match &mut graph.node_mut(id).kind {
            NodeKind::Column {
                cascade: Some(spec),
                ..
            } => spec
                .holdup
                .as_deref_mut()
                .and_then(|holdup| holdup.condenser.as_mut()),
            _ => None,
        };
        let Some(condenser) = condenser else {
            return Err(SimError::Scenario(format!(
                "control loop '{}' moves column '{column}''s condenser, which is not declared: a \
                 column's pressure loop floods its condenser's tubes, and only a condenser \
                 declared as a limit has them (docs/DESIGN.md §86.1) — declare condenser_limit on \
                 the column (it needs holdup)",
                def.name
            )));
        };
        condenser.declared = ColumnPressureLevel::Controlled;
        if level >= ColumnPressureLevel::Controlled {
            if let Some(start) = def.initial_output.filter(|u| (0.0..=1.0).contains(u)) {
                condenser.free_share = start;
            }
            if drop >= OverheadDropLevel::Lumped {
                if let Some(overhead) = condenser.overhead_drop.as_mut() {
                    overhead.read = true;
                }
            }
            kept.push(def.clone());
        }
    }
    // A drop with no loop to read the drum (M90.1).
    for id in graph.node_ids() {
        if let NodeKind::Column {
            cascade: Some(spec),
            ..
        } = &graph.node(id).kind
        {
            let condenser = spec
                .holdup
                .as_deref()
                .and_then(|holdup| holdup.condenser.as_ref());
            if let Some(condenser) = condenser {
                if condenser.overhead_drop.is_some()
                    && condenser.declared < ColumnPressureLevel::Controlled
                {
                    return Err(SimError::Scenario(format!(
                        "column '{}' declares condenser_limit.overhead_drop_bar but no pressure \
                         loop on its condenser: the drop puts its top above its reflux drum, and \
                         only the loop reads the drum (docs/DESIGN.md §87) — declare the loop \
                         (a [[controls]] loop whose measurement and actuator are the column), or \
                         drop the key",
                        graph.node(id).name
                    )));
                }
            }
        }
    }
    Ok(kept)
}

/// Whether a column's overhead drop is read (M90.1, docs/DESIGN.md §87):
/// `[fidelity] overhead_drop`, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OverheadDropLevel {
    /// The top at its drum's pressure, as before M90.
    Unread,
    /// The line and the condenser one Darcy–Weisbach resistance.
    Lumped,
}

impl OverheadDropLevel {
    const ALL: [OverheadDropLevel; 2] = [OverheadDropLevel::Unread, OverheadDropLevel::Lumped];

    fn name(self) -> &'static str {
        match self {
            OverheadDropLevel::Unread => "none",
            OverheadDropLevel::Lumped => "lumped",
        }
    }
}

/// The level `[fidelity] overhead_drop` and a frontend's cap select (M90.1,
/// docs/DESIGN.md §87): the lowest of the two and the highest the plant
/// declares — `"lumped"` where a condenser declares `overhead_drop_bar`.
/// `"lumped"` written with no drop declared is refused; a cap never is. An
/// unknown level is refused either way.
fn overhead_drop_level(scenario: &ScenarioFile) -> Result<OverheadDropLevel, SimError> {
    let parse = |key: &str, name: &str| {
        OverheadDropLevel::ALL
            .into_iter()
            .find(|level| level.name() == name)
            .ok_or_else(|| {
                let valid: Vec<&str> = OverheadDropLevel::ALL.iter().map(|l| l.name()).collect();
                SimError::Scenario(format!(
                    "unknown {key} '{name}' (valid: {})",
                    valid.join(", ")
                ))
            })
    };
    let declared = scenario.nodes.values().any(|node| {
        matches!(
            node,
            NodeDef::Column { cascade: Some(def), .. }
                if def.condenser_limit.as_ref().is_some_and(|c| c.overhead_drop_bar.is_some())
        )
    });
    let mut level = if declared {
        OverheadDropLevel::Lumped
    } else {
        OverheadDropLevel::Unread
    };
    if let Some(name) = &scenario.fidelity.overhead_drop {
        let written = parse("overhead_drop", name)?;
        if written > level {
            return Err(SimError::Scenario(format!(
                "[fidelity] overhead_drop = \"{name}\", but no column on this plant declares \
                 condenser_limit.overhead_drop_bar: nothing would read it (docs/DESIGN.md §87) \
                 — declare the drop, or drop the key"
            )));
        }
        level = written;
    }
    if let Some(name) = &scenario.fidelity.overhead_drop_cap {
        level = level.min(parse("overhead drop cap", name)?);
    }
    Ok(level)
}

fn select_boiloff(name: &str) -> Result<(Box<dyn BoilOffModel>, bool), SimError> {
    match name {
        // The default, and what every file written before M12 means.
        "none" => Ok((Box::new(refinery_solvers::NoBoilOff), false)),
        // The M12.1 equilibrium flash. Its pairing with `thermo` is already
        // settled by `require_compatible_fidelity` in step 0.
        "flash" => Ok((Box::new(refinery_solvers::FlashBoilOff), true)),
        other => Err(SimError::Scenario(format!(
            "unknown boil-off model '{other}' (valid: none, flash)"
        ))),
    }
}

/// Build one vent edge per liquid holdup, tank → `Atmosphere`, for a plant whose
/// boil-off model can boil (docs/DESIGN.md §14 fork 4).
///
/// **Why the loader builds these and the scenario does not declare them.** The
/// demo this milestone ships is `crude_column_cascade.toml` with ONE line
/// changed, which is the M7 pair pattern it is meant to be diffed against — and
/// a file that had to declare an atmosphere node and a vent pipe per tank would
/// differ by nine lines instead of one, so the difference in the numbers would
/// no longer be attributable to the key. It is also the `leak_to` precedent
/// (M6.0): a leak path is graph surgery performed at LOAD, because a topology
/// that appears mid-run changes the snapshot's shape mid-run.
///
/// **An existing `Atmosphere` is reused rather than joined by a second one.** A
/// plant may already have one (`leaking_line.toml` does); two would be two names
/// for the outside world, and the vapour would leave through whichever the
/// loader happened to pick.
fn build_boiloff_vents(
    graph: &mut PlantGraph,
    components: usize,
    nodes: &indexmap::IndexMap<String, NodeDef>,
) -> Result<(), SimError> {
    let tanks: Vec<NodeId> = graph
        .node_ids()
        .filter(|id| matches!(graph.node(*id).kind, NodeKind::Tank(_)))
        .collect();
    if tanks.is_empty() {
        // A plant with no holdup selects a boil-off model and gets no vents,
        // which is not an error: the key says what a holdup WOULD do.
        return Ok(());
    }

    // Every tank that names a destination, keyed by the tank's node id. Built
    // before the atmosphere is, because a plant on which EVERY tank routes its
    // vent elsewhere still needs one: the receiving drum has a vent of its own,
    // and the file that declared the drum did not have to say where it goes.
    let mut declared: BTreeMap<NodeId, &str> = BTreeMap::new();
    for tank in &tanks {
        let name = graph.node(*tank).name.as_str();
        if let Some(NodeDef::Tank {
            vent_to: Some(destination),
            ..
        }) = nodes.get(name)
        {
            declared.insert(*tank, destination.as_str());
        }
    }

    let existing_atmosphere = graph
        .node_ids()
        .find(|id| matches!(graph.node(*id).kind, NodeKind::Atmosphere));
    let atmosphere = match existing_atmosphere {
        Some(existing) => existing,
        None => {
            const VENT_ATMOSPHERE: &str = "boiloff_atmosphere";
            if graph.find_node(VENT_ATMOSPHERE).is_some() {
                return Err(SimError::Scenario(format!(
                    "this plant selects `[fidelity] boiloff` with a model that vents, whose                      atmosphere node would be named '{VENT_ATMOSPHERE}' — and the plant                      already has a node by that name which is not an atmosphere. Rename it,                      or declare `type = \"atmosphere\"` on it and the vents will use it"
                )));
            }
            graph.add_node(Node {
                name: VENT_ATMOSPHERE.into(),
                kind: NodeKind::Atmosphere,
                heat_input: Watt::ZERO,
            })
        }
    };

    for tank in tanks {
        // Where this tank's vapour goes: the atmosphere above by default, or
        // whatever `vent_to` named (M14, docs/DESIGN.md §16 forks 2 and 5).
        let destination = match declared.get(&tank) {
            None => atmosphere,
            Some(name) => resolve_vent_destination(graph, tank, name)?,
        };
        let name = format!("{}__boiloff_vent", graph.node(tank).name);
        if graph.edge_ids().any(|eid| graph.pipe(eid).name == name) {
            return Err(SimError::Scenario(format!(
                "tank '{}' would vent its boil-off through an edge named '{name}', and this                  plant already has a pipe by that name. Rename it",
                graph.node(tank).name
            )));
        }
        // **Geometry of ZERO, for the leak orifice's reason.** A vent has no
        // length to resist with and no bore that means anything: its flow is
        // prescribed by the holdup's enthalpy balance, and `compile_edge`
        // returns on the role before reading either. Writing plausible numbers
        // here would put a second, silent resistance in a path that has none.
        //
        // The direction is tank → atmosphere, so graph-positive IS outward and
        // the engine's write needs no sign flip.
        graph.add_pipe(
            tank,
            destination,
            Pipe {
                name,
                length: Meter(0.0),
                diameter: Meter(0.0),
                friction_factor: 0.0,
                elevation_change: Meter(0.0),
                ambient_ua: WattPerKelvin(0.0),
                leak: LeakRole::BoilOffVent { emitter: tank },
                stream: Stream::stagnant(components, T_AMBIENT, P_ATM),
            },
        );
    }
    // The cycle refusal, and it has ONE owner rather than a copy here: the
    // engine needs an emitter-before-receiver evaluation order every tick, and a
    // cycle is exactly the graph for which no such order exists
    // (`PlantGraph::holdup_evaluation_order`, docs/DESIGN.md §16 fork 5). Asking
    // for it at LOAD is what turns "the first tick fails" into "the file is
    // refused", and the two answers cannot disagree because they are one
    // function.
    graph.holdup_evaluation_order()?;
    Ok(())
}

/// Build one overflow edge per tank, `<tank>__overflow`, to the plant's first
/// `Atmosphere` — or to a new `overflow_atmosphere` node when the plant has none
/// (M23, docs/DESIGN.md §27 fork 2).
///
/// **Every tank, not only tanks that opt in.** The brim is a property of every
/// shell; a per-tank key would leave the default silently overfilling, which is
/// the state this milestone exists to remove.
///
/// **An existing `Atmosphere` is reused**, the vents' rule, and that includes the
/// vents' own `boiloff_atmosphere` — which is why a boil-off plant with no
/// declared atmosphere keeps its bytes. A NEW atmosphere node is not free: the
/// solvers seed every free node at the mean of the pinned pressures, so one more
/// pinned node at `P_ATM` moves tick 1's starting point inside the tolerance ball
/// (§27 premise 2). Accepted by the user; the reference was re-set once.
///
/// **The name is the frontend's only handle on the edge.** `EdgeSnapshot` does
/// not publish the edge's role, so a declared pipe that took the name would be
/// read as the spill. That is why the collision is refused rather than suffixed.
///
/// **Zero geometry, direction tank → atmosphere**, the vents' convention: its
/// flow is written by the engine, and graph-positive is outward.
fn build_overflow_edges(graph: &mut PlantGraph, components: usize) -> Result<(), SimError> {
    let tanks: Vec<NodeId> = graph
        .node_ids()
        .filter(|id| matches!(graph.node(*id).kind, NodeKind::Tank(_)))
        .collect();
    if tanks.is_empty() {
        return Ok(());
    }
    let existing_atmosphere = graph
        .node_ids()
        .find(|id| matches!(graph.node(*id).kind, NodeKind::Atmosphere));
    let atmosphere = match existing_atmosphere {
        Some(existing) => existing,
        None => {
            const OVERFLOW_ATMOSPHERE: &str = "overflow_atmosphere";
            if graph.find_node(OVERFLOW_ATMOSPHERE).is_some() {
                return Err(SimError::Scenario(format!(
                    "this plant has tanks, whose overflow atmosphere would be named \
                     '{OVERFLOW_ATMOSPHERE}' — and the plant already has a node by that name \
                     which is not an atmosphere. Rename it, or declare `type = \"atmosphere\"` \
                     on it and the overflows will use it (docs/DESIGN.md §27 fork 2)"
                )));
            }
            graph.add_node(Node {
                name: OVERFLOW_ATMOSPHERE.into(),
                kind: NodeKind::Atmosphere,
                heat_input: Watt::ZERO,
            })
        }
    };
    for tank in tanks {
        let name = format!("{}__overflow", graph.node(tank).name);
        if graph.edge_ids().any(|eid| graph.pipe(eid).name == name) {
            return Err(SimError::Scenario(format!(
                "tank '{}' spills over its brim through an edge named '{name}', and this \
                 plant already has a pipe by that name. A frontend finds a tank's spill by \
                 that name, so it cannot be shared. Rename the pipe (docs/DESIGN.md §27 \
                 fork 2)",
                graph.node(tank).name
            )));
        }
        graph.add_pipe(
            tank,
            atmosphere,
            Pipe {
                name,
                length: Meter(0.0),
                diameter: Meter(0.0),
                friction_factor: 0.0,
                elevation_change: Meter(0.0),
                ambient_ua: WattPerKelvin(0.0),
                leak: LeakRole::Overflow { owner: tank },
                stream: Stream::stagnant(components, T_AMBIENT, P_ATM),
            },
        );
    }
    Ok(())
}

/// Resolve a tank's `vent_to` to a node that may receive its vapour
/// (docs/DESIGN.md §16 fork 5).
///
/// Two kinds are admitted and each of the rest is refused **for its own
/// reason**, because M11 fork 4 is the precedent: a trigger naming four node
/// kinds from memory was falsified by the first slice that enumerated the type,
/// and `NodeKind` has fourteen variants. The match below is exhaustive, so a
/// fifteenth cannot be admitted by omission.
fn resolve_vent_destination(
    graph: &PlantGraph,
    tank: NodeId,
    destination: &str,
) -> Result<NodeId, SimError> {
    let tank_name = graph.node(tank).name.clone();
    let target = graph.find_node(destination).ok_or_else(|| {
        SimError::Scenario(format!(
            "tank '{tank_name}' declares vent_to = '{destination}', which is not a node in \
             this plant"
        ))
    })?;
    if target == tank {
        return Err(SimError::Scenario(format!(
            "tank '{tank_name}' declares vent_to = '{destination}', which is itself. A vent \
             carries vapour OUT of the holdup that boiled it; a self-loop would hand the \
             vapour straight back to the inventory the flash took it from, and the tank \
             would boil for ever at no cost"
        )));
    }
    let reason = match &graph.node(target).kind {
        // The two admitted kinds. An `Atmosphere` is today's behaviour written
        // out rather than left to the default; a `Tank` is the recovery drum,
        // and it is the only holdup in this engine whose state is an inventory
        // of LIQUID, which is what a condensate is.
        NodeKind::Atmosphere | NodeKind::Tank(_) => return Ok(target),
        NodeKind::Separator(_) => {
            "a separator, which only a plant with no tanks to vent holds so far"
        }
        NodeKind::Vessel(_) => {
            "a gas holdup whose state is a pressure, so an arriving condensate has nowhere \
             to be. That is the pressurised two-phase holdup (`docs/DEFERRED.md` B11)"
        }
        NodeKind::Sink { .. } => {
            "a sink, whose composition is DECLARED. Routing a computed vapour into a \
             declared composition is the `Atmosphere` back-feed problem under another name; \
             and a flare is combustion (`docs/DEFERRED.md` B7), not a sink"
        }
        NodeKind::Source { .. } => "a source: pinned, and upstream by definition",
        NodeKind::Column { .. } => {
            "a column, which has its own separation and its own inlet contract. A vent is \
             not a feed, and a cascade's saturated-liquid feed guard would refuse it anyway"
        }
        NodeKind::Reactor { .. } => {
            "a reactor: a zero-volume node with an IMPOSED outlet temperature, so a stream              arriving there loses the state that says how much of it can condense, and the              next paragraph's arithmetic applies as well"
        }
        NodeKind::Junction
        | NodeKind::Pump { .. }
        | NodeKind::Valve { .. }
        | NodeKind::ReliefValve { .. }
        | NodeKind::CheckValve { .. }
        | NodeKind::Furnace { .. }
        | NodeKind::Cooler { .. }
        | NodeKind::WaterCooler { .. }
        | NodeKind::CoilCell { .. }
        | NodeKind::BedReactor { .. }
        | NodeKind::BedHydrogen { .. }
        | NodeKind::Compressor { .. }
        | NodeKind::HeatExchanger => {
            "a zero-volume node. The condensate would have to leave again in the same tick \
             by a pressure-driven edge, but a vent's flow is PRESCRIBED and the hydraulic \
             solve cannot see it, so the node's mass balance would carry an inflow nothing \
             balances. Not unsupported — arithmetically inconsistent"
        }
    };
    Err(SimError::Scenario(format!(
        "tank '{tank_name}' declares vent_to = '{destination}', which is {reason}. A \
         boil-off vent may end at an `atmosphere` (the default) or at another `tank` \
         (docs/DESIGN.md §16 fork 5)"
    )))
}

/// Build the canonical slate from the `[[components]]` table, in file order.
///
/// An empty table is the water-only slate rather than an error: that is what
/// every pre-M3 scenario means, and making it explicit would churn every file
/// for no gain. Duplicate names ARE an error — `Composition` is written by name,
/// so two cuts called the same thing make a composition ambiguous, and
/// `Slate::index_of` would silently resolve every mention to the first.
/// Build the plant's control loops from `[[controls]]`, after every node exists.
///
/// Declaration order is `LoopId` order and execution order, exactly as `[nodes]`
/// order fixes node ids.
///
/// The refusals here are fork 5's, and each closes a way a file can declare a
/// loop that would run and be wrong rather than fail:
///
/// - tuning that belongs to the other algorithm, in both directions
///   (`integral_time_s` and `initial_output` on `"p"`; either of them missing on
///   `"pi"`),
/// - two loops naming one actuator, which is two writers of one opening with no
///   defined resolution order — split-range and override control are real, and are
///   deferred *with an arbitration*, not left to declaration order,
/// - a level measured on a node that is not a `Tank`, or a pressure measured on
///   one that is not a `Vessel` — three distinct refusals on the pressure side
///   alone (a tank, whose pressure IS its level in a worse unit; a junction, whose
///   pressure is genuinely solved and absent at tick 0, refused as a scope
///   decision since M19; and the boundary kinds, whose pressures are pinned by
///   declaration),
/// - a temperature measured on anything that is not a holdup (M17) or a furnace or
///   cooler OUTLET (M19) — refused with its own reason for the other zero-volume
///   kinds, for a relief valve, for a column or reactor and for a boundary,
/// - a flow (M20, docs/DESIGN.md §24) measured anywhere but a pipe this file
///   DECLARES, which is one of the actuating valve's own two pipes and declares no
///   `leak_to`; `node` and `pipe` both given or neither, and a flow asked of a
///   node or another variable asked of a pipe,
/// - a setpoint or a gain key belonging to ANOTHER variable, every direction,
/// - an actuator the variable cannot pair with (docs/DESIGN.md §21 fork 3's table:
///   a valve for a level, a pressure or a flow, a cooler or furnace for a
///   temperature), each refused pairing with its own reason, and a `ReliefValve`
///   always,
/// - a direction of action the actuator contradicts: a cooler must be direct, a
///   furnace and a flow loop's valve must SAY reverse, and a level or pressure
///   loop's valve must be a drain of its holdup (direct, the default) or a fill
///   that SAYS reverse — one hop, both ways, and a valve that is neither is
///   refused in either direction (M29, docs/DESIGN.md §32),
/// - `max_duty_mw` missing on a cooler or present on a valve, not finite and
///   positive, or a declared cooler duty outside `[0, max_duty_mw]`.
///
/// `PlantGraph::measure` is called here exactly as the tick pass calls it, with the
/// empty `NodeStates` and the absent hydraulic solution that are the truth at load.
/// A pipe's flow therefore has no measurement at load either (§24 fork 2), and
/// takes the outlet loop's rule below unchanged. For a level, a pressure or a
/// holdup's temperature — all STORED quantities — that gives a real measurement, and
/// a snapshot taken before the first tick reports it. For a furnace or cooler
/// OUTLET it gives none, because an outlet is resolved by the tick and does not
/// exist before the first one (docs/DESIGN.md §23): the loop is born without a
/// measurement, and the tick's "no measurement, no action" rule holds it until it
/// has one. It is never given a stand-in. `last_output` is
/// seeded through `PlantGraph::actuator_position` — the reader the tick pass and
/// the MANUAL→AUTO transfer also use — which is what MANUAL would report and what
/// AUTO overwrites on tick 1.
///
/// That same measurement is what a PI loop's memory is derived AGAINST: fork 5's
/// `initial_output` says where the actuator starts, and the integral term is
/// whatever makes the controller ask for that position given the error standing at
/// load. So the declared number is the one a reader can check on the faceplate at
/// tick 0, and the state behind it is derived rather than declared twice. An
/// outlet loop's memory waits for its first measurement and is derived then, from
/// the same declared number (§23 fork 3).
fn build_controls(
    graph: &mut PlantGraph,
    slate: &Slate,
    defs: &[ControlDef],
    pipes: &[PipeDef],
) -> Result<(), SimError> {
    let mut seen_names: Vec<&str> = Vec::new();
    let mut claimed_actuators: Vec<(Actuator, &str)> = Vec::new();

    for def in defs {
        if seen_names.contains(&def.name.as_str()) {
            return Err(SimError::Scenario(format!(
                "two control loops are called '{}'. A loop's name is what its faceplate \
                 is labelled with, so two of them make a snapshot ambiguous",
                def.name
            )));
        }
        seen_names.push(&def.name);

        let variable = parse_variable(def)?;

        let point = resolve_measurement_point(
            graph,
            &format!("control loop '{}'", def.name),
            &def.measurement,
            pipes,
        )?;
        if let MeasurementPoint::Coil(furnace) = point {
            return Err(SimError::Scenario(format!(
                "control loop '{}' measures the coil of '{}'. A coil is watched by TRIPS \
                 (docs/DESIGN.md §39), not regulated: a loop holding a tube-metal \
                 temperature is a skin-temperature override, which no slice has admitted. \
                 A loop on the furnace's outlet measures `node = \"{}\"`",
                def.name,
                graph.node(furnace).name,
                graph.node(furnace).name
            )));
        }
        // **A loop on a catalyst bed's temperature is admitted on a QUENCH valve
        // only** (M57.4, docs/DESIGN.md §62.11): a valve mixing a cold stream into
        // the bed's feed, in the one layout `quench_layout` owns, and its sign
        // held by the quench check at load and on every tick. A cascade primary
        // on a bed is checked by `cascade_pairing`, against its secondary's
        // valve. A level, pressure or flow on a bed is refused by `measure`.
        let quench = match (point, &def.actuator) {
            (MeasurementPoint::Node(bed), ActuatorDef::Node(actuator_name))
                if variable == MeasuredVariable::Temperature
                    && matches!(graph.node(bed).kind, NodeKind::BedReactor { .. }) =>
            {
                match graph.find_node(actuator_name) {
                    Some(valve) if matches!(graph.node(valve).kind, NodeKind::Valve { .. }) => {
                        Some(quench_layout(graph, bed, valve).map_err(|why| {
                            SimError::Scenario(format!(
                                "control loop '{}' holds catalyst bed '{}' with valve '{}', \
                                 which is not a quench on that bed: {why}. A loop on a bed's \
                                 temperature acts through a quench and nothing else \
                                 (docs/DESIGN.md §62.11)",
                                def.name,
                                graph.node(bed).name,
                                graph.node(valve).name
                            ))
                        })?)
                    }
                    Some(duty)
                        if matches!(
                            graph.node(duty).kind,
                            NodeKind::Furnace { .. } | NodeKind::Cooler { .. }
                        ) =>
                    {
                        return Err(bed_duty_refusal(
                            &def.name,
                            &graph.node(bed).name,
                            &graph.node(duty).name,
                        ))
                    }
                    // Unknown, or any other kind: the pairing table below
                    // refuses it in the words it uses for every temperature loop.
                    _ => None,
                }
            }
            _ => None,
        };
        let point_name = graph.point_name(point).to_owned();

        // The measured node must be able to answer for the variable. Asking the
        // graph rather than matching the kind here is deliberate: `measure` is the
        // single owner of where a measurement comes from, so a kind this loader
        // accepted and that reader then rejected is not a state that can exist.
        // Bound rather than discarded: this is both the load-time check that the
        // node can answer for the variable AND the measurement the loop is born
        // holding — and, for a PI loop, the error its declared `initial_output` is
        // back-calculated against. Reading it twice would let the two drift apart
        // in a way nothing downstream could detect.
        let measurement = graph
            .measure(
                slate,
                &refinery_core::energy::NodeStates::default(),
                None,
                point,
                variable,
            )
            .map_err(|e| {
                SimError::Scenario(format!(
                    "control loop '{}' cannot measure {} on {} '{point_name}': {e}",
                    def.name,
                    def.measurement.variable,
                    match point {
                        MeasurementPoint::Node(_) => "node",
                        MeasurementPoint::Pipe(_) => "pipe",
                        MeasurementPoint::Coil(_) => "coil",
                    }
                ))
            })?;

        let action = match def.action.as_deref() {
            None | Some("direct") => ControlAction::Direct,
            Some("reverse") => ControlAction::Reverse,
            Some(other) => {
                return Err(SimError::Scenario(format!(
                    "control loop '{}' declares unknown action '{other}' (valid: direct, \
                     reverse)",
                    def.name
                )))
            }
        };

        // **What the loop writes: a node, or another loop's setpoint** (M25,
        // docs/DESIGN.md §29 fork 1). A cascade primary's keys are checked here,
        // against its secondary's DECLARATION; the link itself — the depth rule,
        // the pairing, the sign, the range against the secondary's own setpoint
        // check — is checked by `link_cascades` once every loop is built, because
        // a file may declare the secondary after its primary.
        let (actuator, max_duty, setpoint_range) = match &def.actuator {
            ActuatorDef::Loop(link) => {
                let (secondary, range) = cascade_link_keys(def, defs, &link.name)?;
                (Actuator::Loop(secondary), None, Some(range))
            }
            ActuatorDef::Node(actuator_name) => {
                refuse_range_keys_on_node(def)?;
                let actuator = graph.find_node(actuator_name).ok_or_else(|| {
                    SimError::Scenario(format!(
                        "control loop '{}' actuates unknown node '{}'",
                        def.name, def.actuator
                    ))
                })?;

                // **The pairing table, enumerated rather than left to a fall-through**
                // (docs/DESIGN.md §21 fork 3). Which actuators each variable accepts, and
                // for each refused pairing its own reason — and, for the one duty
                // actuator, the loop's declared authority over it. `max_duty_mw` is
                // required on a cooler and refused on a valve, both directions, the
                // `density_kg_per_m3` rule.
                let max_duty = match (variable, &graph.node(actuator).kind) {
                    // Its own reason rather than "not a valve", exactly as
                    // `Command::SetValveOpening` refuses it: a relief valve IS a valve,
                    // and the point is that its opening is not a setpoint at all — it is a
                    // memoryless function of its own inlet pressure, recomputed every
                    // solve (docs/DESIGN.md §3a fork 5). A loop pointed at one would write
                    // a number the next solve overwrites.
                    (_, NodeKind::ReliefValve { .. }) => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' actuates '{}', a relief valve. Its opening is \
                     actuated by its own inlet pressure and is recomputed on every solve, \
                     so a controller writing it would be overwritten before the tick ended",
                            def.name, def.actuator
                        )))
                    }
                    // The relief valve's reason, with the disc's own trigger
                    // (docs/DESIGN.md §33).
                    (_, NodeKind::CheckValve { .. }) => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' actuates '{}', a check valve. Its disc is moved \
                     by the forward drive across it and is recomputed on every solve, so a \
                     controller writing it would be overwritten before the tick ended",
                            def.name, def.actuator
                        )))
                    }
                    (
                        MeasuredVariable::Level
                        | MeasuredVariable::Pressure
                        | MeasuredVariable::Flow,
                        NodeKind::Valve { .. },
                    ) => {
                        if def.max_duty_mw.is_some() {
                            return Err(SimError::Scenario(format!(
                        "control loop '{}' declares `max_duty_mw` on a valve actuator. That key \
                         is a DUTY actuator's range — a cooler's or a furnace's — and a valve's \
                         opening is \
                         already a fraction, so the number would be read by nothing \
                         (docs/DESIGN.md §21 fork 3)",
                        def.name
                    )));
                        }
                        // **One hop, and that is the whole of the sign check** (docs/DESIGN.md
                        // §24 fork 3). `validate_degrees` holds every valve to exactly one
                        // inlet and one outlet edge by declared direction, so a pipe that
                        // touches the valve IS its whole inlet or its whole outlet, with
                        // nothing branching between them — and opening the valve raises the
                        // flow through it. A meter further off, or a bypass valve beside the
                        // pipe, is E12.
                        //
                        // A column draw or a boil-off vent cannot reach here, and no guard
                        // is written for either: a draw ends at a product store and a vent
                        // runs between holdups, so neither is ever a valve's edge, and this
                        // adjacency rule excludes both structurally (the M8.2 precedent: a
                        // refusal nothing can reach is not a refusal).
                        if let MeasurementPoint::Pipe(pipe) = point {
                            let (from, to) = graph.endpoints(pipe);
                            if from != actuator && to != actuator {
                                return Err(SimError::Scenario(format!(
                            "control loop '{}' measures the flow in pipe '{point_name}', which \
                             is not one of valve '{}''s own two pipes. A flow loop's sign is \
                             checked in ONE hop — a valve has exactly one inlet and one outlet, \
                             so opening it raises the flow in either — and a meter further \
                             from its valve, or a valve bypassing the metered pipe (which is \
                             DIRECT acting), is not admitted (docs/DEFERRED.md E12, \
                             docs/DESIGN.md §24 fork 3)",
                            def.name, def.actuator
                        )));
                            }
                        }
                        None
                    }
                    // The two DUTY actuators share one arm: the same range key, the same
                    // load-time range check, the same position map. Which way each acts is
                    // checked below against the declared `action`, not here.
                    (
                        MeasuredVariable::Temperature,
                        NodeKind::Cooler { duty } | NodeKind::Furnace { duty, .. },
                    ) => {
                        let max_mw = require_keyed(
                            def.max_duty_mw,
                            &def.name,
                            "max_duty_mw",
                            "the duty the loop's full output stands for",
                        )?;
                        if !max_mw.is_finite() || max_mw <= 0.0 {
                            return Err(SimError::Scenario(format!(
                                "control loop '{}' declares `max_duty_mw = {max_mw}`; the loop's \
                         authority must be a finite duty above zero, since its output is a \
                         fraction of it",
                                def.name
                            )));
                        }
                        let max = Watt(max_mw * 1e6);
                        // §21 fork 4, at load: a declared duty outside the loop's range is
                        // a position the loop could never have produced, and MANUAL
                        // tracking would report it as a fraction above 1.
                        if duty.value() > max.value() {
                            return Err(SimError::Scenario(format!(
                                "control loop '{}' actuates '{}', whose declared duty {} MW is \
                         above the loop's `max_duty_mw = {max_mw}`. The loop's output is a \
                         fraction of that range, so a starting duty outside it is a position \
                         the loop could never have produced (docs/DESIGN.md §21 fork 4)",
                                def.name,
                                def.actuator,
                                duty.value() / 1e6
                            )));
                        }
                        Some(max)
                    }
                    // A quench valve on a catalyst bed: the one process flow whose
                    // sign is argued (M57.4, docs/DESIGN.md §62.11), by the layout
                    // above and the quench check. Its action is held to direct
                    // below.
                    (MeasuredVariable::Temperature, NodeKind::Valve { .. }) if quench.is_some() => {
                        if def.max_duty_mw.is_some() {
                            return Err(SimError::Scenario(format!(
                                "control loop '{}' declares `max_duty_mw` on a valve actuator. \
                                 That key is a DUTY actuator's range — a cooler's or a \
                                 furnace's — and a valve's opening is already a fraction, so \
                                 the number would be read by nothing (docs/DESIGN.md §21 fork 3)",
                                def.name
                            )));
                        }
                        None
                    }
                    // **Refused with a physical reason and not ruled out**: a coolant
                    // valve is the real-world temperature actuator, but this engine's
                    // cooler is a fixed duty with no coolant side, so a valve could only
                    // move a temperature by changing a PROCESS flow — a different loop
                    // with a sign that has to be argued per plant.
                    (MeasuredVariable::Temperature, NodeKind::Valve { .. }) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' holds a temperature with valve '{}'. This engine has no \
                     coolant stream — a cooler is a duty with no coolant side — so a valve can \
                     move a temperature only by changing a PROCESS flow, whose sign depends \
                     on the plant. Actuate a `cooler` instead (docs/DESIGN.md §21 fork 3)",
                    def.name, def.actuator
                )))
                    }
                    (MeasuredVariable::Level, NodeKind::Cooler { .. }) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' holds a level with cooler '{}'. A cooler moves nothing a \
                     level loop measures: a cut's density is a constant in this engine, so a \
                     tank's level does not depend on its temperature (docs/DESIGN.md §21 fork \
                     3)",
                    def.name, def.actuator
                )))
                    }
                    // A SCOPE refusal, and the message must not claim more: a cooler DOES
                    // move a vessel's pressure (`P = m·R·T/(V·M̄)`), so the reason is that
                    // its effect runs through a temperature, not that it is inert.
                    (MeasuredVariable::Pressure, NodeKind::Cooler { .. }) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' holds a pressure with cooler '{}'. A cooler does move a \
                     vessel's pressure, but only THROUGH its temperature, which makes this a \
                     cascade wearing one loop's name — and a pressure over a temperature is not \
                     an admitted cascade pairing either (docs/DEFERRED.md E18). Refused as a \
                     scope decision, not as physics (docs/DESIGN.md §21 fork 3, §29 fork 5)",
                    def.name, def.actuator
                )))
                    }
                    // A column's pressure loop floods its own condenser's tubes
                    // (M89.1, docs/DESIGN.md §86.1; Kister, *Distillation
                    // Operation*, §17.2.2): its position the share free.
                    (MeasuredVariable::Pressure, NodeKind::Column { .. }) => {
                        if point != MeasurementPoint::Node(actuator) {
                            return Err(SimError::Scenario(format!(
                                "control loop '{}' measures '{point_name}' and moves column \
                                 '{}''s condenser: a column's pressure loop holds the pressure \
                                 of the column whose condenser it floods (docs/DESIGN.md §86.1)",
                                def.name, def.actuator
                            )));
                        }
                        if def.max_duty_mw.is_some() {
                            return Err(SimError::Scenario(format!(
                                "control loop '{}' declares `max_duty_mw` on column '{}''s \
                                 condenser. Its position is the share of its tubes free, \
                                 already a fraction, so the number would be read by nothing \
                                 (docs/DESIGN.md §86.1)",
                                def.name, def.actuator
                            )));
                        }
                        None
                    }
                    (MeasuredVariable::Level | MeasuredVariable::Pressure, _) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' actuates '{}', which is not a valve. A level or pressure \
                     loop writes a valve's opening; pump speed and the rest are deferred with \
                     their own arguments (docs/DESIGN.md §21 fork 3)",
                    def.name, def.actuator
                )))
                    }
                    (MeasuredVariable::Temperature, _) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' actuates '{}', which is not a cooler. A temperature loop \
                     writes a cooler's or a furnace's duty (docs/DESIGN.md §21 fork 3, §22)",
                    def.name, def.actuator
                )))
                    }
                    (
                        MeasuredVariable::Flow,
                        NodeKind::Cooler { .. } | NodeKind::Furnace { .. },
                    ) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' holds a flow with '{}', a cooler or furnace. A duty moves \
                     heat and no mass: this engine's hydraulics do not depend on a unit's duty, \
                     so the loop would have no effect on what it measures. A flow loop writes a \
                     valve's opening (docs/DESIGN.md §24 fork 3)",
                    def.name, def.actuator
                )))
                    }
                    (MeasuredVariable::Flow, NodeKind::Pump { .. }) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' holds a flow with pump '{}'. A pump's `on` is a switch, \
                     not a fraction a controller can position, and pump speed is not modelled. \
                     A flow loop writes a valve's opening (docs/DESIGN.md §24 fork 3)",
                    def.name, def.actuator
                )))
                    }
                    (MeasuredVariable::Flow, _) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' actuates '{}', which is not a valve. A flow loop writes \
                     a valve's opening, on one of that valve's own two pipes (docs/DESIGN.md \
                     §24 fork 3)",
                    def.name, def.actuator
                )))
                    }
                };

                // **The direction of action, declared and checked** (docs/DESIGN.md §22
                // fork 2). Absent means direct — a true statement about every loop
                // written before M18 — except on a furnace, where a default would make the
                // file's most surprising property invisible — and on a flow loop, for the
                // same reason (M20). Checked against the actuator wherever the sign is
                // physics, in both directions. A valve holding the flow in its own pipe
                // is a valve whose sign IS physics: the pairing table above has already
                // checked the one hop (docs/DESIGN.md §24 fork 3). On a level or pressure
                // loop a valve's sign is topology, and since M29 the loader reads it —
                // drain or fill, one hop — and holds the declaration to it both ways
                // (docs/DESIGN.md §32, `check_holdup_valve_action`).
                if let (
                    MeasuredVariable::Level | MeasuredVariable::Pressure,
                    MeasurementPoint::Node(holdup),
                    NodeKind::Valve { .. },
                ) = (variable, point, &graph.node(actuator).kind)
                {
                    check_holdup_valve_action(
                        def,
                        variable,
                        &point_name,
                        valve_side(graph, holdup, actuator),
                        action,
                    )?;
                }
                let flow_loop = variable == MeasuredVariable::Flow;
                let quench_loop = quench.is_some();
                match (&graph.node(actuator).kind, action, def.action.is_some()) {
                    // A quench is DIRECT acting (M57.4, docs/DESIGN.md §62.11): a
                    // hotter bed opens it wider. Declared, never defaulted — the
                    // sign rests on the quench being cold, which the file's reader
                    // should see stated.
                    (NodeKind::Valve { .. }, ControlAction::Direct, false) if quench_loop => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' holds a catalyst bed with quench valve '{}' and \
                             declares no `action`. More of a cold quench LOWERS the bed's \
                             temperature, so this loop is direct acting, and that must be \
                             declared rather than defaulted: add `action = \"direct\"` \
                             (docs/DESIGN.md §62.11)",
                            def.name, def.actuator
                        )))
                    }
                    (NodeKind::Valve { .. }, ControlAction::Reverse, _) if quench_loop => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' declares `action = \"reverse\"` on quench valve \
                             '{}'. A reverse loop's output must RAISE its measurement as it \
                             rises, and more of a cold quench lowers the bed's temperature: \
                             this loop would shut the quench as the bed ran away. Declare \
                             `action = \"direct\"` (docs/DESIGN.md §62.11)",
                            def.name, def.actuator
                        )))
                    }
                    (NodeKind::Valve { .. }, ControlAction::Direct, false) if flow_loop => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' holds the flow through valve '{}' and declares no \
                     `action`. Opening a valve RAISES the flow in its own pipe, so this loop is \
                     reverse acting — the industry's own convention for a flow controller — \
                     and that must be declared rather than defaulted: add `action = \
                     \"reverse\"` (docs/DESIGN.md §24 fork 3)",
                            def.name, def.actuator
                        )))
                    }
                    (NodeKind::Valve { .. }, ControlAction::Direct, true) if flow_loop => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' declares `action = \"direct\"` on valve '{}', which it \
                     holds a flow with. A direct loop's output must LOWER its measurement as it \
                     rises, and opening a valve raises the flow in its own pipe: this loop \
                     would shut the valve the moment the flow ran low. Declare `action = \
                     \"reverse\"` (docs/DESIGN.md §24 fork 3)",
                    def.name, def.actuator
                )))
                    }
                    (NodeKind::Furnace { .. }, ControlAction::Direct, false) => {
                        return Err(SimError::Scenario(format!(
                    "control loop '{}' actuates furnace '{}' and declares no `action`. More \
                     firing RAISES a temperature, so this loop is reverse acting, and that \
                     must be declared rather than defaulted: add `action = \"reverse\"` \
                     (docs/DESIGN.md §22 fork 2)",
                    def.name, def.actuator
                )))
                    }
                    (NodeKind::Furnace { .. }, ControlAction::Direct, true) => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' declares `action = \"direct\"` on furnace '{}'. A \
                     direct loop's output must LOWER its measurement as it rises, and more \
                     firing raises a temperature: this loop would shut the furnace off the \
                     moment the tank ran cold. Declare `action = \"reverse\"` \
                     (docs/DESIGN.md §22 fork 2)",
                            def.name, def.actuator
                        )))
                    }
                    // More tubes free condense more and LOWER the pressure: a
                    // rising pressure frees them, direct acting, as a vent valve
                    // opens (M89.1, docs/DESIGN.md §86.1).
                    (NodeKind::Column { .. }, ControlAction::Reverse, _) => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' declares `action = \"reverse\"` on column '{}''s \
                             condenser. More of its tubes free condense more and lower the \
                             pressure, so a reverse loop would flood the condenser as the \
                             pressure ran away. A column's pressure loop is direct acting \
                             (docs/DESIGN.md §86.1)",
                            def.name, def.actuator
                        )))
                    }
                    (NodeKind::Cooler { .. }, ControlAction::Reverse, _) => {
                        return Err(SimError::Scenario(format!(
                            "control loop '{}' declares `action = \"reverse\"` on cooler '{}'. A \
                     reverse loop's output must RAISE its measurement as it rises, and more \
                     cooling lowers a temperature: this loop would cool hardest when the tank \
                     is already too cold. A cooler loop is direct acting \
                     (docs/DESIGN.md §22 fork 2)",
                            def.name, def.actuator
                        )))
                    }
                    _ => {}
                }
                (Actuator::Node(actuator), max_duty, None)
            }
        };

        if let Some((_, owner)) = claimed_actuators.iter().find(|(id, _)| *id == actuator) {
            // Two primaries on one secondary is the same refusal one level up
            // (docs/DESIGN.md §29 fork 1): two writers of one setpoint.
            return Err(SimError::Scenario(match &def.actuator {
                ActuatorDef::Loop(link) => format!(
                    "cascade primaries '{owner}' and '{}' both write the setpoint of loop \
                     '{}'. Two writers of one setpoint have no defined resolution order, \
                     exactly as two loops on one valve have none (docs/DESIGN.md §29 fork 1)",
                    def.name, link.name
                ),
                ActuatorDef::Node(_) => format!(
                    "control loops '{owner}' and '{}' both actuate '{}'. Two writers of one \
                     opening have no defined resolution order, and declaration order is not \
                     one — split-range, override and feedforward control are real and are \
                     deferred together, with an arbitration (docs/DESIGN.md §10)",
                    def.name, def.actuator
                ),
            }));
        }
        claimed_actuators.push((actuator, &def.name));

        // **The setpoint and the gain are resolved HERE, above the algorithm
        // match, and that placement is load bearing rather than tidy**
        // (docs/DESIGN.md §12 fork 3). Both `"p"` and `"pi"` need a gain, so
        // fetching it inside each arm would put the bar→Pa conversion at two
        // sites — and fork 3's whole defence against the factor of 100 000 is that
        // the setpoint's `× 1e5` and the gain's `÷ 1e5` are written as one pair
        // that a reader sees together. One site, both directions, or the trap is
        // reopened by the next person who adds an algorithm.
        //
        // Which key carries each comes from the variable, and BOTH directions of
        // the mismatch are refused. Until a second variable existed the "belongs
        // to the other variable" direction was not a state the format could reach
        // — `deny_unknown_fields` refused such a key as *unknown*, a different
        // message — so by the project's own rule it is new work here rather than
        // existing coverage, and it is two refusals rather than one because
        // `setpoint_*` and `gain_per_*` are two different mistakes in a file.
        //
        // With four variables every loop has six foreign keys, so the refusal
        // is a table walked in one order rather than a pair written per arm — the
        // same four messages each arm used to write, and no arm able to forget
        // one of the newer variable's keys.
        for (present, key, belongs_to, instead) in [
            (
                def.setpoint_m.is_some(),
                "setpoint_m",
                MeasuredVariable::Level,
                variable.setpoint_key(),
            ),
            (
                def.gain_per_m.is_some(),
                "gain_per_m",
                MeasuredVariable::Level,
                variable.gain_key(),
            ),
            (
                def.setpoint_bar.is_some(),
                "setpoint_bar",
                MeasuredVariable::Pressure,
                variable.setpoint_key(),
            ),
            (
                def.gain_per_bar.is_some(),
                "gain_per_bar",
                MeasuredVariable::Pressure,
                variable.gain_key(),
            ),
            (
                def.setpoint_c.is_some(),
                "setpoint_c",
                MeasuredVariable::Temperature,
                variable.setpoint_key(),
            ),
            (
                def.gain_per_k.is_some(),
                "gain_per_k",
                MeasuredVariable::Temperature,
                variable.gain_key(),
            ),
            (
                def.setpoint_kg_per_s.is_some(),
                "setpoint_kg_per_s",
                MeasuredVariable::Flow,
                variable.setpoint_key(),
            ),
            (
                def.gain_per_kg_per_s.is_some(),
                "gain_per_kg_per_s",
                MeasuredVariable::Flow,
                variable.gain_key(),
            ),
        ] {
            if belongs_to != variable {
                refuse_foreign_key(present, &def.name, key, belongs_to, variable, instead)?;
            }
        }
        let (setpoint, gain) = match variable {
            MeasuredVariable::Level => {
                let setpoint = declared_value(
                    variable,
                    require_keyed(
                        def.setpoint_m,
                        &def.name,
                        variable.setpoint_key(),
                        "the loop's target",
                    )?,
                );
                // Metres in, metres in the arithmetic: nothing to convert, and
                // that is exactly why the pressure arm below needs a comment.
                let gain =
                    require_keyed(def.gain_per_m, &def.name, variable.gain_key(), "the gain")?;
                (setpoint, gain)
            }
            MeasuredVariable::Pressure => {
                // **The pair.** `ControlledValue::magnitude` returns SI, so the
                // error a controller differences is in Pascals and the gain must
                // be per Pascal. The file declares both in bar; these two
                // conversions are the whole of it, and they are adjacent so that
                // converting one without the other is a visible omission rather
                // than an invisible one. Nothing downstream can catch it: the loop
                // stays stable and is merely mistuned by a factor of 1e5.
                let setpoint = declared_value(
                    variable,
                    require_keyed(
                        def.setpoint_bar,
                        &def.name,
                        variable.setpoint_key(),
                        "the loop's target",
                    )?,
                );
                let gain =
                    require_keyed(def.gain_per_bar, &def.name, variable.gain_key(), "the gain")?
                        / 1e5;
                (setpoint, gain)
            }
            // **Not a pair, and that is the trap** (docs/DESIGN.md §21 fork 5).
            // The setpoint is an absolute temperature and takes the °C → K
            // OFFSET; the gain multiplies a temperature DIFFERENCE, and a
            // difference of 1 °C is 1 K, so it takes nothing. The pressure arm's
            // "convert both at one site" copied here would add 273.15 to the gain.
            MeasuredVariable::Temperature => {
                let setpoint = declared_value(
                    variable,
                    require_keyed(
                        def.setpoint_c,
                        &def.name,
                        variable.setpoint_key(),
                        "the loop's target",
                    )?,
                );
                let gain =
                    require_keyed(def.gain_per_k, &def.name, variable.gain_key(), "the gain")?;
                (setpoint, gain)
            }
            // **Nothing to convert on either side, the first variable so**
            // (docs/DESIGN.md §24 fork 4): the file's kg/s is the engine's kg/s,
            // so the trap the pressure pair and the temperature pair each guard
            // against has no expression here.
            MeasuredVariable::Flow => {
                let setpoint = declared_value(
                    variable,
                    require_keyed(
                        def.setpoint_kg_per_s,
                        &def.name,
                        variable.setpoint_key(),
                        "the loop's target",
                    )?,
                );
                let gain = require_keyed(
                    def.gain_per_kg_per_s,
                    &def.name,
                    variable.gain_key(),
                    "the gain",
                )?;
                (setpoint, gain)
            }
        };
        graph
            .check_setpoint(point, setpoint)
            .map_err(|e| SimError::Scenario(format!("control loop '{}': {e}", def.name)))?;
        // A column's pressure loop holds the column's own declared pressure
        // (M89.1, docs/DESIGN.md §86.1): the file's one number for it.
        if let Some(column) = actuator.node() {
            if let NodeKind::Column { pressure, .. } = &graph.node(column).kind {
                if setpoint.magnitude() != pressure.value() {
                    return Err(SimError::Scenario(format!(
                        "control loop '{}' holds column '{}' at {} bar, and the column declares \
                         pressure_bar = {}: the loop's setpoint is the column's pressure, one \
                         number — write the same in both (docs/DESIGN.md §86.1)",
                        def.name,
                        def.actuator,
                        setpoint.magnitude() / 1e5,
                        pressure.value() / 1e5
                    )));
                }
            }
        }

        let mode = match def.mode.as_str() {
            "auto" => ControlMode::Auto,
            "manual" => ControlMode::Manual,
            other => {
                return Err(SimError::Scenario(format!(
                    "control loop '{}' has unknown mode '{other}' (valid: auto, manual)",
                    def.name
                )))
            }
        };

        let algorithm: Box<dyn Controller> = match def.algorithm.as_str() {
            "p" => {
                // Fork 5's refusal, in the direction that was reachable in M8.2.
                // Its mirror — `integral_time_s` ABSENT with `algorithm = "pi"` —
                // is `require_keyed` in the arm below, and became reachable the
                // moment `"pi"` did, exactly as M8.2's comment predicted.
                if def.integral_time_s.is_some() {
                    return Err(SimError::Scenario(format!(
                        "control loop '{}' sets `integral_time_s` on `algorithm = \"p\"`. A \
                         proportional loop has no integral term to tune, and a tuning \
                         constant no algorithm reads is an authoritative-looking number \
                         nothing consumes",
                        def.name
                    )));
                }
                // Its own reason rather than `deny_unknown_fields`' "unknown key",
                // which is what refused this before M8.3 gave the key a meaning.
                // The distinction is the whole of M8.2's correction 2: this is not
                // a bias a proportional loop could use, it is a MEMORY, and a
                // controller with none cannot be given an initial condition for it.
                if def.initial_output.is_some() {
                    return Err(SimError::Scenario(format!(
                        "control loop '{}' sets `initial_output` on `algorithm = \"p\"`. That \
                         key is the loop's MEMORY, from which a PI controller's integral \
                         term is derived (docs/DESIGN.md §10 fork 5), and `u = K·e` has no \
                         memory for it to be the initial condition of. It is deliberately \
                         not a bias: a manual-reset term would turn a P loop's steady-state \
                         offset into a function of how well the bias was chosen",
                        def.name
                    )));
                }
                Box::new(
                    refinery_solvers::ProportionalController::new(gain).map_err(|e| {
                        SimError::Scenario(format!("control loop '{}': {e}", def.name))
                    })?,
                )
            }
            "pi" => {
                let integral_time_s = require_keyed(
                    def.integral_time_s,
                    &def.name,
                    "integral_time_s",
                    "the integral time",
                )?;
                let initial_output = require_keyed(
                    def.initial_output,
                    &def.name,
                    "initial_output",
                    "the loop's initial memory",
                )?;
                // The setpoint and the measurement standing at load are arguments
                // rather than a later call, so a `PiController` whose memory nobody
                // set is not a value that can exist — fork 5's "no silent zero"
                // holds by construction. An outlet loop's measurement is `None`
                // here, and its memory is PENDING on `initial_output` until the
                // first tick measures the outlet (docs/DESIGN.md §23 fork 3). The range check on `initial_output` lives with the
                // controller, beside the range check `Command::SetValveOpening`
                // applies to the same quantity.
                Box::new(
                    refinery_solvers::PiController::new(
                        gain,
                        integral_time_s,
                        initial_output,
                        measurement,
                        setpoint,
                        action,
                    )
                    .map_err(|e| SimError::Scenario(format!("control loop '{}': {e}", def.name)))?,
                )
            }
            other => {
                return Err(SimError::Scenario(format!(
                    "control loop '{}' selects unknown algorithm '{other}' (valid: p, pi). \
                     Derivative action is deferred: a D term differentiates a measurement \
                     that moves by one solve per tick, and needs a filter and a stated \
                     rule for the setpoint kick before it means anything (docs/DESIGN.md \
                     §10)",
                    def.name
                )))
            }
        };

        // Through the one reader the tick pass and the MANUAL→AUTO transfer use
        // (docs/DESIGN.md §21, site 2). This used to be a match with a `_ => 0.0`
        // arm commented "unreachable" — true while a valve was the only actuator,
        // and a silent zero the moment a second kind was admitted.
        //
        // A cascade primary's position is its secondary's setpoint, which may not
        // be built yet; `link_cascades` seeds it once every loop is. NaN until
        // then, never a plausible zero: a seed that was missed would surface.
        let last_output = match actuator {
            Actuator::Node(_) => graph.actuator_position(actuator, max_duty, None)?,
            Actuator::Loop(_) => f64::NAN,
        };

        let on_pump_stop = match &def.on_pump_stop {
            None => None,
            Some(hold) => Some(on_pump_stop(graph, def, actuator, hold)?),
        };

        let last_quench = match &quench {
            None => None,
            Some(check) => Some(cold_at_load(graph, &def.name, check)?),
        };

        graph.add_control(ControlLoop {
            name: def.name.clone(),
            measurement_point: point,
            actuator,
            action,
            max_duty,
            setpoint_range,
            setpoint,
            mode,
            algorithm,
            last_measurement: measurement,
            last_output,
            saturated: None,
            on_pump_stop,
            quench,
            last_quench,
        });
    }
    link_cascades(graph, defs)
}

/// The quench check at load (M57.4, docs/DESIGN.md §62.11): a quench not
/// colder than what it joins would heat its bed on tick 1, so the plant is
/// refused, whatever the loop's mode. Returns the reading the loop is born
/// holding — before any solve, the origin's temperature against the bed's.
fn cold_at_load(
    graph: &PlantGraph,
    loop_name: &str,
    check: &QuenchCheck,
) -> Result<QuenchReading, SimError> {
    let reading = graph.quench_reading(check, None)?;
    if !reading.is_cold() {
        return Err(SimError::Scenario(format!(
            "control loop '{loop_name}' holds catalyst bed '{}' with a quench from '{}' at {:.2} \
             °C, which is not colder than the bed's {:.2} °C at load. More of it would heat the \
             bed, not cool it, from the first tick (docs/DESIGN.md §62.11)",
            graph.node(check.bed).name,
            graph.node(check.origin).name,
            reading.quench_k.value() - 273.15,
            reading.joins_k.value() - 273.15
        )));
    }
    Ok(reading)
}

/// The refusal of a loop on a catalyst bed that writes a duty (M57.4,
/// docs/DESIGN.md §62.11), single and cascade alike.
fn bed_duty_refusal(loop_name: &str, bed: &str, unit: &str) -> SimError {
    SimError::Scenario(format!(
        "control loop '{loop_name}' holds catalyst bed '{bed}' through the duty of '{unit}'. A \
         duty upstream of a bed moves it only through the bed's chemistry and its slow heat \
         capacity, a sign no slice has argued; a loop on a bed acts through a quench valve, and \
         a heater's own outlet is held by a loop on that outlet (docs/DESIGN.md §62.11)"
    ))
}

/// Whether `valve` is a QUENCH on `bed` (M57.4, docs/DESIGN.md §62.11), and if
/// so, the check that holds its sign. **The single owner of "is this a
/// quench"**: a single loop's admission and a cascade's pairing both ask it, so
/// the two cannot disagree about one valve (the `valve_side` precedent, §32).
///
/// By declared pipe direction, a leak split's junction and dormant orifice
/// counting as pipe (`on_bed_line`'s rule):
/// - the valve's outlet line reaches a `junction`, the MIX;
/// - the mix has exactly two inlets, the quench's and the MAIN stream's, and one
///   outlet, whose line reaches `bed` — or, for a HYDROGEN quench (M59.3,
///   §64.12), the bed's hydrogen pass, the cold gas joining the hydrogen that
///   leaves the bed before;
/// - upstream of the valve the line passes only pumps, compressors, check
///   valves, valves, coolers and tees (a junction with ONE inlet: the stream
///   divides there and nothing joins it, as at a compressor's discharge), and
///   starts at a `tank`, a `source`, a gas `vessel` or a mixed loop's
///   `separator` (M92.4e, §89.12): its ORIGIN. A furnace or
///   a heat exchanger could heat the quench; anything else is refused too.
///
/// A quench's phase is not checked here: a liquid line into a hydrogen pass's
/// mix, or a gas one into a bed's, joins a gas part to a liquid one, which
/// `plant_phases` refuses before any loop is built.
///
/// `Err` carries the reason, in words a file's author can act on.
fn quench_layout(graph: &PlantGraph, bed: NodeId, valve: NodeId) -> Result<QuenchCheck, String> {
    let line = |node: NodeId, upstream: bool| -> Vec<EdgeId> {
        graph
            .edge_ids()
            .filter(|&e| !matches!(graph.pipe(e).leak, LeakRole::Orifice { .. }))
            .filter(|&e| {
                let (from, to) = graph.endpoints(e);
                if upstream {
                    to == node
                } else {
                    from == node
                }
            })
            .collect()
    };
    let name = |node: NodeId| graph.node(node).name.as_str();
    // A junction with one pipe in and one out is a leak split: pipe.
    let is_split = |node: NodeId| {
        matches!(graph.node(node).kind, NodeKind::Junction)
            && line(node, true).len() == 1
            && line(node, false).len() == 1
    };
    // Upstream of the valve, a junction with one pipe in is a split or a TEE:
    // the stream divides there and nothing joins it (M59.3).
    let is_tee = |node: NodeId| {
        matches!(graph.node(node).kind, NodeKind::Junction) && line(node, true).len() == 1
    };
    // What the mix's outlet line must reach: the bed, or its hydrogen pass.
    let pass = graph.hydrogen_pass_of(bed).map(|(pass, _)| pass);

    // Downstream from the valve, through splits, to the mix.
    let mut at = valve;
    let (quench_pipe, mix) = loop {
        let &[out] = line(at, false).as_slice() else {
            return Err(format!(
                "'{}' does not have exactly one outlet pipe",
                name(at)
            ));
        };
        let next = graph.endpoints(out).1;
        if is_split(next) {
            at = next;
            continue;
        }
        if !matches!(graph.node(next).kind, NodeKind::Junction) {
            return Err(format!(
                "its outlet line reaches '{}' without joining another stream at a junction; a \
                 quench mixes into the bed's feed at a junction",
                name(next)
            ));
        }
        break (out, next);
    };
    let inlets = line(mix, true);
    let &[first, second] = inlets.as_slice() else {
        return Err(format!(
            "junction '{}' has {} inlet pipes, and a quench's mix has exactly two: the quench \
             and the stream it joins",
            name(mix),
            inlets.len()
        ));
    };
    let main_pipe = if first == quench_pipe { second } else { first };
    let mut at = mix;
    loop {
        let outlets = line(at, false);
        let &[out] = outlets.as_slice() else {
            return Err(format!(
                "junction '{}' has {} outlet pipes, and a quench's mix has exactly one, to the bed",
                name(at),
                outlets.len()
            ));
        };
        let next = graph.endpoints(out).1;
        if next == bed || Some(next) == pass {
            break;
        }
        if !is_split(next) {
            return Err(format!(
                "the outlet line of junction '{}' reaches '{}', not the bed: a quench's mix feeds \
                 the bed it cools, or its hydrogen pass, through nothing but pipe",
                name(mix),
                name(next)
            ));
        }
        at = next;
    }

    // Upstream from the valve to the quench's origin.
    let mut at = valve;
    let mut visited = vec![valve];
    let origin = loop {
        let inlets = line(at, true);
        let &[inlet] = inlets.as_slice() else {
            return Err(format!(
                "'{}' on the quench line has {} inlet pipes, and the line must run back to its \
                 tank, supply, gas vessel or separator with no other stream joining it",
                name(at),
                inlets.len()
            ));
        };
        let prev = graph.endpoints(inlet).0;
        if visited.contains(&prev) {
            return Err(format!(
                "the quench line runs in a ring through '{}' and starts at no tank, supply, \
                 gas vessel or separator",
                name(prev)
            ));
        }
        visited.push(prev);
        match &graph.node(prev).kind {
            NodeKind::Tank(_)
            | NodeKind::Source { .. }
            | NodeKind::Vessel(_)
            | NodeKind::Separator(_) => break prev,
            NodeKind::Pump { .. }
            | NodeKind::Compressor { .. }
            | NodeKind::CheckValve { .. }
            | NodeKind::Valve { .. }
            | NodeKind::Cooler { .. } => {}
            NodeKind::Junction if is_tee(prev) => {}
            NodeKind::Junction => {
                return Err(format!(
                    "the quench line passes junction '{}', where another stream joins it; a \
                     quench's line may divide at a tee but nothing may join it before its mix",
                    name(prev)
                ))
            }
            NodeKind::Furnace { .. } | NodeKind::HeatExchanger => {
                return Err(format!(
                    "the quench line passes '{}', which can heat it; a quench's line may pass \
                     pumps, compressors, check valves, valves, coolers and tees only",
                    name(prev)
                ))
            }
            _ => {
                return Err(format!(
                    "the quench line passes '{}', and may pass pumps, compressors, check valves, \
                     valves, coolers and tees only, back to the tank, supply, gas vessel or \
                     separator it draws from",
                    name(prev)
                ))
            }
        }
        at = prev;
    };
    Ok(QuenchCheck {
        bed,
        quench_pipe,
        main_pipe,
        origin,
    })
}

/// Resolve a loop's `on_pump_stop` (M45.1, docs/DESIGN.md §50), refusing each
/// way it could load and then not do what it says:
///
/// - **a proportional loop**: holding works by re-seeding the loop's memory
///   against the held opening, and `u = K·e` has none — on restart it would
///   jump straight to whatever the error asks, wide open after a long stop,
///   which is the surge the key exists to prevent,
/// - **an actuator that is not a valve**: a cascade primary writes a setpoint
///   (its secondary is the loop to hold), and a cooler or furnace has no pump
///   in its path — a furnace held for its feed pump is a trip's job (M44),
/// - **an output outside `[0, 1]`**, the range `Command::SetValveOpening`
///   refuses from a person,
/// - **a pump name the plant does not declare, or a node that is not a pump.**
///
/// A cascade SECONDARY is refused in `link_cascades`, once the links exist.
fn on_pump_stop(
    graph: &PlantGraph,
    def: &ControlDef,
    actuator: Actuator,
    hold: &OnPumpStopDef,
) -> Result<OnPumpStop, SimError> {
    let name = &def.name;
    if def.algorithm == "p" {
        return Err(SimError::Scenario(format!(
            "control loop '{name}' declares `on_pump_stop` on `algorithm = \"p\"`, which has no \
             memory to hold. A loop holds by re-seeding its memory against the held opening, so \
             the restart resumes from there; `u = K·e` would jump straight to what the error \
             asks — wide open after a long stop, the surge the key exists to prevent \
             (docs/DESIGN.md §50)"
        )));
    }
    match actuator {
        Actuator::Loop(_) => {
            return Err(SimError::Scenario(format!(
                "control loop '{name}' declares `on_pump_stop` and is a cascade primary: it \
                 writes a setpoint, not a valve. Holding a valve for a stopped pump belongs on \
                 the loop that writes the valve (docs/DESIGN.md §50)"
            )))
        }
        Actuator::Node(node) => {
            if !matches!(graph.node(node).kind, NodeKind::Valve { .. }) {
                let kind = match graph.node(node).kind {
                    NodeKind::Cooler { .. } => "cooler",
                    NodeKind::Furnace { .. } => "furnace",
                    _ => "node",
                };
                return Err(SimError::Scenario(format!(
                    "control loop '{name}' declares `on_pump_stop` and actuates {} '{}'. Only a \
                     valve is held for a stopped pump; a furnace starved by its feed pump is cut \
                     by a trip (docs/DESIGN.md §50, §49)",
                    kind,
                    graph.node(node).name
                )));
            }
        }
    }
    if !hold.output.is_finite() || !(0.0..=1.0).contains(&hold.output) {
        return Err(SimError::Scenario(format!(
            "control loop '{name}' holds its valve at `output = {}` for a stopped pump, which is \
             not an opening in [0, 1] (docs/DESIGN.md §50)",
            hold.output
        )));
    }
    let pump = graph.find_node(&hold.pump).ok_or_else(|| {
        SimError::Scenario(format!(
            "control loop '{name}' holds for pump '{}', but the plant names no node '{}'",
            hold.pump, hold.pump
        ))
    })?;
    if !matches!(graph.node(pump).kind, NodeKind::Pump { .. }) {
        return Err(SimError::Scenario(format!(
            "control loop '{name}' holds for '{}', which is not a pump: `on_pump_stop` names the \
             pump whose stop the valve waits out (docs/DESIGN.md §50)",
            hold.pump
        )));
    }
    Ok(OnPumpStop {
        pump,
        output: hold.output,
    })
}

/// Build the plant's trips from `[[trips]]`, after every node exists (M22,
/// docs/DESIGN.md §26).
///
/// Declaration order is `TripId` order and evaluation order. Each refusal below
/// closes a way a file could declare a trip that would load and then protect
/// nothing, or protect the wrong thing:
///
/// - a COOLER's outlet, absent at load and again whenever it stagnates — refused
///   by name (fork 2(c), `docs/DEFERRED.md` E13). A FURNACE's outlet is absent
///   only before the first tick since its coil (M34, §37), and is admitted beside
///   a flow (M35, §39); its COIL (`coil = "…"`) is a state, present from load. The test
///   is the engine's own: `measure` at load, with the empty states and no
///   solution that are the truth there, must return a value — **except a
///   declared pipe's flow** (M33, docs/DESIGN.md §36), which is absent before
///   the first solve and nowhere else, so the trip skips tick 1's pass and
///   compares from tick 2. A kind `measure` cannot answer for at all is refused
///   with `measure`'s own reason, as a loop is. A flow trip may watch ANY
///   declared pipe: the loops' "one of its valve's own two pipes" rule (§24,
///   `docs/DEFERRED.md` E12) is about a loop's sign, and a trip actuates
///   nothing through the pipe it watches,
/// - a missing or unknown `direction`, and a limit key belonging to another
///   variable, or none for this one,
/// - a limit outside its physical range: a level in `[0, height]`, a pressure
///   above zero, a temperature above absolute zero. **Its own range check, not
///   `PlantGraph::check_setpoint`** (fork 6), whose ranges were argued for
///   regulators and whose messages say "setpoint",
/// - an empty `actions` list; an action naming more than one, or none, of
///   `pump`, `valve` and `furnace`; equipment that does not exist, or is not the
///   kind its key says; a relief valve (its opening is its own inlet
///   pressure's); a cooler (`docs/DEFERRED.md` E14: cutting it is the hazard);
///   a valve with no `position` or one outside `[0, 1]`, and a `position` on a
///   pump or a furnace (M32, docs/DESIGN.md §35),
/// - two trips — or one trip twice — giving one valve DIFFERENT safe positions,
///   which would make "the" safe state of that valve two numbers,
/// - a duplicate trip name.
///
/// **A trip and a control loop on one valve are admitted** (fork 5): the trip
/// wins, by forcing the loop to MANUAL when it fires. `docs/DEFERRED.md` E4's
/// refusal is of two REGULATING writers, and a trip is not one.
fn build_trips(
    graph: &mut PlantGraph,
    slate: &Slate,
    defs: &[TripDef],
    pipes: &[PipeDef],
) -> Result<(), SimError> {
    let mut seen_names: Vec<&str> = Vec::new();
    // (valve, safe position, trip name) across every trip, for the conflict
    // refusal.
    let mut valve_positions: Vec<(NodeId, f64, &str)> = Vec::new();

    for def in defs {
        let owner = format!("trip '{}'", def.name);
        if seen_names.contains(&def.name.as_str()) {
            return Err(SimError::Scenario(format!(
                "two trips are called '{}'. A trip's name is what a snapshot labels it with, \
                 so two of them make it ambiguous",
                def.name
            )));
        }
        seen_names.push(&def.name);

        let variable = match def.measurement.variable.as_str() {
            "level" => MeasuredVariable::Level,
            "pressure" => MeasuredVariable::Pressure,
            "temperature" => MeasuredVariable::Temperature,
            "flow" => MeasuredVariable::Flow,
            other => {
                return Err(SimError::Scenario(format!(
                    "{owner} measures unknown variable '{other}' (valid: level, pressure, \
                     temperature, flow)"
                )))
            }
        };

        let point = resolve_measurement_point(graph, &owner, &def.measurement, pipes)?;
        let point_name = graph.point_name(point).to_owned();
        // The admission test is the engine's own reader, called with what is
        // true at load. `Err` is a point that cannot answer for the variable at
        // all, in `measure`'s own words; `Ok(None)` is a quantity that exists
        // only once the plant has run. For a pipe's flow that absence ends with
        // the first solve, and the trip pass skips exactly that one pass (§36
        // fork 1). A FURNACE's outlet is the same since its coil (§37): absent
        // only before the first tick, admitted since M35 (§39). For a COOLER's
        // outlet it does not end there: a stagnant cooler's outlet is absent
        // mid-run, which is exactly when a safety function would need it, so it
        // stays refused (E13). A furnace's COIL is a state and never absent.
        let measured = graph
            .measure(
                slate,
                &refinery_core::energy::NodeStates::default(),
                None,
                point,
                variable,
            )
            .map_err(|e| {
                SimError::Scenario(format!(
                    "{owner} cannot measure {} on '{point_name}': {e}",
                    variable.noun()
                ))
            })?;
        // A furnace's OUTLET is admitted beside a flow (M35, docs/DESIGN.md §39):
        // absent before the first tick and on no tick after, since its coil (§37)
        // makes a stagnant furnace read its metal. The trip pass skips tick 1's
        // compare for both, by the same rule (§36 fork 1).
        let furnace_outlet = matches!(
            point,
            MeasurementPoint::Node(n) if matches!(graph.node(n).kind, NodeKind::Furnace { .. })
        ) && variable == MeasuredVariable::Temperature;
        if measured.is_none() && !matches!(point, MeasurementPoint::Pipe(_)) && !furnace_outlet {
            return Err(SimError::Scenario(format!(
                "{owner} watches the {} of '{point_name}', which does not exist before \
                     the first tick, and not while the unit is stagnant either: a cooler's \
                     outlet is resolved by the tick, from its inflow. For a safety function \
                     a missing measurement is not something to hold still on \
                     (docs/DESIGN.md §26 fork 2), and this one goes missing exactly when the \
                     flow stops, so an outlet trip is deferred until it has a stated rule for \
                     that (docs/DEFERRED.md E13). Watch the holdup the stream runs into, or \
                     the flow through the unit, instead",
                variable.noun()
            )));
        }

        let direction = match def.direction.as_deref() {
            Some("high") => TripDirection::High,
            Some("low") => TripDirection::Low,
            Some(other) => {
                return Err(SimError::Scenario(format!(
                    "{owner} declares unknown direction '{other}' (valid: high, low)"
                )))
            }
            None => {
                return Err(SimError::Scenario(format!(
                    "{owner} declares no `direction`. \"high\" fires at or above the limit and \
                     \"low\" at or below it; an overfill trip and a low-level trip on one tank \
                     differ only in this word, so it has no default"
                )))
            }
        };

        // The limit: one key per variable, the loops' setpoint keys with
        // `limit_` in place of `setpoint_`, and converted by `declared_value`,
        // the same code that converts a setpoint (fork 6).
        let limit_key = |v: MeasuredVariable| match v {
            MeasuredVariable::Level => "limit_m",
            MeasuredVariable::Pressure => "limit_bar",
            MeasuredVariable::Temperature => "limit_c",
            MeasuredVariable::Flow => "limit_kg_per_s",
        };
        for (present, belongs_to) in [
            (def.limit_m.is_some(), MeasuredVariable::Level),
            (def.limit_bar.is_some(), MeasuredVariable::Pressure),
            (def.limit_c.is_some(), MeasuredVariable::Temperature),
            (def.limit_kg_per_s.is_some(), MeasuredVariable::Flow),
        ] {
            if present && belongs_to != variable {
                return Err(SimError::Scenario(format!(
                    "{owner} watches a {} and declares `{}`, which is a {} trip's limit. A \
                     limit carries its variable's unit in its key; write `{}` instead",
                    variable.noun(),
                    limit_key(belongs_to),
                    belongs_to.noun(),
                    limit_key(variable)
                )));
            }
        }
        let declared = match variable {
            MeasuredVariable::Level => def.limit_m,
            MeasuredVariable::Pressure => def.limit_bar,
            MeasuredVariable::Temperature => def.limit_c,
            MeasuredVariable::Flow => def.limit_kg_per_s,
        }
        .ok_or_else(|| {
            SimError::Scenario(format!(
                "{owner} watches a {} and declares no `{}`. A trip's limit has no default",
                variable.noun(),
                limit_key(variable)
            ))
        })?;
        let limit = declared_value(variable, declared);
        check_trip_limit(graph, &owner, point, limit)?;
        let reset = build_trip_reset(graph, &owner, def, point, variable, direction, limit)?;

        if def.actions.is_empty() {
            return Err(SimError::Scenario(format!(
                "{owner} declares no `actions`. A trip that fires and moves nothing protects \
                 nothing; name at least one `{{ pump = \"…\" }}`, \
                 `{{ valve = \"…\", position = … }}` or `{{ furnace = \"…\" }}`"
            )));
        }
        let mut actions = Vec::with_capacity(def.actions.len());
        for action in &def.actions {
            let named: Vec<(&str, &String)> = [
                ("pump", &action.pump),
                ("valve", &action.valve),
                ("furnace", &action.furnace),
            ]
            .into_iter()
            .filter_map(|(key, name)| name.as_ref().map(|name| (key, name)))
            .collect();
            let (key, name) = match named.as_slice() {
                [one] => *one,
                [] => {
                    return Err(SimError::Scenario(format!(
                        "{owner} has an action naming none of a `pump`, a `valve` or a \
                         `furnace`"
                    )))
                }
                _ => {
                    return Err(SimError::Scenario(format!(
                        "{owner} has an action naming more than one of a `pump`, a `valve` and \
                         a `furnace`. Each action names ONE piece of equipment; list them as \
                         separate actions"
                    )))
                }
            };
            let node = graph.find_node(name).ok_or_else(|| {
                SimError::Scenario(format!("{owner} acts on unknown node '{name}'"))
            })?;
            let built = match (key, &graph.node(node).kind) {
                // Its own reason, as `Command::SetValveOpening` refuses it: a
                // relief valve's opening is a function of its own inlet pressure,
                // recomputed every solve, so a trip could not hold it anywhere.
                (_, NodeKind::ReliefValve { .. }) => {
                    return Err(SimError::Scenario(format!(
                        "{owner} acts on '{name}', a relief valve. Its opening is actuated by \
                         its own inlet pressure and recomputed on every solve, so a trip could \
                         not hold it in a safe state"
                    )))
                }
                (_, NodeKind::CheckValve { .. }) => {
                    return Err(SimError::Scenario(format!(
                        "{owner} acts on '{name}', a check valve. Its disc is moved by the \
                         forward drive across it and recomputed on every solve, so a trip \
                         could not hold it in a safe state"
                    )))
                }
                // Its own reason (M32, docs/DESIGN.md §35 fork 1): a cooler has
                // no safe state a trip could write. Cutting it is LOSING cooling,
                // the failure a trip is meant to answer, and running it flat out is
                // a regulator's job done at the wrong layer.
                (_, NodeKind::Cooler { .. }) => {
                    return Err(SimError::Scenario(format!(
                        "{owner} acts on '{name}', a cooler. A cooler has no safe state a trip \
                         could write: cutting its duty is losing cooling, which is the hazard \
                         rather than the protection. A cooler trip is deferred with its own \
                         trigger (docs/DEFERRED.md E14)"
                    )))
                }
                ("furnace", NodeKind::Furnace { .. }) => {
                    if action.position.is_some() {
                        return Err(SimError::Scenario(format!(
                            "{owner} gives furnace '{name}' a `position`. A furnace's safe state \
                             is its fuel cut, zero duty, and it has no position to hold"
                        )));
                    }
                    TripAction::CutFurnace { furnace: node }
                }
                ("pump", NodeKind::Pump { .. }) => {
                    if action.position.is_some() {
                        return Err(SimError::Scenario(format!(
                            "{owner} gives pump '{name}' a `position`. A pump's safe state is \
                             stopped, and it has no position to hold"
                        )));
                    }
                    TripAction::StopPump { pump: node }
                }
                ("valve", NodeKind::Valve { .. }) => {
                    let position = action.position.ok_or_else(|| {
                        SimError::Scenario(format!(
                            "{owner} names valve '{name}' with no `position`. Most trips shut a \
                             valve, but a vent or dump valve trips OPEN, so the file says which; \
                             there is no default"
                        ))
                    })?;
                    if !position.is_finite() || !(0.0..=1.0).contains(&position) {
                        return Err(SimError::Scenario(format!(
                            "{owner} gives valve '{name}' `position = {position}`, outside \
                             [0, 1]: a valve's opening is a fraction"
                        )));
                    }
                    // The bed's trap (M57.3, docs/DESIGN.md §62.10): a bed at zero
                    // flow holds its temperature exactly, so a bed trip that shuts
                    // the bed's only flow could never be reset. Lifted for a bed
                    // with a hydrogen pass (M59.4, §64.7, ledger D10): with its oil
                    // stopped, the hydrogen still sweeps it toward the gas's own
                    // temperature — unless this same trip shuts the pass's line too.
                    if let MeasurementPoint::Node(bed) = point {
                        let on_line = matches!(graph.node(bed).kind, NodeKind::BedReactor { .. })
                            && position == 0.0
                            && on_bed_line(graph, bed, node);
                        let swept = graph
                            .hydrogen_pass_of(bed)
                            .map(|(pass, _)| (pass, shut_on_line(graph, &def.actions, pass)));
                        if let (true, Some((pass, Some(shut)))) = (on_line, swept) {
                            return Err(SimError::Scenario(format!(
                                "{owner} watches catalyst bed '{point_name}' and shuts valve \
                                 '{name}' on the bed's own line, and also shuts valve '{shut}' \
                                 on the line of its hydrogen pass '{}'. A bed with a hydrogen \
                                 pass may have its oil stopped by a trip, because the hydrogen \
                                 still carries its heat away (docs/DESIGN.md §64.7) — but not \
                                 when the same trip stops the hydrogen too: the bed would hold \
                                 its temperature exactly and refuse every reset (§62.10). Leave \
                                 one of the two flowing",
                                graph.node(pass).name
                            )));
                        }
                        if on_line && swept.is_none() {
                            return Err(SimError::Scenario(format!(
                                "{owner} watches catalyst bed '{point_name}' and shuts valve \
                                 '{name}', which is on the bed's own line: all the oil through \
                                 the bed passes it. A bed with no flow holds its temperature \
                                 exactly — no fresh oil, so no reaction heat, and no wall to \
                                 lose heat through (docs/DESIGN.md §62.7) — so the trip would \
                                 hold the bed at the reading that fired it, at or past its \
                                 limit, and refuse every reset for as long as anyone waits \
                                 (§62.10). Cut the heat ahead of the bed and leave the oil \
                                 flowing to carry it away, or close the valve only partway; a \
                                 quench or dump valve on a branch of the line is admitted, and \
                                 so is this trip on a bed with a hydrogen pass (§64.7)"
                            )));
                        }
                    }
                    if let Some((_, other, other_trip)) = valve_positions
                        .iter()
                        .find(|(v, p, _)| *v == node && *p != position)
                    {
                        return Err(SimError::Scenario(format!(
                            "{owner} puts valve '{name}' at {position}, and trip '{other_trip}' \
                             puts it at {other}. Two latched trips on one valve must demand the \
                             same safe state, or the valve has no single one"
                        )));
                    }
                    valve_positions.push((node, position, &def.name));
                    TripAction::SetValve {
                        valve: node,
                        position,
                    }
                }
                (key, _) => {
                    return Err(SimError::Scenario(format!(
                        "{owner} names '{name}' under `{key}`, and it is not a {key}. An action \
                         names its equipment under the key for its kind: `pump` for a pump, \
                         `valve` for a valve, `furnace` for a furnace"
                    )))
                }
            };
            actions.push(built);
        }

        graph.add_trip(Trip {
            name: def.name.clone(),
            measurement_point: point,
            direction,
            limit,
            actions,
            reset,
            // Names may point forward, so resolved below, once every trip is in.
            restart_permissives: Vec::new(),
            state: TripState::Armed,
            // No trip pass has run: absent until tick 1 (fork 8).
            last_measurement: None,
        });
    }
    build_restart_permissives(graph, defs)
}

/// The first valve among a trip's `actions` that it shuts fully on `pass`'s own
/// line (`on_bed_line`, walked from the hydrogen pass), by name — `None` if it
/// shuts none (M59.4, docs/DESIGN.md §64.7). A name that is no valve is skipped
/// here: the action loop refuses it in its own words.
fn shut_on_line<'a>(
    graph: &PlantGraph,
    actions: &'a [TripActionDef],
    pass: NodeId,
) -> Option<&'a str> {
    actions.iter().find_map(|action| {
        let name = action.valve.as_ref()?;
        let valve = graph.find_node(name)?;
        let shut = matches!(graph.node(valve).kind, NodeKind::Valve { .. })
            && action.position == Some(0.0)
            && on_bed_line(graph, pass, valve);
        shut.then_some(name.as_str())
    })
}

/// Whether `valve` is on `bed`'s own single line: every drop of the bed's flow
/// passes it, so shutting it stops the bed (M57.3, docs/DESIGN.md §62.10).
///
/// Walks out of the bed both ways by declared pipe direction, stepping through
/// each node the line passes straight through — one pipe in, one pipe out — so a
/// pump, a furnace, one side of a heat exchanger or another bed on the way does
/// not end it. A leak split's
/// dormant orifice is not a branch: every furnace's outlet carries one (M37,
/// §42), and counting it would hide the feed valve ahead of a preheater. The
/// walk stops at a branch (a quench or dump line joins or leaves there, and the
/// bed keeps a flow past a shut valve beyond it), at a source or sink, and at a
/// holdup: a tank between the valve and the bed keeps feeding the bed until it
/// drains, which is a different story from the trap.
fn on_bed_line(graph: &PlantGraph, bed: NodeId, valve: NodeId) -> bool {
    let line_neighbours = |node: NodeId, upstream: bool| -> Vec<NodeId> {
        graph
            .edge_ids()
            .filter(|&e| !matches!(graph.pipe(e).leak, LeakRole::Orifice { .. }))
            .filter_map(|e| match graph.endpoints(e) {
                (from, to) if upstream && to == node => Some(from),
                (from, to) if !upstream && from == node => Some(to),
                _ => None,
            })
            .collect()
    };
    [true, false].into_iter().any(|upstream| {
        let mut at = bed;
        let mut visited = vec![bed];
        loop {
            let (inlets, outlets) = (line_neighbours(at, true), line_neighbours(at, false));
            let (&[before], &[after]) = (inlets.as_slice(), outlets.as_slice()) else {
                return false;
            };
            let step = if upstream { before } else { after };
            if step == valve {
                return true;
            }
            if visited.contains(&step)
                || matches!(
                    graph.node(step).kind,
                    NodeKind::Tank(_) | NodeKind::Vessel(_) | NodeKind::Column { .. }
                )
            {
                return false;
            }
            visited.push(step);
            at = step;
        }
    })
}

/// Resolve each trip's `restart_permissives` to trip ids (M44,
/// docs/DESIGN.md §49), after every trip is built so a name may point forward.
///
/// Refuses the list on a trip whose reset restarts nothing (it would be names
/// nothing reads); a name that is no trip, the trip itself, or twice; and a
/// trip that acts on any of this trip's equipment — every restart already asks
/// that one (`RestartBar::TripAboutToFire`), so naming it says nothing.
fn build_restart_permissives(graph: &mut PlantGraph, defs: &[TripDef]) -> Result<(), SimError> {
    for (index, def) in defs.iter().enumerate() {
        if def.restart_permissives.is_empty() {
            continue;
        }
        let owner = format!("trip '{}'", def.name);
        let this = &graph.trips()[index];
        if !this.reset.restarts() {
            return Err(SimError::Scenario(format!(
                "{owner} declares `restart_permissives` and its reset restarts nothing \
                 (`reset = \"manual\"`, the default). A permissive gates a restart; write \
                 `reset = \"manual_restart\"` or `\"auto\"`, or drop the key"
            )));
        }
        let mut resolved: Vec<TripId> = Vec::with_capacity(def.restart_permissives.len());
        for name in &def.restart_permissives {
            let Some(found) = graph.trips().iter().position(|t| &t.name == name) else {
                return Err(SimError::Scenario(format!(
                    "{owner} names '{name}' in `restart_permissives`, and no trip on this plant \
                     is called that"
                )));
            };
            let id = TripId(found as u32);
            if found == index {
                return Err(SimError::Scenario(format!(
                    "{owner} names itself in `restart_permissives`. Its own reading is what its \
                     reset is tested against already"
                )));
            }
            if resolved.contains(&id) {
                return Err(SimError::Scenario(format!(
                    "{owner} names '{name}' twice in `restart_permissives`"
                )));
            }
            let other = &graph.trips()[found];
            if let Some(shared) = this
                .actions
                .iter()
                .map(|a| a.equipment())
                .find(|&node| other.acts_on(node))
            {
                return Err(SimError::Scenario(format!(
                    "{owner} names '{name}' in `restart_permissives`, and both act on '{}'. A \
                     restart of that equipment already waits for every trip on it to be clear \
                     (docs/DESIGN.md §49), so the name adds nothing; a permissive is a trip on \
                     OTHER equipment",
                    graph.node(shared).name
                )));
            }
            resolved.push(id);
        }
        graph.trips_mut()[index].restart_permissives = resolved;
    }
    Ok(())
}

/// A trip's reset mode and, for `auto`, its reset point (M40,
/// docs/DESIGN.md §45).
///
/// Refuses an unknown mode; a `reset_limit_*` key on any mode but `auto` (it
/// would be a number nothing reads); on `auto`, a missing reset point, one under
/// another variable's key, one outside the limit's physical range, and one AT or
/// beyond the limit — a trip re-armed at its own limit would cut and restart on
/// alternate ticks, so the deadband has no default and no zero.
fn build_trip_reset(
    graph: &PlantGraph,
    owner: &str,
    def: &TripDef,
    point: MeasurementPoint,
    variable: MeasuredVariable,
    direction: TripDirection,
    limit: ControlledValue,
) -> Result<TripReset, SimError> {
    let reset_key = |v: MeasuredVariable| match v {
        MeasuredVariable::Level => "reset_limit_m",
        MeasuredVariable::Pressure => "reset_limit_bar",
        MeasuredVariable::Temperature => "reset_limit_c",
        MeasuredVariable::Flow => "reset_limit_kg_per_s",
    };
    let given: Vec<(MeasuredVariable, f64)> = [
        (MeasuredVariable::Level, def.reset_limit_m),
        (MeasuredVariable::Pressure, def.reset_limit_bar),
        (MeasuredVariable::Temperature, def.reset_limit_c),
        (MeasuredVariable::Flow, def.reset_limit_kg_per_s),
    ]
    .into_iter()
    .filter_map(|(v, value)| value.map(|value| (v, value)))
    .collect();
    let mode = def.reset.as_deref().unwrap_or("manual");
    match mode {
        "manual" | "manual_restart" => {
            if let Some((v, _)) = given.first() {
                return Err(SimError::Scenario(format!(
                    "{owner} declares `{}` with `reset = \"{mode}\"`. A reset point is read only \
                     by a trip that resets itself; write `reset = \"auto\"` or drop the key",
                    reset_key(*v)
                )));
            }
            Ok(if mode == "manual" {
                TripReset::Manual
            } else {
                TripReset::ManualRestart
            })
        }
        "auto" => {
            if let Some((v, _)) = given.iter().find(|(v, _)| *v != variable) {
                return Err(SimError::Scenario(format!(
                    "{owner} watches a {} and declares `{}`, which is a {} trip's reset point. \
                     Write `{}` instead",
                    variable.noun(),
                    reset_key(*v),
                    v.noun(),
                    reset_key(variable)
                )));
            }
            let declared = given.first().map(|(_, value)| *value).ok_or_else(|| {
                SimError::Scenario(format!(
                    "{owner} resets itself (`reset = \"auto\"`) and declares no `{}`. The \
                     reset point is the reading it re-arms past, strictly on the safe side of \
                     its limit; it has no default, because a trip re-armed at its own limit \
                     would cut and restart on alternate ticks",
                    reset_key(variable)
                ))
            })?;
            let reset_at = declared_value(variable, declared);
            check_trip_limit(graph, owner, point, reset_at)?;
            // Strictly on the safe side: the reset point must itself NOT be in
            // the trip's condition, by the comparison that fires it.
            if direction.reached(reset_at, limit)? {
                return Err(SimError::Scenario(format!(
                    "{owner} resets itself at {declared} (`{}`), which is not on the safe side \
                     of its limit: a {} trip's reset point must be strictly {} its limit, or \
                     the trip would re-arm inside its own condition and cut and restart on \
                     alternate ticks",
                    reset_key(variable),
                    match direction {
                        TripDirection::High => "high",
                        TripDirection::Low => "low",
                    },
                    match direction {
                        TripDirection::High => "below",
                        TripDirection::Low => "above",
                    }
                )));
            }
            Ok(TripReset::Auto { reset_at })
        }
        other => Err(SimError::Scenario(format!(
            "{owner} declares unknown reset '{other}' (valid: manual, manual_restart, auto)"
        ))),
    }
}

/// A trip limit's physical range (docs/DESIGN.md §26 fork 6).
///
/// Only the physical bounds: a level in `[0, height]`, a pressure above zero,
/// a temperature above absolute zero, a flow any finite number (M33), each
/// finite. A limit AT a bound is legal — a high level trip at the brim is a real
/// design — and a limit that fires at load is legal too: the plant trips on
/// tick 1 rather than running a tick in a condition its own file calls unsafe.
///
/// **A flow's limit has no sign bound** (docs/DESIGN.md §36 fork 2). The flow is
/// signed by the pipe's declared direction and measured as solved, never
/// clipped (§24, E11), so a low trip at or below zero is a reverse-flow trip and
/// a real design.
fn check_trip_limit(
    graph: &PlantGraph,
    owner: &str,
    point: MeasurementPoint,
    limit: ControlledValue,
) -> Result<(), SimError> {
    let node = match (point, limit) {
        // A coil's limit is a temperature (`measure` refused anything else) and
        // takes the node arm's absolute-zero bound below.
        (MeasurementPoint::Node(node) | MeasurementPoint::Coil(node), _) => node,
        (MeasurementPoint::Pipe(pipe), ControlledValue::Flow { kg_per_s }) => {
            if !kg_per_s.value().is_finite() {
                return Err(SimError::Scenario(format!(
                    "{owner} has a trip limit of {} kg/s on pipe '{}', which is not a number \
                     a flow can be compared with",
                    kg_per_s.value(),
                    graph.pipe(pipe).name
                )));
            }
            return Ok(());
        }
        // `measure` admits only a flow on a pipe, and refused this pairing
        // before the limit was built.
        (MeasurementPoint::Pipe(pipe), other) => {
            return Err(SimError::Scenario(format!(
                "{owner} has a {:?} trip limit on pipe '{}', which carries only a flow",
                other.variable(),
                graph.pipe(pipe).name
            )))
        }
    };
    let name = &graph.node(node).name;
    let (value, ok, range) = match (limit, &graph.node(node).kind) {
        (ControlledValue::Level { m }, NodeKind::Tank(t)) => (
            m.value(),
            m.value() >= 0.0 && m.value() <= t.height.value(),
            format!("[0, {}] m, the tank's height", t.height.value()),
        ),
        (ControlledValue::Level { m }, NodeKind::Separator(s)) => {
            let full = SEPARATOR_FULL_SHARE * s.height.value();
            (
                m.value(),
                m.value() > 0.0 && m.value() < full,
                format!("(0, {full}) m, from empty of liquid to full"),
            )
        }
        (ControlledValue::Pressure { pa }, _) => {
            (pa.value(), pa.value() > 0.0, "above 0 Pa".to_string())
        }
        (ControlledValue::Temperature { k }, _) => {
            (k.value(), k.value() > 0.0, "above 0 K".to_string())
        }
        // `measure` admitted the pairing, so a level limit is on a tank.
        (other, _) => {
            return Err(SimError::Scenario(format!(
                "{owner} has a {:?} trip limit on '{name}', which cannot carry one",
                other.variable()
            )))
        }
    };
    if !value.is_finite() || !ok {
        return Err(SimError::Scenario(format!(
            "{owner} has a trip limit of {value} (in SI) on '{name}', outside its range {range}"
        )));
    }
    Ok(())
}

/// Where a `[[controls]]` entry measures: a node by name, or a pipe by name among
/// the file's DECLARED `[[pipes]]` (M20, docs/DESIGN.md §24 fork 1).
///
/// `owner` is how a refusal names the entry — `control loop 'x'` or, since M22,
/// `trip 'x'` — so a `[[trips]]` measurement is resolved by the same rules and
/// refused in the same words (docs/DESIGN.md §26 fork 2).
///
/// Which point may carry which variable is not decided here — `PlantGraph::measure`
/// owns that, and refuses a flow asked of a node or a level asked of a pipe with a
/// message naming the other key. What is decided here is only what the NAME
/// refers to:
///
/// - **Exactly one of `node` and `pipe`.** Both, or neither, is refused.
/// - **A pipe is looked up among the declared pipes, not the graph's edges.** The
///   graph also holds edges the loader made — a leak split's `__downstream` half and
///   `__leak` orifice, every boil-off vent — and a file naming one would be metering
///   a pipe it never wrote. Pipe names are not otherwise required to be unique, so a
///   name declared twice is refused as an ambiguous meter rather than resolved to
///   whichever came first.
/// - **A pipe that declares `leak_to` is refused, with its own reason, before any
///   adjacency check** (§24 fork 5): the split gives the declared name to the
///   UPSTREAM half, which ends at the leak junction and not at the valve, and once
///   punctured the two halves carry different flows. The message names the leak
///   rather than "not on the valve". Since `Command::PuncturePipe` acts only on a
///   pipe the loader split, a pipe that passes here can never be punctured mid-run.
/// - The graph edge is then found by name AND declared endpoints AND an ordinary
///   leak role, so a loader-made edge that happened to share the name could not be
///   picked up in its place.
fn resolve_measurement_point(
    graph: &PlantGraph,
    owner: &str,
    measurement: &MeasurementDef,
    pipes: &[PipeDef],
) -> Result<MeasurementPoint, SimError> {
    if let Some(furnace) = &measurement.coil {
        let others: Vec<&str> = [
            measurement.node.as_ref().map(|_| "node"),
            measurement.pipe.as_ref().map(|_| "pipe"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !others.is_empty() {
            return Err(SimError::Scenario(format!(
                "{owner} names `coil = \"{furnace}\"` and `{}` in `measurement`. A \
                 measurement is taken at ONE point: a node, a pipe, or a furnace's coil \
                 (docs/DESIGN.md §24 fork 1, §39)",
                others.join("` and `")
            )));
        }
        return graph
            .find_node(furnace)
            .map(MeasurementPoint::Coil)
            .ok_or_else(|| {
                SimError::Scenario(format!(
                    "{owner} measures the coil of unknown node '{furnace}'"
                ))
            });
    }
    match (&measurement.node, &measurement.pipe) {
        (Some(node), Some(pipe)) => Err(SimError::Scenario(format!(
            "{owner} names both `node = \"{node}\"` and `pipe = \"{pipe}\"` in \
             `measurement`. A loop measures at ONE point: a node for a level, pressure or \
             temperature, a pipe for a flow (docs/DESIGN.md §24 fork 1)"
        ))),
        (None, None) => Err(SimError::Scenario(format!(
            "{owner} names neither `node` nor `pipe` in `measurement`. A level, \
             pressure or temperature is measured at a `node`, a flow on a `pipe`, and a \
             trip may watch a furnace's `coil` (docs/DESIGN.md §24 fork 1, §39)"
        ))),
        (Some(node), None) => graph
            .find_node(node)
            .map(MeasurementPoint::Node)
            .ok_or_else(|| SimError::Scenario(format!("{owner} measures unknown node '{node}'"))),
        (None, Some(name)) => {
            let declared: Vec<&PipeDef> = pipes.iter().filter(|p| p.name == *name).collect();
            let pipe = match declared.as_slice() {
                [] => {
                    return Err(SimError::Scenario(format!(
                        "{owner} measures pipe '{name}', which this file does not \
                         declare. A flow is metered only on a pipe the file wrote in `[[pipes]]`: the \
                         loader also makes edges of its own — a leak split's `__downstream` \
                         half and `__leak` orifice, and every boil-off vent — and those are \
                         not meters (docs/DESIGN.md §24 fork 1)"
                    )))
                }
                [one] => *one,
                _ => {
                    return Err(SimError::Scenario(format!(
                        "{owner} measures pipe '{name}', and this file declares {} \
                         pipes by that name, so the meter is ambiguous. Rename one",
                        declared.len()
                    )))
                }
            };
            if let Some(atmosphere) = &pipe.leak_to {
                return Err(SimError::Scenario(format!(
                    "{owner} measures pipe '{name}', which declares `leak_to = \
                     \"{atmosphere}\"`. The loader splits a leaking pipe at a junction and gives \
                     the declared name to the UPSTREAM half, which ends at the leak point — \
                     and once punctured the two halves carry different flows, so the name \
                     no longer names one flow. A flow is metered on a pipe with no leak path \
                     (docs/DESIGN.md §24 fork 5)"
                )));
            }
            // A furnace's OUTLET is split for its burn-out hole (M37, §42) whether
            // or not the file says `leak_to`, so it is refused for the same
            // reason, and named as the furnace's rather than as a loader fault.
            if let Some(furnace) = graph.find_node(&pipe.from) {
                // A catalyst bed's outlet likewise, for its wall (M58, §63.1).
                if matches!(graph.node(furnace).kind, NodeKind::BedReactor { .. }) {
                    return Err(SimError::Scenario(format!(
                        "{owner} measures pipe '{name}', the outlet of catalyst bed '{}'. \
                         Every bed's outlet is split at load for the hole its wall fails into \
                         (docs/DESIGN.md §63.1), and once that hole is open the two halves \
                         carry different flows, so the name no longer names one flow. Meter \
                         the bed's flow on its inlet pipe",
                        pipe.from
                    )));
                }
                if matches!(graph.node(furnace).kind, NodeKind::Furnace { .. }) {
                    return Err(SimError::Scenario(format!(
                        "{owner} measures pipe '{name}', the outlet of furnace '{}'. Every \
                         furnace's outlet is split at load for the hole its tubes burst into \
                         (docs/DESIGN.md §42), and once that hole is open the two halves carry \
                         different flows, so the name no longer names one flow. Meter the \
                         furnace's flow on its inlet pipe",
                        pipe.from
                    )));
                }
            }
            let from = graph.find_node(&pipe.from);
            let to = graph.find_node(&pipe.to);
            graph
                .edge_ids()
                .find(|&edge| {
                    let candidate = graph.pipe(edge);
                    candidate.name == *name
                        && candidate.leak == LeakRole::None
                        && Some(graph.endpoints(edge)) == from.zip(to)
                })
                .map(MeasurementPoint::Pipe)
                .ok_or_else(|| {
                    // Every declared pipe without `leak_to` was added whole, under
                    // its own name and endpoints, before this runs; reaching here
                    // is a loader fault, said rather than papered over (rule 5).
                    SimError::Scenario(format!(
                        "{owner} measures declared pipe '{name}', which the \
                         loader did not build as one ordinary edge"
                    ))
                })
        }
    }
}

/// A `[[controls]]` key that is required for this loop's variable or algorithm.
///
/// One helper rather than a refusal per key, so every "you left out the number
/// that decides this loop's behaviour" message says the same thing — and so that
/// no key can acquire a silent default by being forgotten in one branch. `gain`
/// and the integral time have no defaults for the reason `x_T` has none (§3a fork
/// 6): a silent default is an invented value in disguise, and every gate would
/// then pass for whatever was chosen.
/// A `[[controls]]` key that belongs to the OTHER variable (docs/DESIGN.md §12
/// fork 6).
///
/// Two directions and two keys, so four messages, and one helper rather than four
/// literals — every one of them has to name the key that was written, the
/// variable it belongs to, the variable this loop actually measures, and the key
/// that was meant. A file gets the correction, not just the rejection.
///
/// Separate from `deny_unknown_fields`, which is what refused these before a
/// second variable existed: "unknown key" and "that is the pressure loop's key"
/// are different mistakes, and telling an author the first when the second is
/// true sends them looking for a typo they did not make.
/// The variable a `[[controls]]` entry measures, from its `measurement.variable`.
///
/// One function because a cascade primary reads its SECONDARY's variable too,
/// before that loop is built, to know which unit its range keys carry.
fn parse_variable(def: &ControlDef) -> Result<MeasuredVariable, SimError> {
    match def.measurement.variable.as_str() {
        "level" => Ok(MeasuredVariable::Level),
        "pressure" => Ok(MeasuredVariable::Pressure),
        "temperature" => Ok(MeasuredVariable::Temperature),
        // This message used to say flow control was deferred because "a flow
        // lives on an EDGE, which nothing in `measure`'s signature can name".
        // M20 names it: `MeasurementPoint` (docs/DESIGN.md §24 fork 1).
        "flow" => Ok(MeasuredVariable::Flow),
        other => Err(SimError::Scenario(format!(
            "control loop '{}' measures unknown variable '{other}' (valid: level, pressure, \
             temperature, flow)",
            def.name
        ))),
    }
}

/// The four range keys, with the variable each one's unit belongs to.
fn range_keys(def: &ControlDef) -> [(Option<f64>, &'static str, MeasuredVariable); 4] {
    [
        (
            def.range_min_c,
            "range_min_c",
            MeasuredVariable::Temperature,
        ),
        (
            def.range_max_c,
            "range_max_c",
            MeasuredVariable::Temperature,
        ),
        (
            def.range_min_kg_per_s,
            "range_min_kg_per_s",
            MeasuredVariable::Flow,
        ),
        (
            def.range_max_kg_per_s,
            "range_max_kg_per_s",
            MeasuredVariable::Flow,
        ),
    ]
}

/// A range key on a loop that writes a NODE is refused (M25, docs/DESIGN.md §29
/// fork 2) — the `max_duty_mw` rule, the other direction.
fn refuse_range_keys_on_node(def: &ControlDef) -> Result<(), SimError> {
    if let Some((_, key, _)) = range_keys(def).into_iter().find(|(v, _, _)| v.is_some()) {
        return Err(SimError::Scenario(format!(
            "control loop '{}' declares `{key}` and actuates node '{}'. A setpoint range is a \
             cascade PRIMARY's authority over another loop's setpoint (`actuator = {{ loop = \
             \"…\" }}`); a loop writing equipment would read it nowhere (docs/DESIGN.md §29 \
             fork 2)",
            def.name, def.actuator
        )));
    }
    Ok(())
}

/// The refusal for a cascade whose inner loop measures a HOLDUP (docs/DESIGN.md
/// §29 fork 5): a level, a pressure, or a tank's or vessel's temperature.
fn holdup_inner_refusal(primary: &str, secondary: &str, noun: &str) -> SimError {
    SimError::Scenario(format!(
        "cascade primary '{primary}' drives loop '{secondary}', which measures a holdup's \
         {noun}. An inner loop must measure a quantity with no holdup of its own — a pipe's \
         flow, or a furnace's or cooler's outlet — because that is what makes it fast enough \
         to be worth separating: both settle within the tick (docs/DESIGN.md §29 fork 5)"
    ))
}

/// A cascade primary's keys, checked against its secondary's DECLARATION (M25,
/// docs/DESIGN.md §29 fork 2): which loop it drives, and its range in that loop's
/// unit.
///
/// The secondary's `LoopId` is its position in `defs`, which is the id
/// `add_control` gives it — every entry is added once, in order, or the load
/// fails. `link_cascades` asserts that before reading any link.
fn cascade_link_keys(
    def: &ControlDef,
    defs: &[ControlDef],
    secondary_name: &str,
) -> Result<(LoopId, SetpointRange), SimError> {
    let index = defs
        .iter()
        .position(|d| d.name == secondary_name)
        .ok_or_else(|| {
            SimError::Scenario(format!(
                "control loop '{}' drives unknown loop '{secondary_name}'. `actuator = {{ loop = \
                 \"…\" }}` names another `[[controls]]` entry by its `name`",
                def.name
            ))
        })?;
    if def.max_duty_mw.is_some() {
        return Err(SimError::Scenario(format!(
            "control loop '{}' declares `max_duty_mw` and drives loop '{secondary_name}'. That key \
             is a DUTY actuator's range; a cascade primary's authority is a range of its \
             secondary's setpoints (`range_min_*`/`range_max_*`, docs/DESIGN.md §29 fork 2)",
            def.name
        )));
    }
    let secondary_variable = parse_variable(&defs[index])?;
    let (min_key, max_key, min, max) = match secondary_variable {
        MeasuredVariable::Temperature => (
            "range_min_c",
            "range_max_c",
            def.range_min_c,
            def.range_max_c,
        ),
        MeasuredVariable::Flow => (
            "range_min_kg_per_s",
            "range_max_kg_per_s",
            def.range_min_kg_per_s,
            def.range_max_kg_per_s,
        ),
        MeasuredVariable::Level | MeasuredVariable::Pressure => {
            return Err(holdup_inner_refusal(
                &def.name,
                secondary_name,
                secondary_variable.noun(),
            ))
        }
    };
    for (value, key, belongs_to) in range_keys(def) {
        if value.is_some() && belongs_to != secondary_variable {
            return Err(SimError::Scenario(format!(
                "control loop '{}' declares `{key}`, a range over a {} secondary, and drives \
                 loop '{secondary_name}', which measures a {}. The range carries its \
                 SECONDARY's unit: write `{min_key}` and `{max_key}` (docs/DESIGN.md §29 fork \
                 2)",
                def.name,
                belongs_to.noun(),
                secondary_variable.noun()
            )));
        }
    }
    let what = "the secondary setpoint the primary's output stands for at that end";
    let min = require_keyed(min, &def.name, min_key, what)?;
    let max = require_keyed(max, &def.name, max_key, what)?;
    let range = SetpointRange {
        min: declared_value(secondary_variable, min),
        max: declared_value(secondary_variable, max),
    };
    // Compared AFTER conversion, so a range end that missed its conversion — the
    // `+ 273.15` on one temperature key and not the other — is caught here as
    // an empty range rather than shipped as one 300 K wide (§29 mutation 7).
    let (lo, hi) = (range.min.magnitude(), range.max.magnitude());
    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return Err(SimError::Scenario(format!(
            "control loop '{}' declares `{min_key} = {min}` and `{max_key} = {max}`. A cascade \
             primary's range must be finite with its bottom strictly below its top: its output \
             is a fraction of that span, and an empty or inverted span is a primary with no \
             authority or with its sign hidden in a range (docs/DESIGN.md §29 fork 2)",
            def.name
        )));
    }
    Ok((LoopId(index as u32), range))
}

/// Check every cascade link once all loops exist, and seed each primary's
/// faceplate from its secondary's setpoint (M25, docs/DESIGN.md §29).
///
/// After the build rather than inside it, because a file may declare the
/// secondary after its primary — and a fixture does, since a demo's own file
/// order makes the pass-2 partition inert (§29 fork 3). In order, for each
/// primary: the depth rule, which is also the cycle refusal (a self-link, a
/// mutual pair and a three-deep chain each with its own message); the pairing
/// and the primary's sign (fork 5); both range ends through the secondary's own
/// `check_setpoint`; the secondary's declared setpoint inside the range; and the
/// seed.
fn link_cascades(graph: &mut PlantGraph, defs: &[ControlDef]) -> Result<(), SimError> {
    if graph.controls().len() != defs.len() {
        return Err(SimError::Scenario(format!(
            "internal: {} `[[controls]]` entries built {} loops, so a loop's position in the \
             file is not its id and no cascade link can be resolved",
            defs.len(),
            graph.controls().len()
        )));
    }
    for (index, def) in defs.iter().enumerate() {
        let primary_id = LoopId(index as u32);
        let primary = &graph.controls()[index];
        let Actuator::Loop(secondary_id) = primary.actuator else {
            continue;
        };
        let range = primary.setpoint_range.ok_or_else(|| {
            SimError::Scenario(format!(
                "internal: cascade primary '{}' was built with no setpoint range",
                primary.name
            ))
        })?;
        if secondary_id == primary_id {
            return Err(SimError::Scenario(format!(
                "control loop '{}' drives itself. A loop whose output is its own setpoint \
                 regulates nothing — and a loop that drives another may not itself be driven, \
                 which is the rule that refuses this (docs/DESIGN.md §29 fork 3)",
                primary.name
            )));
        }
        let secondary = graph.control(secondary_id).ok_or_else(|| {
            SimError::Scenario(format!(
                "internal: cascade primary '{}' drives {secondary_id:?}, which names no loop",
                primary.name
            ))
        })?;
        // A held loop is never a cascade's inner loop (M45.1, docs/DESIGN.md
        // §50): while it held, its primary would integrate against a setpoint
        // nothing is using, and the windup the key exists to stop would move up
        // one level. Refused rather than tracked (ledger E29).
        if secondary.on_pump_stop.is_some() {
            return Err(SimError::Scenario(format!(
                "control loop '{}' declares `on_pump_stop` and is a cascade secondary, driven by                  '{}'. While it held its valve the primary would wind against a setpoint nothing                  uses; a held loop in a cascade is not built (docs/DESIGN.md §50,                  docs/DEFERRED.md E29)",
                secondary.name, primary.name
            )));
        }
        if let Actuator::Loop(third) = secondary.actuator {
            if third == primary_id {
                return Err(SimError::Scenario(format!(
                    "control loops '{}' and '{}' drive each other. Each would write the other's \
                     setpoint, which is a cycle with no answer — refused by the depth rule: a \
                     loop that drives another may not itself be driven (docs/DESIGN.md §29 fork \
                     3)",
                    primary.name, secondary.name
                )));
            }
            return Err(SimError::Scenario(format!(
                "control loop '{}' drives loop '{}', which itself drives another loop: a chain \
                 three deep. Cascades are two levels only — a loop that drives another may not \
                 itself be driven (docs/DESIGN.md §29 fork 3, docs/DEFERRED.md E17)",
                primary.name, secondary.name
            )));
        }
        if let Some(driver) = graph.primary_of(primary_id) {
            return Err(SimError::Scenario(format!(
                "control loop '{}' drives loop '{}' and is itself driven by '{}': a chain three \
                 deep. Cascades are two levels only — a loop that drives another may not itself \
                 be driven (docs/DESIGN.md §29 fork 3, docs/DEFERRED.md E17)",
                primary.name, secondary.name, driver.name
            )));
        }
        let (required, quench) = cascade_pairing(graph, primary, secondary)?;
        match (def.action.is_some(), primary.action == required) {
            (false, _) => {
                return Err(SimError::Scenario(format!(
                    "cascade primary '{}' declares no `action`. Its sign is topology — which \
                     way a higher target for '{}' moves its own measurement — and the loader \
                     checked it in one hop: this primary is {} acting, which must be declared \
                     rather than defaulted. Add `action = \"{}\"` (docs/DESIGN.md §29 fork 5)",
                    primary.name,
                    secondary.name,
                    action_word(required),
                    action_word(required)
                )))
            }
            (true, false) => {
                return Err(SimError::Scenario(format!(
                    "cascade primary '{}' declares `action = \"{}\"`, and the plant makes it {} \
                     acting: a higher target for '{}' {} its measurement. With the wrong sign \
                     the primary would push its secondary the wrong way and run away. Declare \
                     `action = \"{}\"` (docs/DESIGN.md §29 fork 5)",
                    primary.name,
                    action_word(primary.action),
                    action_word(required),
                    secondary.name,
                    if required == ControlAction::Reverse {
                        "RAISES"
                    } else {
                        "LOWERS"
                    },
                    action_word(required)
                )))
            }
            (true, true) => {}
        }
        for (end, value) in [("bottom", range.min), ("top", range.max)] {
            graph
                .check_setpoint(secondary.measurement_point, value)
                .map_err(|e| {
                    SimError::Scenario(format!(
                        "cascade primary '{}': the {end} of its range is a setpoint loop '{}' \
                         would refuse, so the primary could reach a position the engine then \
                         refuses mid-tick (docs/DESIGN.md §29 fork 2): {e}",
                        primary.name, secondary.name
                    ))
                })?;
        }
        // Not in the note, and owed by its own fork 4: a cascade OPEN at load —
        // the demo's tick 1, whose outlet does not exist yet — re-seeds the
        // primary against this position, and a position outside [0, 1] is one
        // the seed refuses. So the tick would fail, not the load.
        if !range.contains(secondary.setpoint) {
            return Err(SimError::Scenario(format!(
                "loop '{}' declares setpoint {:?}, outside the range of its cascade primary \
                 '{}' ({:?} to {:?}). The primary's position IS that setpoint as a fraction of \
                 its range, so a setpoint outside it is a position the primary could never have \
                 produced (docs/DESIGN.md §29 fork 2)",
                secondary.name, secondary.setpoint, primary.name, range.min, range.max
            )));
        }
        let position = graph.actuator_position(primary.actuator, None, Some(range))?;
        // A primary on a catalyst bed carries the quench check of its
        // secondary's valve (M57.4, docs/DESIGN.md §62.11), refused at load if
        // its quench is not cold.
        let last_quench = match &quench {
            None => None,
            Some(check) => Some(cold_at_load(graph, &primary.name, check)?),
        };
        let primary = graph
            .control_mut(primary_id)
            .ok_or_else(|| SimError::Scenario(format!("internal: {primary_id:?} names no loop")))?;
        primary.last_output = position;
        primary.quench = quench;
        primary.last_quench = last_quench;
    }
    Ok(())
}

/// Which side of a holdup a valve sits on, judged in ONE hop by declared pipe
/// direction (docs/DESIGN.md §32 fork 1).
///
/// `validate_degrees` holds every valve to exactly one inlet and one outlet edge,
/// so a valve whose inlet pipe starts at the holdup is the whole of a drain, and
/// one whose outlet pipe ends there is the whole of a fill. **The single owner of
/// "drain or fill"**: a level or pressure loop's own sign (M29) and a cascade
/// primary's sign over a flow loop (§29 fork 5) both read it, so the two cannot
/// disagree about one valve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValveSide {
    /// The valve's inlet pipe starts at the holdup: opening it lowers the holdup.
    Drain,
    /// The valve's outlet pipe ends at the holdup: opening it raises the holdup.
    Fill,
    /// Neither pipe touches the holdup; the sign would need a walk (E21).
    Neither,
    /// Both do (a valve recycling the holdup to itself); no sign exists.
    Both,
}

/// Whether ONE DECLARED pipe runs from `from` to `to` — the hop a loop's or a
/// cascade's sign is judged over.
///
/// **A pipe the loader split for a leak path is still that one pipe** (M37,
/// docs/DESIGN.md §42): every furnace's outlet since M37, and any pipe declaring
/// `leak_to`. Its upstream half (`Punctureable`) ends at the leak junction, and
/// its `__downstream` half runs on to the declared end. The hole does not change
/// which way a higher outlet target or a wider opening moves the holdup, so the
/// sign judged across the split is the sign of the declared pipe.
fn declared_hop(graph: &PlantGraph, from: NodeId, to: NodeId) -> bool {
    graph.edge_ids().any(|e| {
        let (start, end) = graph.endpoints(e);
        if start != from {
            return false;
        }
        if end == to {
            return true;
        }
        let LeakRole::Punctureable { .. } = graph.pipe(e).leak else {
            return false;
        };
        let downstream = format!("{}__downstream", graph.pipe(e).name);
        graph
            .edge_ids()
            .any(|d| graph.endpoints(d) == (end, to) && graph.pipe(d).name == downstream)
    })
}

/// Whether `valve` drains `holdup` through one pump: a feed drum, its charge
/// pump and the valve on the pump's discharge (M92.5a, docs/DESIGN.md §89.14).
/// A pump has exactly one inlet and one outlet (`validate_degrees`), so the
/// sign is the one-hop drain's: what the valve passes left the holdup. Read by
/// a level primary over a flow loop alone.
fn drains_through_a_pump(graph: &PlantGraph, holdup: NodeId, valve: NodeId) -> bool {
    graph.node_ids().any(|pump| {
        matches!(graph.node(pump).kind, NodeKind::Pump { .. })
            && declared_hop(graph, holdup, pump)
            && declared_hop(graph, pump, valve)
    })
}

fn valve_side(graph: &PlantGraph, holdup: NodeId, valve: NodeId) -> ValveSide {
    let one_hop = |from: NodeId, to: NodeId| declared_hop(graph, from, to);
    match (one_hop(holdup, valve), one_hop(valve, holdup)) {
        (true, false) => ValveSide::Drain,
        (false, true) => ValveSide::Fill,
        (false, false) => ValveSide::Neither,
        (true, true) => ValveSide::Both,
    }
}

/// **A level or pressure loop's direction of action, checked against where its
/// valve sits** (M29, docs/DESIGN.md §32 fork 2; this was `docs/DEFERRED.md` E8).
///
/// A valve's sign on a holdup is topology — the same valve is direct on a drain
/// and reverse on a fill — so the loader reads the side through `valve_side` and
/// holds the declaration to it, BOTH ways. Before M29 only `"reverse"` was
/// refused and the default went unchecked, so a direct loop on a fill valve (a
/// runaway: it opens wider the fuller the tank) loaded and ran:
///
/// | side | absent | `"direct"` | `"reverse"` |
/// |---|---|---|---|
/// | drain | admitted | admitted | refused |
/// | fill | refused: declare it | refused | admitted |
/// | both, neither | refused | refused | refused |
///
/// A fill's action must be DECLARED, as a furnace's and a flow loop's must: the
/// default is a true statement about a drain and a false one about a fill.
fn check_holdup_valve_action(
    def: &ControlDef,
    variable: MeasuredVariable,
    holdup_name: &str,
    side: ValveSide,
    action: ControlAction,
) -> Result<(), SimError> {
    let noun = variable.noun();
    let refusal = match (side, action, def.action.is_some()) {
        (ValveSide::Drain, ControlAction::Direct, _)
        | (ValveSide::Fill, ControlAction::Reverse, _) => return Ok(()),
        (ValveSide::Drain, ControlAction::Reverse, _) => format!(
            "control loop '{}' declares `action = \"reverse\"` on valve '{}', which DRAINS \
             '{holdup_name}' (its inlet pipe starts there). Opening a drain lowers the {noun}, \
             so this loop is direct acting: it would shut the valve the moment the {noun} ran \
             high. Remove the key or declare `action = \"direct\"` (docs/DESIGN.md §32 fork 2)",
            def.name, def.actuator
        ),
        (ValveSide::Fill, ControlAction::Direct, false) => format!(
            "control loop '{}' holds the {noun} of '{holdup_name}' with valve '{}', which FILLS \
             it (its outlet pipe ends there), and declares no `action`. Opening a fill valve \
             RAISES the {noun}, so this loop is reverse acting, and that must be declared \
             rather than defaulted: add `action = \"reverse\"` (docs/DESIGN.md §32 fork 2)",
            def.name, def.actuator
        ),
        (ValveSide::Fill, ControlAction::Direct, true) => format!(
            "control loop '{}' declares `action = \"direct\"` on valve '{}', which FILLS \
             '{holdup_name}' (its outlet pipe ends there). A direct loop's output must LOWER \
             its measurement as it rises, and opening a fill valve raises the {noun}: this \
             loop would open the valve wider the higher the {noun} ran. Declare `action = \
             \"reverse\"` (docs/DESIGN.md §32 fork 2)",
            def.name, def.actuator
        ),
        (ValveSide::Both, _, _) => format!(
            "control loop '{}' holds the {noun} of '{holdup_name}' with valve '{}', which both \
             drains it and fills it, so opening it moves the {noun} neither way the loader can \
             name (docs/DESIGN.md §32 fork 1)",
            def.name, def.actuator
        ),
        (ValveSide::Neither, _, _) => format!(
            "control loop '{}' holds the {noun} of '{holdup_name}' with valve '{}', which is \
             neither a drain (its inlet pipe starting at '{holdup_name}') nor a fill (its \
             outlet pipe ending there). A level or pressure loop's sign is checked in ONE hop, \
             and a valve further off is not admitted in either direction of action \
             (docs/DEFERRED.md E21, docs/DESIGN.md §32 fork 1)",
            def.name, def.actuator
        ),
    };
    Err(SimError::Scenario(refusal))
}

fn action_word(action: ControlAction) -> &'static str {
    match action {
        ControlAction::Direct => "direct",
        ControlAction::Reverse => "reverse",
    }
}

/// The admitted cascade pairings, and the sign each one forces on the primary
/// (docs/DESIGN.md §29 fork 5's table). Every other pairing is refused with its
/// own reason.
///
/// The sign is topology — which way a higher secondary setpoint moves the
/// primary's measurement — so a pairing is admitted only where the loader can
/// check it in ONE hop:
///
/// - a tank's temperature over a furnace's or cooler's outlet whose outlet pipe
///   ends at that tank: REVERSE, whichever unit it is (a hotter outlet target
///   heats the tank, and a cooler's hotter target is less cooling);
/// - a tank's level over the flow on a valve whose inlet pipe starts at the tank
///   (a drain): DIRECT;
/// - a tank's level over the flow on a valve whose outlet pipe ends at the tank (a
///   fill): REVERSE — the first reverse level loop on a valve admitted. M29 admits
///   the same side for a single loop, through the same `valve_side`;
/// - a catalyst bed's temperature over the flow on a QUENCH valve (M57.4,
///   docs/DESIGN.md §62.11): DIRECT, a hotter bed asking for more quench. Its
///   sign is a temperature as well as a layout, so the pairing also returns the
///   quench check the primary carries.
fn cascade_pairing(
    graph: &PlantGraph,
    primary: &ControlLoop,
    secondary: &ControlLoop,
) -> Result<(ControlAction, Option<QuenchCheck>), SimError> {
    let on_bed = |point: MeasurementPoint| match point {
        MeasurementPoint::Node(node)
            if matches!(graph.node(node).kind, NodeKind::BedReactor { .. }) =>
        {
            Some(node)
        }
        _ => None,
    };
    if let Some(bed) = on_bed(secondary.measurement_point) {
        return Err(SimError::Scenario(format!(
            "cascade primary '{}' drives loop '{}', which holds catalyst bed '{}'. A cascade's \
             inner loop is its FAST one, and a bed — its heat capacity tens of megajoules per \
             kelvin — is the slowest thing on the plant; a bed loop is a primary or stands \
             alone (docs/DESIGN.md §62.11)",
            primary.name,
            secondary.name,
            graph.node(bed).name
        )));
    }
    let Some(bed) = on_bed(primary.measurement_point) else {
        return Ok((holdup_pairing(graph, primary, secondary)?, None));
    };
    match (secondary.measurement_point, secondary.setpoint.variable()) {
        (MeasurementPoint::Pipe(_), MeasuredVariable::Flow) => {
            let valve = secondary.actuator.node().ok_or_else(|| {
                SimError::Scenario(format!(
                    "internal: flow loop '{}' writes no valve",
                    secondary.name
                ))
            })?;
            let check = quench_layout(graph, bed, valve).map_err(|why| {
                SimError::Scenario(format!(
                    "cascade primary '{}' holds catalyst bed '{}' over the flow through valve \
                     '{}', which is not a quench on that bed: {why}. A loop on a bed's \
                     temperature acts through a quench and nothing else (docs/DESIGN.md §62.11)",
                    primary.name,
                    graph.node(bed).name,
                    graph.node(valve).name
                ))
            })?;
            Ok((ControlAction::Direct, Some(check)))
        }
        (MeasurementPoint::Node(unit), MeasuredVariable::Temperature)
            if matches!(
                graph.node(unit).kind,
                NodeKind::Furnace { .. } | NodeKind::Cooler { .. }
            ) =>
        {
            Err(bed_duty_refusal(
                &primary.name,
                &graph.node(bed).name,
                &graph.node(unit).name,
            ))
        }
        _ => Err(not_admitted(graph, primary, secondary)),
    }
}

/// [`cascade_pairing`]'s holdup cells (docs/DESIGN.md §29 fork 5): every pairing
/// whose primary is not on a catalyst bed.
fn holdup_pairing(
    graph: &PlantGraph,
    primary: &ControlLoop,
    secondary: &ControlLoop,
) -> Result<ControlAction, SimError> {
    let one_hop = |from: NodeId, to: NodeId| declared_hop(graph, from, to);
    let outer = primary.setpoint.variable();
    let inner = secondary.setpoint.variable();
    let holdup = match primary.measurement_point {
        MeasurementPoint::Node(node) => Some((node, &graph.node(node).kind)),
        // A loop on a coil is refused before any cascade is linked.
        MeasurementPoint::Pipe(_) | MeasurementPoint::Coil(_) => None,
    };
    match (secondary.measurement_point, inner) {
        // The inner loop measures a holdup: refused whatever the outer loop is.
        (MeasurementPoint::Node(node), _)
            if matches!(
                graph.node(node).kind,
                NodeKind::Tank(_) | NodeKind::Vessel(_) | NodeKind::Separator(_)
            ) =>
        {
            Err(holdup_inner_refusal(
                &primary.name,
                &secondary.name,
                inner.noun(),
            ))
        }
        // A furnace's or cooler's OUTLET.
        (MeasurementPoint::Node(unit), MeasuredVariable::Temperature) => match (outer, holdup) {
            (MeasuredVariable::Temperature, Some((tank, NodeKind::Tank(_)))) => {
                if one_hop(unit, tank) {
                    Ok(ControlAction::Reverse)
                } else {
                    Err(SimError::Scenario(format!(
                        "cascade primary '{}' holds tank '{}' over the outlet of '{}', \
                             whose outlet pipe does not end at that tank. The primary's sign is \
                             checked in ONE hop — the unit's outlet running straight into the \
                             tank — and a unit further off is not admitted (docs/DESIGN.md §29 \
                             fork 5, docs/DEFERRED.md E18)",
                        primary.name,
                        graph.node(tank).name,
                        graph.node(unit).name
                    )))
                }
            }
            (MeasuredVariable::Temperature, Some((vessel, NodeKind::Vessel(_)))) => {
                Err(SimError::Scenario(format!(
                    "cascade primary '{}' holds the temperature of VESSEL '{}' over an \
                         outlet. The same one-hop rule would serve, but no plant or fixture runs \
                         it, so it is not admitted (docs/DEFERRED.md E18, docs/DESIGN.md §29 \
                         fork 5)",
                    primary.name,
                    graph.node(vessel).name
                )))
            }
            _ => Err(not_admitted(graph, primary, secondary)),
        },
        // A pipe's flow, on the secondary's own valve.
        (MeasurementPoint::Pipe(_), MeasuredVariable::Flow) => match (outer, holdup) {
            (MeasuredVariable::Level, Some((tank, NodeKind::Tank(_)))) => {
                let valve = secondary.actuator.node().ok_or_else(|| {
                    SimError::Scenario(format!(
                        "internal: flow loop '{}' writes no valve",
                        secondary.name
                    ))
                })?;
                match valve_side(graph, tank, valve) {
                    ValveSide::Drain => Ok(ControlAction::Direct),
                    ValveSide::Fill => Ok(ControlAction::Reverse),
                    ValveSide::Neither if drains_through_a_pump(graph, tank, valve) => {
                        Ok(ControlAction::Direct)
                    }
                    ValveSide::Neither => Err(SimError::Scenario(format!(
                        "cascade primary '{}' holds the level of tank '{}' over the flow \
                         through valve '{}', which is neither a drain (its inlet pipe starting \
                         at the tank) nor a fill (its outlet pipe ending at it). The primary's \
                         sign is checked in ONE hop, and a valve further off is not admitted \
                         (docs/DESIGN.md §29 fork 5, docs/DEFERRED.md E18)",
                        primary.name,
                        graph.node(tank).name,
                        graph.node(valve).name
                    ))),
                    ValveSide::Both => Err(SimError::Scenario(format!(
                        "cascade primary '{}' holds the level of tank '{}' over the flow \
                         through valve '{}', which both drains the tank and fills it, so \
                         opening it moves the level neither way the loader can name \
                         (docs/DESIGN.md §29 fork 5)",
                        primary.name,
                        graph.node(tank).name,
                        graph.node(valve).name
                    ))),
                }
            }
            (MeasuredVariable::Pressure, _) => Err(SimError::Scenario(format!(
                "cascade primary '{}' holds a pressure over the flow of loop '{}'. The same \
                 one-hop rule would serve a vent's flow, but no plant or fixture runs it, so it \
                 is not admitted (docs/DEFERRED.md E18, docs/DESIGN.md §29 fork 5)",
                primary.name, secondary.name
            ))),
            (MeasuredVariable::Temperature, _) => Err(SimError::Scenario(format!(
                "cascade primary '{}' holds a temperature over the flow of loop '{}'. This \
                 engine has no coolant stream — a cooler is a duty with no coolant side — so a \
                 flow moves a temperature only by changing a PROCESS flow, whose sign depends on \
                 the plant (docs/DESIGN.md §21 fork 3, §29 fork 5, docs/DEFERRED.md E18)",
                primary.name, secondary.name
            ))),
            _ => Err(not_admitted(graph, primary, secondary)),
        },
        _ => Err(not_admitted(graph, primary, secondary)),
    }
}

/// Every cross pairing fork 5 does not admit and does not name: a level over a
/// temperature, a pressure over an outlet, a primary on a pipe or an outlet.
fn not_admitted(graph: &PlantGraph, primary: &ControlLoop, secondary: &ControlLoop) -> SimError {
    SimError::Scenario(format!(
        "cascade primary '{}' holds the {} of '{}' over loop '{}', which holds the {} of '{}'. \
         That is not an admitted cascade pairing: a tank's temperature over a furnace's or \
         cooler's outlet, and a tank's level over the flow through a valve beside it, are the \
         two this engine checks the sign of (docs/DESIGN.md §29 fork 5, docs/DEFERRED.md E18)",
        primary.name,
        primary.setpoint.variable().noun(),
        graph.point_name(primary.measurement_point),
        secondary.name,
        secondary.setpoint.variable().noun(),
        graph.point_name(secondary.measurement_point)
    ))
}

fn refuse_foreign_key(
    present: bool,
    loop_name: &str,
    key: &str,
    belongs_to: MeasuredVariable,
    measures: MeasuredVariable,
    instead: &str,
) -> Result<(), SimError> {
    if present {
        return Err(SimError::Scenario(format!(
            "control loop '{loop_name}' measures {measures:?} and declares `{key}`, which is \
             the {belongs_to:?} loop's key. A setpoint and a gain carry their variable's unit \
             in their key precisely so this is visible; write `{instead}` instead"
        )));
    }
    Ok(())
}

/// A regulated quantity as a file declares it, carried into the engine's SI unit.
///
/// **The one site a setpoint or a trip limit crosses from file units to SI**
/// (docs/DESIGN.md §26 fork 6): a level's metres are metres, a pressure's bar
/// take `× 1e5`, a temperature's °C take `+ 273.15`, a flow's kg/s are kg/s.
/// A `[[controls]]` setpoint and a `[[trips]]` limit both come through here, so
/// M10's trap (bar converted at one site and not another) and M17's (°C left
/// without its offset) cannot come back through a second copy. A GAIN does not:
/// it is a reciprocal, and its conversion stays beside the setpoint's in
/// `build_controls`, where the pair is visible.
fn declared_value(variable: MeasuredVariable, value: f64) -> ControlledValue {
    match variable {
        MeasuredVariable::Level => ControlledValue::Level { m: Meter(value) },
        MeasuredVariable::Pressure => ControlledValue::Pressure {
            pa: bar_to_pa(value),
        },
        MeasuredVariable::Temperature => ControlledValue::Temperature { k: c_to_k(value) },
        MeasuredVariable::Flow => ControlledValue::Flow {
            kg_per_s: KgPerSec(value),
        },
    }
}

fn require_keyed(
    value: Option<f64>,
    loop_name: &str,
    key: &str,
    what: &str,
) -> Result<f64, SimError> {
    value.ok_or_else(|| {
        SimError::Scenario(format!(
            "control loop '{loop_name}' declares no `{key}` — {what} has no default, \
             because a silent default is an invented value in disguise and every gate \
             would then pass for whatever was chosen"
        ))
    })
}

fn build_slate(defs: &[ComponentDef]) -> Result<Slate, SimError> {
    if defs.is_empty() {
        return Ok(Slate::water_only());
    }
    for (i, def) in defs.iter().enumerate() {
        if defs[..i].iter().any(|d| d.name == def.name) {
            return Err(SimError::Scenario(format!(
                "component '{}' is defined twice: names must be unique, because \
                 compositions reference components by name",
                def.name
            )));
        }
        // Every property is a positive physical magnitude; a zero density would
        // divide by zero in `mixture_density`, and a zero cp makes any heat
        // input an infinite temperature rise.
        for (field, value) in [
            ("tb_c", def.tb_c + 273.15),
            ("molar_mass_kg_per_mol", def.molar_mass_kg_per_mol),
        ]
        .into_iter()
        .chain(def.cp_j_per_kg_k.map(|c| ("cp_j_per_kg_k", c)))
        .chain(def.density_kg_per_m3.map(|d| ("density_kg_per_m3", d)))
        .chain(def.dh_vap_j_per_mol.map(|l| ("dh_vap_j_per_mol", l)))
        .chain(
            def.cp_vapour_j_per_kg_k
                .map(|c| ("cp_vapour_j_per_kg_k", c)),
        ) {
            if !value.is_finite() || value <= 0.0 {
                return Err(SimError::Scenario(format!(
                    "component '{}' has a non-positive or non-finite {field} \
                     ({value}); every component property must be > 0",
                    def.name
                )));
            }
        }
        // Phase ↔ density correspondence, refused in BOTH directions so neither
        // mistake can produce a plant that loads: a liquid with no density has
        // no density law at all, and a gas with one carries a number nothing
        // reads (docs/DESIGN.md §3a).
        match (component_phase(def)?, def.density_kg_per_m3) {
            (Phase::Liquid, None) => {
                return Err(SimError::Scenario(format!(
                    "liquid component '{}' has no density_kg_per_m3; a liquid's \
                     density is a declared constant at this fidelity",
                    def.name
                )))
            }
            (Phase::Gas, Some(rho)) => {
                return Err(SimError::Scenario(format!(
                    "gas component '{}' declares density_kg_per_m3 = {rho}, which \
                     nothing reads: a gas density is P·M̄/(R·T), computed from \
                     molar_mass_kg_per_mol and the solved pressure. Remove the field.",
                    def.name
                )))
            }
            _ => {}
        }
        // A gas never condenses here (its phase is the component's, §3a), so a
        // latent heat or a vapour heat capacity on one is a number nothing reads.
        if component_phase(def)? == Phase::Gas {
            if let Some(key) = [
                ("dh_vap_j_per_mol", def.dh_vap_j_per_mol.is_some()),
                ("cp_vapour_j_per_kg_k", def.cp_vapour_j_per_kg_k.is_some()),
            ]
            .into_iter()
            .find_map(|(key, declared)| declared.then_some(key))
            {
                return Err(SimError::Scenario(format!(
                    "gas component '{}' declares {key}, which nothing reads: a gas                      component is gas everywhere and never boils or condenses                      (docs/DESIGN.md §67.1). Remove the key.",
                    def.name
                )));
            }
        }
        // A vapour heat capacity beside a cp SHAPE would need Kirchhoff's law on
        // a shaped liquid — a pairing no plant asks for, so it is refused rather
        // than given a meaning nothing tests.
        if def.cp_vapour_j_per_kg_k.is_some() && def.declares_cp_shape() {
            return Err(SimError::Scenario(format!(
                "component '{}' declares cp_vapour_j_per_kg_k beside a cp shape: the                  vapour heat capacity is defined against the constant cp_j_per_kg_k                  (docs/DESIGN.md §67.1). Declare one or the other.",
                def.name
            )));
        }
    }
    Slate::new(
        defs.iter()
            .map(|d| {
                Ok(PseudoComponent {
                    name: d.name.clone(),
                    tb: c_to_k(d.tb_c),
                    molar_mass: KgPerMol(d.molar_mass_kg_per_mol),
                    density: d.density_kg_per_m3.map(KgPerM3),
                    // Under a shape the file declares no constant — the key is
                    // refused there — so `cp` is the shape's OWN value at the
                    // enthalpy datum. That keeps the field meaning one thing
                    // ("this cut's capacity at `T_REF`") rather than two, and it
                    // is a derived number rather than a declared one, which is
                    // what fork 3's trap is actually about.
                    cp: JPerKgK(match (d.cp_j_per_kg_k, component_cp_shape(d)?) {
                        (Some(constant), _) => constant,
                        (None, Some(shape)) => shape.at_datum(T_REF).0,
                        (None, None) => {
                            return Err(SimError::Scenario(format!(
                                "component '{}' declares neither cp_j_per_kg_k nor a cp shape",
                                d.name
                            )))
                        }
                    }),
                    cp_shape: component_cp_shape(d)?,
                    phase: component_phase(d)?,
                    dh_vap: d.dh_vap_j_per_mol.map(JPerMol),
                    cp_vapour: d.cp_vapour_j_per_kg_k.map(JPerKgK),
                    free_water: d.free_water,
                })
            })
            .collect::<Result<Vec<_>, SimError>>()?,
    )
}

/// Parse a component's three `cp_shape_*` keys into a [`CpShape`], or `None`.
///
/// **All three or none**, refused otherwise: a slope with no anchor is not a
/// partial specification but an ambiguous one, and the whole point of the anchor
/// pair is that "which temperature is this quoted at" is never implied.
///
/// **Monotonicity is checked HERE, at load, and not at runtime** (§20 fork 2).
/// With `slope >= 0` and `cp(T_REF) > 0` the capacity is positive for every
/// `T >= T_REF`, so `h` is strictly increasing there and its inverse exists in
/// closed form and is single valued — which is what lets the tick loop invert a
/// quadratic instead of defending an iteration count. This project prefers a
/// refusal at load to a diverging solve.
fn component_cp_shape(def: &ComponentDef) -> Result<Option<CpShape>, SimError> {
    let parts = (
        def.cp_shape_anchor_c,
        def.cp_shape_at_anchor_j_per_kg_k,
        def.cp_shape_slope_j_per_kg_k2,
    );
    let (anchor_c, at_anchor, slope) = match parts {
        (None, None, None) => return Ok(None),
        (Some(a), Some(c), Some(s)) => (a, c, s),
        _ => {
            return Err(SimError::Scenario(format!(
                "component '{}' declares only part of a cp shape: all three of \
                 cp_shape_anchor_c, cp_shape_at_anchor_j_per_kg_k and \
                 cp_shape_slope_j_per_kg_k2 are required together, because a slope with no \
                 anchor does not say which temperature its capacity is quoted at",
                def.name
            )))
        }
    };
    for (field, value) in [
        ("cp_shape_anchor_c", anchor_c),
        ("cp_shape_at_anchor_j_per_kg_k", at_anchor),
        ("cp_shape_slope_j_per_kg_k2", slope),
    ] {
        if !value.is_finite() {
            return Err(SimError::Scenario(format!(
                "component '{}' has a non-finite {field} ({value})",
                def.name
            )));
        }
    }
    if at_anchor <= 0.0 {
        return Err(SimError::Scenario(format!(
            "component '{}' has cp_shape_at_anchor_j_per_kg_k = {at_anchor}; a heat capacity \
             must be > 0",
            def.name
        )));
    }
    if slope < 0.0 {
        return Err(SimError::Scenario(format!(
            "component '{}' has cp_shape_slope_j_per_kg_k2 = {slope}: a DECREASING cp is \
             refused at this fidelity. Monotone h is what makes the inversion T(h) a closed \
             form with one root, and a decreasing shape would need the file to declare the \
             temperature range it stays positive over — a key that does not exist \
             (docs/DESIGN.md §20 fork 2).",
            def.name
        )));
    }
    let shape = CpShape {
        anchor_temperature: c_to_k(anchor_c),
        cp_at_anchor: JPerKgK(at_anchor),
        slope,
    };
    let (cp_at_datum, _) = shape.at_datum(T_REF);
    if cp_at_datum <= 0.0 {
        return Err(SimError::Scenario(format!(
            "component '{}' declares a cp shape that is {cp_at_datum:.4} J/(kg·K) at the \
             enthalpy datum {} K — non-positive, so h is not monotone over the range the \
             engine integrates from. Raise cp_shape_at_anchor_j_per_kg_k, lower the slope, or \
             move the anchor.",
            def.name,
            T_REF.value()
        )));
    }
    Ok(Some(shape))
}

/// Parse a component's `phase = "..."` field. Absent is liquid.
fn component_phase(def: &ComponentDef) -> Result<Phase, SimError> {
    match def.phase.as_deref() {
        None | Some("liquid") => Ok(Phase::Liquid),
        Some("gas") => Ok(Phase::Gas),
        Some(other) => Err(SimError::Scenario(format!(
            "component '{}' has unknown phase '{other}' (valid: liquid, gas)",
            def.name
        ))),
    }
}

/// Resolve a node's `composition = { name = weight, ... }` against the slate.
///
/// Weights are normalized (`Composition::from_weights`), so a file may write
/// fractions summing to 1 or raw mass amounts — whichever reads better — and
/// both mean the same thing. Unknown names are rejected rather than ignored: a
/// typo'd cut name would otherwise silently drop that fraction and renormalize
/// the rest, producing a plausible-looking wrong feed.
///
/// An absent composition is only meaningful on a one-component slate, where
/// there is exactly one thing the fluid can be. On a real slate it is refused
/// rather than defaulted — see `NodeDef::Source::composition`.
fn resolve_composition(
    node: &str,
    weights: &Option<BTreeMap<String, f64>>,
    slate: &Slate,
) -> Result<Composition, SimError> {
    let Some(weights) = weights else {
        if slate.len() == 1 {
            return Ok(Composition::pure(1, 0));
        }
        return Err(SimError::Scenario(format!(
            "node '{node}' has no composition, but the slate has {} components. \
             Only a one-component slate has an unambiguous default; write \
             composition = {{ <component> = <weight>, ... }}",
            slate.len()
        )));
    };
    let mut fractions = vec![0.0; slate.len()];
    for (name, weight) in weights {
        let index = slate.index_of(name).ok_or_else(|| {
            SimError::Scenario(format!(
                "node '{node}' references unknown component '{name}'; the slate \
                 defines: {}",
                slate
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })?;
        fractions[index] = *weight;
    }
    Composition::from_weights(&fractions)
        .map_err(|e| SimError::Scenario(format!("node '{node}': {e}")))
}

/// Convert a scenario node definition into a core `NodeKind`, applying the
/// human-friendly → SI conversions at this boundary (bar → Pa, °C → K,
/// metric Kv → element cv_si, tank level → mass).
///
/// A tank's initial mass is `ρ·A·h` at the density of ITS OWN contents, not at
/// water's. With a one-component slate the two coincide, which is why this went
/// unnoticed through M1 and M2; with a crude slate, filling a tank with a light
/// cut and computing its mass at 998 kg/m³ would over-charge the inventory by
/// ~40% and break mass conservation at tick zero.
/// A separator, filled to its declared pressure and level (M92.3a, docs/
/// DESIGN.md §89.5). Its outlets are placeholders until the pipes exist
/// (`resolve_separator_outlets`).
fn separator_kind(
    name: &str,
    def: &NodeDef,
    scenario: &ScenarioFile,
    slate: &Slate,
) -> Result<NodeKind, SimError> {
    let NodeDef::Separator {
        area_m2,
        height_m,
        initial_level_m,
        pressure_bar,
        temperature_c,
        composition,
        gas_composition,
        ..
    } = def
    else {
        return Err(SimError::Scenario(format!(
            "internal: '{name}' is not a separator"
        )));
    };
    let refuse = |why: String| {
        Err(SimError::Scenario(format!(
            "separator '{name}' {why} (docs/DESIGN.md §89.5)"
        )))
    };
    if !carries_gas_and_liquid(&scenario.fidelity.line_flash) {
        return refuse(format!(
            "needs [fidelity] line_flash = \"{GAS_AND_LIQUID}\", got \"{}\": it flashes \
             gas and liquid together",
            scenario.fidelity.line_flash
        ));
    }
    for (key, value) in [
        ("area_m2", *area_m2),
        ("height_m", *height_m),
        ("pressure_bar", *pressure_bar),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return refuse(format!("declares {key} = {value}, which must be above 0"));
        }
    }
    let full = SEPARATOR_FULL_SHARE * height_m;
    if !initial_level_m.is_finite() || *initial_level_m <= 0.0 || *initial_level_m >= full {
        return refuse(format!(
            "declares initial_level_m = {initial_level_m}, outside (0, {full}) m: it starts \
             with liquid in it and room for gas over it"
        ));
    }
    let oil = resolve_composition(name, composition, slate)?;
    if oil.holds_gas_and_liquid(slate) || oil.phase(slate)? != Phase::Liquid {
        return refuse(
            "declares a gas in `composition`, which is its oil alone: how much gas dissolves \
             in it is the equilibrium's; name the gas over it in `gas_composition`"
                .to_string(),
        );
    }
    let gas = match gas_composition {
        Some(_) => {
            let gas = resolve_composition(name, gas_composition, slate)?;
            if gas.holds_gas_and_liquid(slate) || gas.phase(slate)? != Phase::Gas {
                return refuse("declares a liquid cut in `gas_composition`".to_string());
            }
            gas
        }
        None => {
            let gases: Vec<usize> = (0..slate.len())
                .filter(|&c| slate.get(c).phase == Phase::Gas)
                .collect();
            let [only] = gases[..] else {
                return refuse(format!(
                    "declares no gas_composition on a slate of {} gas members: say which gas \
                     stands over its liquid",
                    gases.len()
                ));
            };
            Composition::pure(slate.len(), only)
        }
    };
    let (area, height) = (SquareMeter(*area_m2), Meter(*height_m));
    let temperature = c_to_k(*temperature_c);
    let (masses, contents) = select_line_flash(&scenario.fidelity.line_flash, scenario, slate)?
        .fill_drum(
            slate,
            &oil,
            &gas,
            temperature,
            bar_to_pa(*pressure_bar),
            CubicMeter(area_m2 * height_m),
            CubicMeter(area_m2 * initial_level_m),
            select_thermo(&scenario.fidelity.thermo)?.as_ref(),
            select_enthalpy(&scenario.fidelity.heat_capacity)?.as_ref(),
        )
        .map_err(|e| SimError::Scenario(format!("separator '{name}': {e}")))?;
    let [gas_nozzle, liquid_nozzle] = SeparatorState::nozzles(
        CubicMeter(area_m2 * height_m),
        &contents,
        temperature,
        [0.0; 2],
        slate,
        select_enthalpy(&scenario.fidelity.heat_capacity)?.as_ref(),
    )?;
    Ok(NodeKind::Separator(Box::new(SeparatorState {
        area,
        height,
        mass: Kg(masses.iter().sum()),
        temperature,
        composition: Composition::from_weights(&masses)?,
        contents,
        gas_outlet: EdgeId(u32::MAX),
        liquid_outlet: EdgeId(u32::MAX),
        gas_nozzle,
        liquid_nozzle,
    })))
}

/// Finds each separator's two outlet pipes by the names its node gives (M92.3a,
/// docs/DESIGN.md §89.5). A pipe with a leak path is split at load; its half
/// at the drum keeps its name (`split_for_leak`). Every other pipe at the drum is a feed
/// and ends there.
fn resolve_separator_outlets(
    graph: &mut PlantGraph,
    scenario: &ScenarioFile,
) -> Result<(), SimError> {
    for (name, def) in &scenario.nodes {
        let NodeDef::Separator {
            gas_outlet,
            liquid_outlet,
            ..
        } = def
        else {
            continue;
        };
        let refuse = |why: String| {
            Err(SimError::Scenario(format!(
                "separator '{name}' {why} (docs/DESIGN.md §89.5)"
            )))
        };
        if gas_outlet == liquid_outlet {
            return refuse(format!(
                "names pipe '{gas_outlet}' as both its gas and its liquid outlet"
            ));
        }
        let id = graph.find_node(name).ok_or_else(|| {
            SimError::Scenario(format!("internal: separator '{name}' has no node"))
        })?;
        let leaving = |pipe: &str| {
            scenario
                .pipes
                .iter()
                .any(|p| p.name == pipe && p.from == *name)
                .then(|| {
                    graph
                        .incident(id)
                        .into_iter()
                        .find(|&(eid, _, incoming)| !incoming && graph.pipe(eid).name == pipe)
                })
                .flatten()
                .map(|(eid, _, _)| eid)
        };
        let (Some(gas), Some(liquid)) = (leaving(gas_outlet), leaving(liquid_outlet)) else {
            return refuse(format!(
                "names outlets '{gas_outlet}' (gas) and '{liquid_outlet}' (liquid): each must \
                 be a pipe declared from it"
            ));
        };
        let mut feeds = 0;
        for (eid, _, incoming) in graph.incident(id) {
            if incoming {
                feeds += 1;
            } else if eid != gas && eid != liquid {
                return refuse(format!(
                    "has a third pipe leaving it, '{}': gas leaves by gas_outlet and liquid by \
                     liquid_outlet, and a feed ends at the drum",
                    graph.pipe(eid).name
                ));
            }
        }
        if feeds == 0 {
            return refuse("has no pipe feeding it".to_string());
        }
        if let NodeKind::Separator(drum) = &mut graph.node_mut(id).kind {
            drum.gas_outlet = gas;
            drum.liquid_outlet = liquid;
        }
    }
    Ok(())
}

fn node_kind(name: &str, def: &NodeDef, slate: &Slate) -> Result<NodeKind, SimError> {
    Ok(match def {
        NodeDef::Source {
            pressure_bar,
            temperature_c,
            composition,
        } => NodeKind::Source {
            pressure: bar_to_pa(*pressure_bar),
            temperature: c_to_k(*temperature_c),
            composition: resolve_composition(name, composition, slate)?,
        },
        NodeDef::Sink {
            pressure_bar,
            temperature_c,
            composition,
        } => NodeKind::Sink {
            pressure: bar_to_pa(*pressure_bar),
            temperature: c_to_k(*temperature_c),
            // Through the same resolver a source uses, so an absent composition
            // on a real slate is REFUSED rather than defaulted. This is the one
            // place a sink's composition does not mirror its temperature, and
            // the asymmetry is in the physics, not the design: ambient is a
            // defensible neutral temperature to back-feed, and there is no
            // corresponding neutral composition — "the first cut" is a guess
            // that would run.
            composition: resolve_composition(name, composition, slate)?,
        },
        NodeDef::Atmosphere => NodeKind::Atmosphere,
        NodeDef::Tank {
            area_m2,
            height_m,
            initial_level_m,
            temperature_c,
            ambient_exchange_ua_w_per_k,
            // Refused by `validate_node_def`, which runs before this pass; the
            // field exists only so an old spelling fails by name (M15.1).
            retired_ambient_ua_w_per_k: _,
            // Read by `build_boiloff_vents`, which runs after every node exists
            // so a destination declared later in the file resolves — the same
            // reason a column draw and an exchanger coupling are resolved in
            // their own passes rather than here.
            vent_to: _,
            blanket_bar,
            // Read by `resolve_gas_spaces`, once the pipes exist.
            blanket: _,
            composition,
        } => {
            let area = SquareMeter(*area_m2);
            let composition = resolve_composition(name, composition, slate)?;
            // A tank holds a LIQUID, and the two lines below are why the guard
            // is here rather than left to the connected-component check: both
            // `ρ·A·h` and `bottom_pressure`'s `ρgh` read a stored liquid density,
            // and on a gas composition there is none — an inventory and a
            // hydrostatic head computed from a level are not merely inaccurate
            // for a gas, they name nothing. A gas holdup is the capacitive
            // vessel (M5.3), whose state is pressure, not level.
            if composition.phase(slate)? == Phase::Gas {
                return Err(SimError::Scenario(format!(
                    "tank '{name}' holds a gas-phase composition. A tank's inventory \
                     (ρ·A·h) and head (ρgh) are liquid-level quantities; a gas holdup \
                     is a capacitive vessel, whose state is pressure (docs/DESIGN.md §3a)"
                )));
            }
            // m = ρ·A·h, at the density of the tank's own contents — through
            // `TankState::mass_at_level`, the one owner of that product, so a
            // tank declared exactly full holds exactly the capacity its overflow
            // compares against (M23, docs/DESIGN.md §27 fork 4).
            let mut tank = TankState {
                area,
                height: Meter(*height_m),
                mass: Kg(0.0),
                temperature: c_to_k(*temperature_c),
                composition,
                ambient_ua: WattPerKelvin(*ambient_exchange_ua_w_per_k),
                blanket: blanket_bar.map(bar_to_pa),
                gas_space: None,
            };
            tank.mass = tank.mass_at_level(slate, Meter(*initial_level_m));
            NodeKind::Tank(tank)
        }
        // Built with the plant's line flash (`separator_kind`).
        NodeDef::Separator { .. } => {
            return Err(SimError::Scenario(format!(
                "internal: separator '{name}' reached the plain node builder"
            )))
        }
        NodeDef::Vessel {
            volume_m3,
            pressure_bar,
            temperature_c,
            composition,
        } => {
            let composition = resolve_composition(name, composition, slate)?;
            // The mirror of the tank's liquid-only guard, and the other half of
            // the same partition: a holdup is a tank if its state is a level and
            // a vessel if its state is a pressure. `C = V·M̄/(R·T)` is the
            // ideal-gas relation — for an incompressible liquid it is not merely
            // inaccurate, it names nothing, and it would silently produce a
            // capacitance ~5 orders too small and a plant that oscillates.
            if composition.phase(slate)? != Phase::Gas {
                return Err(SimError::Scenario(format!(
                    "vessel '{name}' holds a liquid-phase composition. A vessel's state is \
                     PRESSURE and its capacitance C = V·M̄/(R·T) is the ideal-gas relation; \
                     a liquid holdup is a tank, whose state is level (docs/DESIGN.md §3a)"
                )));
            }
            let mut vessel = VesselState {
                volume: CubicMeter(*volume_m3),
                // Filled in immediately below, from the capacitance this same
                // struct computes. Going through `capacitance` rather than
                // writing `P·V·M̄/(R·T)` out again is what guarantees the vessel's
                // `pressure()` reads back EXACTLY the declared bar figure — and
                // therefore that the accumulation term's `Pⁿ` starts where the
                // file says the plant does.
                mass: Kg(0.0),
                temperature: c_to_k(*temperature_c),
                composition,
            };
            vessel.mass = Kg(bar_to_pa(*pressure_bar).value() * vessel.capacitance(slate));
            NodeKind::Vessel(vessel)
        }
        NodeDef::Pump {
            h0_m,
            a,
            on,
            npsh_required_m,
            gas_fill_time_s,
        } => NodeKind::Pump {
            h0: Meter(*h0_m),
            a: *a,
            on: *on,
            // No scenario key: a lock and a pocket are the engine's to set
            // (M54, §59.2; M55.1, §60.1).
            gas_locked: false,
            gas_pocket: 0.0,
            // The number is checked here; whether the plant can offer the pump
            // any vapour, in `require_gas_fill_time_on_flashing_plant`.
            gas_fill_time: match gas_fill_time_s {
                None => None,
                Some(t) if t.is_finite() && *t > 0.0 => Some(Seconds(*t)),
                Some(t) => {
                    return Err(SimError::Scenario(format!(
                        "pump '{name}' has gas_fill_time_s = {t}, which must be a positive \
                         number of seconds: how long its suction may offer 16.5% vapour \
                         before the gas collected in its impeller locks it \
                         (docs/DESIGN.md §60.1)."
                    )))
                }
            },
            // The number is checked here; whether the plant can give the pump a
            // bubble pressure, and whether it pumps a liquid, once the thermo
            // model and the topology exist (`require_pump_suction_answerable`).
            suction: match npsh_required_m {
                None => None,
                Some(n) if n.is_finite() && *n > 0.0 => Some(PumpSuction {
                    npsh_required: Meter(*n),
                    bubble_pressure: None,
                }),
                Some(n) => {
                    return Err(SimError::Scenario(format!(
                        "pump '{name}' has npsh_required_m = {n}, which must be a positive                          number of metres: the suction head at which the pump has lost 3%                          of its head (docs/DESIGN.md §55)."
                    )))
                }
            },
        },
        // `x_t` is carried through unvalidated HERE and checked in
        // `require_gas_valve_x_t` instead: whether a valve is in gas service is a
        // TOPOLOGICAL fact, and the topology does not exist yet at this point in
        // the load.
        NodeDef::Valve { kv, opening, x_t } => NodeKind::Valve {
            cv_max: kv_to_cv_si(*kv),
            opening: *opening,
            x_t: *x_t,
        },
        NodeDef::ReliefValve {
            kv,
            set_pressure_bar,
            accumulation_bar,
            x_t,
            blowdown_bar,
        } => {
            if !accumulation_bar.is_finite() || *accumulation_bar <= 0.0 {
                return Err(SimError::Scenario(format!(
                    "relief valve '{name}' has accumulation_bar = {accumulation_bar}, which must be \
                     > 0. A zero band makes the opening a STEP in pressure, and a discontinuous \
                     characteristic is exactly what elements.rs promises not to hand the Newton \
                     Jacobian."
                )));
            }
            if !set_pressure_bar.is_finite() || *set_pressure_bar <= 0.0 {
                return Err(SimError::Scenario(format!(
                    "relief valve '{name}' has set_pressure_bar = {set_pressure_bar}; a set pressure \
                     is ABSOLUTE and must be positive."
                )));
            }
            // Service and the vessel behind it are topological facts, checked
            // in `require_blowdown_cushion` once the graph exists; the number's
            // own range is checked here.
            let blowdown = match blowdown_bar {
                None => None,
                Some(b) if b.is_finite() && *b > 0.0 && *b < *set_pressure_bar => {
                    Some(Blowdown {
                        amount: bar_to_pa(*b),
                        lifted: false,
                    })
                }
                Some(b) => {
                    return Err(SimError::Scenario(format!(
                        "relief valve '{name}' has blowdown_bar = {b}, which must be > 0 and                          below its set pressure ({set_pressure_bar} bar): the valve reseats at                          set − blowdown, an ABSOLUTE pressure that must stay positive."
                    )))
                }
            };
            NodeKind::ReliefValve {
                cv_max: kv_to_cv_si(*kv),
                set_pressure: bar_to_pa(*set_pressure_bar),
                accumulation: bar_to_pa(*accumulation_bar),
                x_t: *x_t,
                blowdown,
            }
        }
        NodeDef::CheckValve {
            kv,
            full_open_bar,
            x_t,
        } => {
            if !full_open_bar.is_finite() || *full_open_bar <= 0.0 {
                return Err(SimError::Scenario(format!(
                    "check valve '{name}' has full_open_bar = {full_open_bar}, which must be > 0. \
                     A zero band makes the opening a STEP in the forward drive, and a \
                     discontinuous characteristic is exactly what elements.rs promises not to \
                     hand the Newton Jacobian (docs/DESIGN.md §33)"
                )));
            }
            // Refused where a control valve's is not, because a valve's opening
            // can carry the shut-off and a check valve has no opening to declare:
            // `kv = 0` would be a blind flange wearing a check valve's name.
            if !kv.is_finite() || *kv <= 0.0 {
                return Err(SimError::Scenario(format!(
                    "check valve '{name}' has kv = {kv}, which must be > 0. A check valve \
                     with no flow coefficient passes nothing in either direction"
                )));
            }
            NodeKind::CheckValve {
                cv_max: kv_to_cv_si(*kv),
                full_open: bar_to_pa(*full_open_bar),
                x_t: *x_t,
            }
        }
        NodeDef::Furnace {
            duty_mw,
            coil_heat_capacity_mj_per_k,
            coil_ua_kw_per_k,
            coil_temperature_c,
            flame_temperature_c,
            tube_failure_c,
            tube_rupture_area_cm2,
            fluid_heating_value_mj_per_kg,
            // The coil's cells are nodes of their own (`build_coil_cells`).
            ..
        } => NodeKind::Furnace {
            duty: Watt(*duty_mw * 1e6),
            coil: FurnaceCoil {
                heat_capacity: JPerK(*coil_heat_capacity_mj_per_k * 1e6),
                conductance: WattPerKelvin(*coil_ua_kw_per_k * 1e3),
                temperature: c_to_k(*coil_temperature_c),
            },
            flame_temperature: c_to_k(*flame_temperature_c),
            // The hole is written once the outlet pipe is split (`build_engine`,
            // step 2); intact from load.
            tubes: FurnaceTubes {
                failure_temperature: c_to_k(*tube_failure_c),
                rupture_area: SquareMeter(*tube_rupture_area_cm2 * 1e-4),
                heating_value: JPerKg(*fluid_heating_value_mj_per_kg * 1e6),
                hole: None,
                state: TubeState::Intact,
            },
        },
        NodeDef::Cooler { duty_mw } => NodeKind::Cooler {
            duty: Watt(*duty_mw * 1e6),
        },
        NodeDef::WaterCooler {
            ua_kw_per_k,
            water_inlet_c,
            water_flow_kg_per_s,
        } => NodeKind::WaterCooler {
            ua: WattPerKelvin(*ua_kw_per_k * 1e3),
            water_inlet: c_to_k(*water_inlet_c),
            water_flow: KgPerSec(*water_flow_kg_per_s),
        },
        NodeDef::HeatExchanger => NodeKind::HeatExchanger,
        NodeDef::Junction => NodeKind::Junction,
        NodeDef::Column {
            pressure_bar,
            smearing_k,
            ..
        } => NodeKind::Column {
            pressure: bar_to_pa(*pressure_bar),
            // A temperature WIDTH, so no °C→K offset — a 10 °C ramp is 10 K.
            // Absent means 0, the sharp splitter, which is what every file that
            // omits it has always meant; the `Option` exists so the cascade can
            // refuse a value it would not read (`require_declared_iff_used`).
            smearing: Kelvin(smearing_k.unwrap_or(0.0)),
            // Draws are resolved in a second pass, once every node exists so a
            // draw can name an outlet defined later in the file (like couplings).
            draws: Vec::new(),
            // Filled by the same second pass, which is where the declared-iff-used
            // correspondence against `[fidelity] separation` is enforced.
            cascade: None,
        },
        NodeDef::Reactor { t_set_c, tau_s } => NodeKind::Reactor {
            t_set: c_to_k(*t_set_c),
            tau: Seconds(*tau_s),
        },
        NodeDef::BedReactor {
            bed_heat_capacity_mj_per_k,
            catalyst_volume_m3,
            bed_temperature_c,
            wall_failure_c,
            wall_rupture_area_cm2,
            fluid_heating_value_mj_per_kg,
            wall_fire_share,
            hydrogen_order,
            hydrogen_reference_bar,
            hydrogen_uptake_kg_per_kg,
            hydrogen_gas,
        } => NodeKind::BedReactor {
            // The hydrogen mixed into the oil (M92.2c, docs/DESIGN.md §89.4).
            hydrogen: match (hydrogen_order, hydrogen_reference_bar) {
                (Some(order), Some(reference)) => Some(MixedHydrogen {
                    gas: bed_hydrogen_member(name, hydrogen_gas.as_deref(), slate)?,
                    kinetics: HydrogenKinetics {
                        order: *order,
                        reference_pressure: bar_to_pa(*reference),
                    },
                    uptake: match hydrogen_uptake_kg_per_kg {
                        Some(table) => {
                            Some(hydrogen_consumption("bed reactor", name, table, slate)?.uptake)
                        }
                        None => None,
                    },
                }),
                _ => None,
            },
            bed: CatalystBed {
                heat_capacity: JPerK(*bed_heat_capacity_mj_per_k * 1e6),
                catalyst_volume: CubicMeter(*catalyst_volume_m3),
                temperature: c_to_k(*bed_temperature_c),
            },
            // The hole is written once the outlet pipe is split (`build_engine`,
            // step 2), as a furnace's is; intact from load (M58, §63).
            wall: BedWall {
                failure_temperature: c_to_k(*wall_failure_c),
                rupture_area: SquareMeter(*wall_rupture_area_cm2 * 1e-4),
                heating_value: JPerKg(*fluid_heating_value_mj_per_kg * 1e6),
                fire_share: *wall_fire_share,
                hole: None,
                // Written by `resolve_hydrogen_passes` for a bed whose pass
                // declares a heating value (M59.4, §64.7).
                hydrogen_leak: None,
                state: WallState::Intact,
            },
        },
        // The bed is resolved from its name once every node exists
        // (`resolve_hydrogen_passes`); until then the id names no node.
        NodeDef::BedHydrogen {
            hydrogen_order,
            hydrogen_reference_bar,
            hydrogen_uptake_kg_per_kg,
            ..
        } => NodeKind::BedHydrogen {
            bed: NodeId(u32::MAX),
            kinetics: HydrogenKinetics {
                order: *hydrogen_order,
                reference_pressure: bar_to_pa(*hydrogen_reference_bar),
            },
            consumption: match hydrogen_uptake_kg_per_kg {
                Some(table) => Some(hydrogen_consumption("hydrogen pass", name, table, slate)?),
                None => None,
            },
        },
        NodeDef::Compressor {
            head_kj_per_kg,
            head_curve_kj_per_kg_s2_per_m6,
            polytropic_efficiency,
            on,
            ..
        } => NodeKind::Compressor {
            head: JPerKg(*head_kj_per_kg * 1e3),
            a: *head_curve_kj_per_kg_s2_per_m6 * 1e3,
            polytropic_efficiency: *polytropic_efficiency,
            on: *on,
            // The plant's, not the node's: `guard_compressors`.
            liquid: None,
        },
    })
}

/// Every compressor's liquid protection (M92.4b, docs/DESIGN.md §89.8), on a
/// plant that carries gas and liquid in one stream; its keys refused, by name,
/// on any other, where no liquid can reach one and they would say nothing.
fn guard_compressors(graph: &mut PlantGraph, scenario: &ScenarioFile) -> Result<(), SimError> {
    let mixed = carries_gas_and_liquid(&scenario.fidelity.line_flash);
    for (name, def) in &scenario.nodes {
        let NodeDef::Compressor {
            on_liquid,
            liquid_limit_pct,
            liquid_to_failure_m3,
            ..
        } = def
        else {
            continue;
        };
        let refuse = |why: String| Err(SimError::Scenario(format!("compressor '{name}' {why}")));
        if !mixed {
            for (key, given) in [
                ("on_liquid", on_liquid.is_some()),
                ("liquid_limit_pct", liquid_limit_pct.is_some()),
                ("liquid_to_failure_m3", liquid_to_failure_m3.is_some()),
            ] {
                if given {
                    return refuse(format!(
                        "declares {key}, and no liquid can reach it: only a plant with \
                         line_flash = \"{GAS_AND_LIQUID}\" carries gas and liquid in one \
                         stream (docs/DESIGN.md §89.8)"
                    ));
                }
            }
            continue;
        }
        let trips = match on_liquid.as_deref() {
            None | Some("trip") => true,
            Some("damage") => false,
            Some(other) => {
                return refuse(format!(
                    "has on_liquid = \"{other}\" (valid: \"trip\", \"damage\")"
                ))
            }
        };
        let limit = liquid_limit_pct.map_or(COMPRESSOR_LIQUID_LIMIT, |pct| pct / 100.0);
        if !(limit > 0.0 && limit < 1.0) {
            return refuse(format!(
                "has a liquid_limit_pct of {}: it must be above 0 and below 100",
                limit * 100.0
            ));
        }
        let to_failure = liquid_to_failure_m3.map_or(COMPRESSOR_LIQUID_TO_FAILURE, CubicMeter);
        if !to_failure.is_finite() || to_failure.value() <= 0.0 {
            return refuse(format!(
                "has liquid_to_failure_m3 = {}: it must be finite and > 0",
                to_failure.value()
            ));
        }
        let node = graph
            .find_node(name)
            .ok_or_else(|| SimError::Scenario(format!("compressor '{name}' was not built")))?;
        if let NodeKind::Compressor { liquid, .. } = &mut graph.node_mut(node).kind {
            *liquid = Some(LiquidGuard::new(trips, limit, to_failure));
        }
    }
    Ok(())
}

/// A hydrogen pass's uptake table resolved against the slate (M59.2,
/// docs/DESIGN.md §64.11), or a mixed bed's (M92.2c, §89.4; `who` names
/// which in the refusals), with its refusals:
///
/// - a figure must be finite and >= 0, and the table must not be empty — a
///   table that consumes nothing is no table, and omitting it says that;
/// - it must name a slate component in LIQUID service, a lump the bed's oil
///   can form; hydrogen itself is not formed.
///
/// The figures' ORDER needs the reaction model, built later: `order_uptake`.
fn hydrogen_consumption(
    who: &str,
    name: &str,
    table: &BTreeMap<String, f64>,
    slate: &Slate,
) -> Result<HydrogenConsumption, SimError> {
    if table.is_empty() {
        return Err(SimError::Scenario(format!(
            "{who} '{name}' declares an empty hydrogen_uptake_kg_per_kg: a bed that \
             consumes no hydrogen omits the table (docs/DESIGN.md §64.11)"
        )));
    }
    let mut uptake = vec![0.0; slate.len()];
    for (component, &figure) in table {
        let index = slate.index_of(component).ok_or_else(|| {
            SimError::Scenario(format!(
                "{who} '{name}' declares hydrogen uptake for '{component}', which is not \
                 in the slate"
            ))
        })?;
        if !figure.is_finite() || figure < 0.0 {
            return Err(SimError::Scenario(format!(
                "{who} '{name}' declares {figure} kg of hydrogen per kg of \
                 '{component}' formed: it must be finite and >= 0"
            )));
        }
        let lump = slate.get(index);
        if lump.phase != Phase::Liquid {
            return Err(SimError::Scenario(format!(
                "{who} '{name}' declares hydrogen uptake for '{component}', which is a \
                 gas: the figures are per kilogram of a lump the bed's oil forms \
                 (docs/DESIGN.md §64.11)"
            )));
        }
        uptake[index] = figure;
    }
    Ok(HydrogenConsumption { uptake, rate: 0.0 })
}

/// The gas member a mixed bed reads as its hydrogen (M92.2c, M92.4e;
/// docs/DESIGN.md §89.4, §89.11): the one the bed names, or, naming none, the
/// slate's one gas member. A slate of several must be told apart by the plant:
/// the hydrogen is never a guess.
fn bed_hydrogen_member(
    name: &str,
    declared: Option<&str>,
    slate: &Slate,
) -> Result<usize, SimError> {
    let is_gas = |c: &usize| slate.get(*c).phase == Phase::Gas;
    if let Some(gas) = declared {
        return slate.index_of(gas).filter(is_gas).ok_or_else(|| {
            SimError::Scenario(format!(
                "bed reactor '{name}' names hydrogen_gas = \"{gas}\", which is not a gas \
                 component of the slate (docs/DESIGN.md §89.11)"
            ))
        });
    }
    let gases: Vec<usize> = (0..slate.len()).filter(is_gas).collect();
    match gases[..] {
        [only] => Ok(only),
        _ => Err(SimError::Scenario(format!(
            "bed reactor '{name}' declares no hydrogen_gas on a slate of {} gas components: \
             say which of them is the hydrogen its reaction consumes (docs/DESIGN.md §89.11)",
            gases.len()
        ))),
    }
}

/// Each hydrogen uptake table ordered along the reaction's own paths (M59.3,
/// docs/DESIGN.md §64.12), once the model exists:
///
/// - the model must name its paths (`ReactionModel::paths`): one that names
///   none converts nothing a table could price;
/// - every declared lump must lie on a path — an inert member such as cooling
///   water is never formed, and a figure on it changes nothing;
/// - along every path the figure must not FALL, a lump the table leaves out
///   counting as zero. Mass moves only along paths, so the demand
///   `Σ Δyᵢ · uptakeᵢ` is then a sum of non-negative steps for ANY feed — a
///   second bed fed the first one's products included. M59.2's check ordered
///   only the declared lumps by boiling point, so `{ distillate = 0.020 }`
///   loaded and a bed fed distillate drew negative hydrogen mid-run.
fn order_uptake(
    scenario: &ScenarioFile,
    slate: &Slate,
    reactions: &dyn ReactionModel,
) -> Result<(), SimError> {
    let paths = reactions.paths();
    for (name, def) in &scenario.nodes {
        // A mixed bed's hydrogen is a gas member of its stream (M92.2c,
        // docs/DESIGN.md §89.4): no path may form or crack it, or the
        // consumption step would count that hydrogen twice.
        if let NodeDef::BedReactor {
            hydrogen_order: Some(_),
            hydrogen_gas,
            ..
        } = def
        {
            let gas = bed_hydrogen_member(name, hydrogen_gas.as_deref(), slate)?;
            if paths.iter().any(|&(from, to)| from == gas || to == gas) {
                return Err(SimError::Scenario(format!(
                    "bed reactor '{name}' reads '{}' as its hydrogen, but reactions = \"{}\"                      converts it along a path: the bed's hydrogen is consumed by its uptake                      table alone (docs/DESIGN.md §89.4)",
                    slate.get(gas).name,
                    reactions.name()
                )));
            }
        }
        let (who, table) = match def {
            NodeDef::BedHydrogen {
                hydrogen_uptake_kg_per_kg: Some(table),
                ..
            } => ("hydrogen pass", table),
            NodeDef::BedReactor {
                hydrogen_uptake_kg_per_kg: Some(table),
                ..
            } => ("bed reactor", table),
            _ => continue,
        };
        if paths.is_empty() {
            return Err(SimError::Scenario(format!(
                "{who} '{name}' declares a hydrogen_uptake_kg_per_kg, but reactions = \
                 \"{}\" names no path along which its lumps convert, so the table would change \
                 nothing (docs/DESIGN.md §64.12)",
                reactions.name()
            )));
        }
        for component in table.keys() {
            let on_a_path = slate
                .index_of(component)
                .is_some_and(|i| paths.iter().any(|&(from, to)| from == i || to == i));
            if !on_a_path {
                return Err(SimError::Scenario(format!(
                    "{who} '{name}' declares hydrogen uptake for '{component}', which \
                     reactions = \"{}\" neither forms nor cracks: a figure on an inert member \
                     changes nothing (docs/DESIGN.md §64.12)",
                    reactions.name()
                )));
            }
        }
        let figure = |i: usize| table.get(&slate.get(i).name).copied();
        for &(from, to) in &paths {
            let (heavy, light) = (&slate.get(from).name, &slate.get(to).name);
            let (heavy_figure, light_figure) =
                (figure(from).unwrap_or(0.0), figure(to).unwrap_or(0.0));
            if light_figure < heavy_figure {
                let left_out = if figure(to).is_none() {
                    ", which the table leaves out and so counts as zero,"
                } else {
                    ""
                };
                return Err(SimError::Scenario(format!(
                    "{who} '{name}' declares {light_figure} kg of hydrogen per kg of \
                     '{light}'{left_out} but {heavy_figure} per kg of '{heavy}', which the \
                     reaction cracks into it: the figures must not fall as the lumps get \
                     lighter, or cracking '{heavy}' to '{light}' would give hydrogen back \
                     (docs/DESIGN.md §64.12)"
                )));
            }
        }
    }
    Ok(())
}

/// Resolve each hydrogen pass's `bed` (M59.1, docs/DESIGN.md §64.2) now that
/// every node exists: it must name a `bed_reactor`, and no bed takes two passes.
fn resolve_hydrogen_passes(
    graph: &mut PlantGraph,
    scenario: &ScenarioFile,
) -> Result<(), SimError> {
    let mut taken: BTreeMap<NodeId, String> = BTreeMap::new();
    for (name, def) in &scenario.nodes {
        let NodeDef::BedHydrogen {
            bed,
            fluid_heating_value_mj_per_kg,
            ..
        } = def
        else {
            continue;
        };
        let target = graph.find_node(bed).ok_or_else(|| {
            SimError::Scenario(format!(
                "hydrogen pass '{name}' runs through bed = '{bed}', which is not a node in this \
                 plant"
            ))
        })?;
        if !matches!(graph.node(target).kind, NodeKind::BedReactor { .. }) {
            return Err(SimError::Scenario(format!(
                "hydrogen pass '{name}' runs through bed = '{bed}', which is not a bed_reactor: \
                 a hydrogen pass is the hydrogen stream through a catalyst bed \
                 (docs/DESIGN.md §64.2)"
            )));
        }
        if let Some(other) = taken.insert(target, name.clone()) {
            return Err(SimError::Scenario(format!(
                "bed '{bed}' has two hydrogen passes, '{other}' and '{name}': a bed reads one \
                 hydrogen pressure (docs/DESIGN.md §64.2)"
            )));
        }
        let pass = graph.find_node(name).ok_or_else(|| {
            SimError::Scenario(format!("internal: hydrogen pass '{name}' was not built"))
        })?;
        if let NodeKind::BedHydrogen { bed: slot, .. } = &mut graph.node_mut(pass).kind {
            *slot = target;
        }
        // The wall's hydrogen side (M59.4, docs/DESIGN.md §64.7): its hole is
        // written once the pass's outlet pipe is split, as the oil's is.
        if let (Some(value), NodeKind::BedReactor { wall, .. }) = (
            fluid_heating_value_mj_per_kg,
            &mut graph.node_mut(target).kind,
        ) {
            wall.hydrogen_leak = Some(HydrogenLeak {
                heating_value: JPerKg(*value * 1e6),
                hole: None,
            });
        }
    }
    Ok(())
}

/// Reject node definitions whose numbers are out of physical range, at load
/// rather than at solve.
///
/// Duty is a non-negative MAGNITUDE in both units — direction is the unit's
/// identity, not the sign of its number (see `NodeKind::Cooler`). A negative
/// `furnace` duty used to be the only way to express cooling; now that `cooler`
/// exists it can only be a sign slip, and a silently-chilling furnace is a
/// plausible-looking wrong plant. Rejecting it here is what makes the two-unit
/// design safe rather than merely tidy.
///
/// A tank's `UA` is refused on the same grounds. It is a CONDUCTANCE, not a
/// signed rate: the direction of ambient exchange already comes from
/// `T_AMBIENT − T_tank`, so a negative `UA` does not mean "loses heat" — it
/// inverts the driving force, warming a hot tank further and cooling a cold one,
/// a positive feedback that runs away from ambient instead of towards it.
/// Reject a pipe's `UA` on the same grounds as a tank's, and one sharper one.
///
/// For a tank a negative `UA` inverts the driving force — bad, but the runaway
/// is geometric per tick and bounded by the tick count. For a pipe it lands in
/// an EXPONENT: `exp(−UA/(|ṁ|·cp))` with `UA < 0` is `exp(+x)`, which multiplies
/// the temperature difference from ambient every time the fluid crosses the
/// pipe, and a loop of such pipes diverges to infinity within a few ticks. Same
/// conceptual error, a much shorter fuse.
/// Build a declared pipe as a LEAK PATH: two halves joined by a `Junction`, with
/// a dormant orifice edge from that junction to `atmosphere`.
///
/// **Split at LOAD, not at puncture** (docs/DESIGN.md §3b). Splitting when the
/// damage happens would change the snapshot's shape mid-run, which is a rule-6
/// contract problem for every frontend; splitting at load fixes the topology
/// before tick 0, so a punctured plant and an intact one have the same shape and
/// differ only in one commanded number.
///
/// **Hanging the orifice off an ENDPOINT was not merely inelegant, it was
/// illegal.** `validate_degrees` requires exactly 1-in-1-out of a pump, valve,
/// PSV, furnace, cooler, reactor and exchanger side, so a third edge leaving any
/// of them is a load-time `Err` — and a pipe's upstream endpoint is a pump or a
/// valve constantly (`tank_pump_valve.toml` is nothing but). An endpoint rule
/// would therefore have forbidden leaks on exactly the lines a game most wants
/// to puncture. The midpoint junction has no degree rule on it, and it carries
/// the physically right pressure for a mid-pipe hole into the bargain: neither
/// endpoint's, but the one between them.
///
/// The halves split the length, the elevation and the `UA` evenly and keep the
/// diameter and friction factor, so the two in series are hydraulically the
/// declared pipe: `k ∝ L` adds back to the original, `β = ρ·g·Δz` adds back, and
/// the ambient transform composes over the two halves. **The upstream half keeps
/// the declared NAME** — it is what `PuncturePipe` addresses and where
/// `leak_mass_flow` is reported.
fn split_for_leak(
    graph: &mut PlantGraph,
    nodes: &indexmap::IndexMap<String, NodeDef>,
    def: &PipeDef,
    from: NodeId,
    to: NodeId,
    whole: Pipe,
    atmosphere: &str,
) -> Result<EdgeId, SimError> {
    let vent = graph.find_node(atmosphere).ok_or_else(|| {
        SimError::Scenario(format!(
            "pipe '{}' declares leak_to = '{atmosphere}', which is not a node in this plant",
            def.name
        ))
    })?;
    if !matches!(graph.node(vent).kind, NodeKind::Atmosphere) {
        return Err(SimError::Scenario(format!(
            "pipe '{}' declares leak_to = '{atmosphere}', which is a {:?}, not an atmosphere. \
             A leak vents to the outside world; venting it into the plant would be an \
             ordinary pipe, and the scenario should say so",
            def.name,
            graph.node(vent).kind
        )));
    }
    // A column's DRAW cannot be split, and this refusal is here because the
    // failure it prevents is silent. `network::is_column_draw_edge` recognises a
    // draw by its two endpoints — column at one end, one of that column's
    // declared outlets at the other — and `edge_flows` guards a draw's flow to
    // zero on the strength of it, because a draw's flow is PRESCRIBED
    // (`splitᵢ·ṁ_feed`, written post-sweep) and not pressure-driven at all.
    // Split that edge and neither half matches any more, so the guard silently
    // stops applying and the draw becomes a pressure-driven number that is
    // finite, deterministic, mass-conserving and wrong — DESIGN §5's silent
    // hazard, reached by a scenario line that looks entirely reasonable.
    //
    // **The FEED is admitted (M37).** Until M37 it was refused with the draws, on
    // the claim that a split feed would fail `validate_degrees` anyway. It does
    // not: the column still has one inflow, from the leak junction, and a feed's
    // flow is pressure-driven like any pipe's. Measured on all six plants that
    // feed a column or reactor from a furnace, both fidelities, a hole opened
    // mid-run (docs/DESIGN.md §3b, corrected; §42). Draws are not resolved yet
    // when pipes are split, so a draw is recognised from the column's DECLARED
    // outlets, either way round — a draw may be stored outlet → column.
    for (column, other) in [(from, to), (to, from)] {
        let Some(NodeDef::Column { draws, .. }) = nodes.get(&graph.node(column).name) else {
            continue;
        };
        if draws.iter().any(|d| d.outlet == graph.node(other).name) {
            return Err(SimError::Scenario(format!(
                "pipe '{}' declares a leak path but is a draw of column '{}'. A column's \
                 draw pipes cannot be split: a draw's flow is prescribed by the feed split, \
                 not by pressure, and splitting it would silently turn it into a \
                 pressure-driven flow (docs/DESIGN.md §3b, §5)",
                def.name,
                graph.node(column).name
            )));
        }
    }

    let junction = format!("{}__leak_point", def.name);
    if graph.find_node(&junction).is_some() {
        return Err(SimError::Scenario(format!(
            "pipe '{}' declares a leak path, whose midpoint junction would be named \
             '{junction}' — and this plant already has a node by that name. Rename one",
            def.name
        )));
    }
    let mid = graph.add_node(Node {
        name: junction,
        kind: NodeKind::Junction,
        heat_input: Watt::ZERO,
    });

    // Half a pipe each: k ∝ L and β = ρ·g·Δz both add back to the declared pipe,
    // and UA ∝ exposed area does too.
    let half = |name: String| Pipe {
        name,
        length: Meter(def.length_m / 2.0),
        elevation_change: Meter(def.elevation_change_m / 2.0),
        ambient_ua: WattPerKelvin(def.ambient_exchange_ua_w_per_k / 2.0),
        ..whole.clone()
    };
    let upstream = graph.add_pipe(from, mid, half(def.name.clone()));
    graph.add_pipe(mid, to, half(format!("{}__downstream", def.name)));

    // The orifice runs junction → atmosphere, so positive graph direction is
    // OUTWARD and `leak_mass_flow` needs no sign flip. Its geometry is ZERO on
    // purpose: an orifice has no length to resist with and no bore that means
    // anything (its area is commanded), and `compile_edge` returns before reading
    // either. Should that early return ever be removed, `pipe_resistance` on a
    // zero length and a zero diameter is non-finite and the edge fails loudly at
    // the first solve — which is the point of writing zeros rather than plausible
    // numbers that would quietly become a second resistance in the leak path.
    let orifice = graph.add_pipe(
        mid,
        vent,
        Pipe {
            name: format!("{}__leak", def.name),
            length: Meter(0.0),
            diameter: Meter(0.0),
            elevation_change: Meter(0.0),
            ambient_ua: WattPerKelvin(0.0),
            leak: LeakRole::Orifice {
                area: SquareMeter::ZERO,
            },
            ..whole
        },
    );
    graph.pipe_mut(upstream).leak = LeakRole::Punctureable { orifice };
    Ok(orifice)
}

/// Where a furnace's burn-out hole — or a catalyst bed's wall hole (M58, §63.1)
/// — vents when its outlet pipe declares no `leak_to` (M37, docs/DESIGN.md
/// §42): the plant's first DECLARED atmosphere;
/// else the one the loader creates, under the name the plant's FIRST
/// loader-made atmosphere would have had without it — `boiloff_atmosphere` on a
/// plant whose tanks get boil-off vents, `overflow_atmosphere` on one whose tanks
/// do not, so the vents and overflows built after this find it and reuse it, and
/// a plant keeps ONE outside under the name it always had. `burnout_atmosphere`
/// on a plant with no tank. Created once; a name already taken by a node that is
/// not an atmosphere is refused, as the overflow's is.
fn burnout_atmosphere_for(
    graph: &mut PlantGraph,
    scenario: &ScenarioFile,
    vents_holdups: bool,
) -> Result<String, SimError> {
    if let Some((name, _)) = scenario
        .nodes
        .iter()
        .find(|(_, def)| matches!(def, NodeDef::Atmosphere))
    {
        return Ok(name.clone());
    }
    let has_tanks = scenario
        .nodes
        .values()
        .any(|def| matches!(def, NodeDef::Tank { .. }));
    let name = match (has_tanks, vents_holdups) {
        (true, true) => "boiloff_atmosphere",
        (true, false) => "overflow_atmosphere",
        (false, _) => "burnout_atmosphere",
    };
    match graph.find_node(name) {
        Some(existing) if matches!(graph.node(existing).kind, NodeKind::Atmosphere) => {}
        Some(_) => {
            return Err(SimError::Scenario(format!(
                "this plant has a furnace or a catalyst bed, whose failure hole would vent to \
                 an atmosphere named '{name}' — and the plant already has a node by that name which is not \
                 an atmosphere. Rename it, or declare an atmosphere node and the hole will \
                 use it (docs/DESIGN.md §42)"
            )));
        }
        None => {
            graph.add_node(Node {
                name: name.into(),
                kind: NodeKind::Atmosphere,
                heat_input: Watt::ZERO,
            });
        }
    }
    Ok(name.into())
}

/// Resolve the `[[exchangers]]` table into graph couplings, rejecting every way
/// a pairing can be malformed.
///
/// The checks are not defensive noise — each rules out a plant that would
/// otherwise RUN and report plausible temperatures:
///
/// - **ε outside (0, 1]** transfers more heat than the inlet temperature
///   difference makes available, crossing the outlets. That is a second-law
///   violation the sweep cannot detect locally, since every intermediate number
///   stays finite and positive.
/// - **A side paired twice** would give one node two partners, and the energy
///   sweep's pair merge silently uses whichever coupling it finds first.
/// - **A side paired with itself** makes the exchanger its own upstream.
/// - **An uncoupled `heat_exchanger` node** is not an exchanger at all — it
///   would behave as a plain junction, transferring nothing, which is exactly
///   what a scenario author who forgot the table would fail to notice.
fn build_couplings(graph: &mut PlantGraph, defs: &[ExchangerDef]) -> Result<(), SimError> {
    let mut paired: BTreeMap<NodeId, String> = BTreeMap::new();

    for def in defs {
        if !(def.effectiveness.is_finite() && def.effectiveness > 0.0 && def.effectiveness <= 1.0) {
            return Err(SimError::Scenario(format!(
                "exchanger '{}'/'{}' has effectiveness = {}: it must lie in (0, 1]. \
                 Above 1 the exchanger would transfer more than the inlet \
                 temperature difference allows and cross the outlet temperatures; \
                 0 or less is not an exchanger.",
                def.side_a, def.side_b, def.effectiveness
            )));
        }
        if def.side_a == def.side_b {
            return Err(SimError::Scenario(format!(
                "exchanger pairs '{}' with itself: the two sides must be \
                 different nodes",
                def.side_a
            )));
        }

        let resolve = |name: &str| -> Result<NodeId, SimError> {
            let id = graph.find_node(name).ok_or_else(|| {
                SimError::Scenario(format!("exchanger references unknown node '{name}'"))
            })?;
            if !matches!(graph.node(id).kind, NodeKind::HeatExchanger) {
                return Err(SimError::Scenario(format!(
                    "exchanger side '{name}' is a {:?}, not a heat_exchanger node",
                    graph.node(id).kind
                )));
            }
            Ok(id)
        };
        let side_a = resolve(&def.side_a)?;
        let side_b = resolve(&def.side_b)?;

        for (id, name) in [(side_a, &def.side_a), (side_b, &def.side_b)] {
            if let Some(other) = paired.get(&id) {
                return Err(SimError::Scenario(format!(
                    "exchanger side '{name}' is paired more than once (already \
                     coupled with '{other}'): each side has exactly one partner"
                )));
            }
            paired.insert(id, name.clone());
        }

        graph.add_coupling(HeatExchangerCoupling {
            side_a,
            side_b,
            effectiveness: def.effectiveness,
        });
    }

    // Every side must be in the table: an unpaired one is a silent plain pipe.
    for id in graph.node_ids().collect::<Vec<_>>() {
        if matches!(graph.node(id).kind, NodeKind::HeatExchanger) && !paired.contains_key(&id) {
            return Err(SimError::Scenario(format!(
                "heat_exchanger node '{}' is not paired in any [[exchangers]] \
                 entry: an unpaired side transfers no heat at all and would run \
                 as a plain junction",
                graph.node(id).name
            )));
        }
    }
    Ok(())
}

/// Resolve every `column` node's draws (name → NodeId) and reject every way a
/// draw list can be malformed. Runs after all nodes exist so a draw may name an
/// outlet defined later in the file, exactly like an exchanger coupling.
///
/// Each check rules out a plant that would otherwise load and be wrong:
///
/// - **Fewer than two draws** separates nothing — use a pipe.
/// - **The catch-all convention** — exactly the LAST draw omits `up_to_c`. The
///   heaviest draw is open-topped so every component lands somewhere; if it had a
///   finite top, components above it would be split into no draw and lost, a
///   silent mass leak. Making "which draw is the residue" a syntactic fact keeps
///   conservation a load-time guarantee.
/// - **Cut points strictly increasing** — a flat or inverted cut is an empty or
///   backwards band.
/// - **Distinct outlets** — the engine maps a draw edge to a draw by its outlet,
///   so the mapping has to be one-to-one.
/// - **Outlet is a product store** (tank/sink/atmosphere) — a free node on a draw
///   line puts a prescribed edge back into the Jacobian (unsupported), and a
///   source or column outlet is pressure-fixing but still wrong (vanishes the
///   product, or chains columns the draw write cannot feed); both refused —
///   **or the first pump or cooler of a draw LINE** to one (M62.4b,
///   `resolve_draw_lines`), whose nodes the flow solve pins.
///
/// Under the **cascade** fidelity the boiling-range half of that list is replaced
/// rather than extended: `up_to_c` and `smearing_k` are refused, each draw
/// declares its `stage` and (except the bottoms) its `draw_ratio`, and the column
/// declares a `[cascade]` block. The structural validation of that shape is
/// delegated to `StageCascade::validate` so the loader and the model cannot drift
/// apart; what stays here is what needs the file's vocabulary — which key on which
/// node, and the two scope boundaries (partial condenser, vapour side draw) that
/// have no representation in `core` at all.
fn resolve_column_draws(graph: &mut PlantGraph, scenario: &ScenarioFile) -> Result<(), SimError> {
    let cascade_selected = scenario.fidelity.stage_cascade();
    for (name, def) in &scenario.nodes {
        let NodeDef::Column {
            draws: draw_defs,
            cascade,
            smearing_k,
            pressure_bar,
            ..
        } = def
        else {
            continue;
        };
        if draw_defs.len() < 2 {
            return Err(SimError::Scenario(format!(
                "column '{name}' has {} draw(s): a column needs at least two, else it \
                 separates nothing (use a pipe).",
                draw_defs.len()
            )));
        }
        require_declared_iff_used(name, cascade_selected, draw_defs, cascade, smearing_k)?;

        let last = draw_defs.len() - 1;
        let mut prev_cut = f64::NEG_INFINITY;
        let mut resolved: Vec<ColumnDraw> = Vec::with_capacity(draw_defs.len());
        for (i, d) in draw_defs.iter().enumerate() {
            // Exactly the last draw omits up_to_c — the open catch-all. Under the
            // cascade this whole question is `stage`'s instead, and the stage
            // numbering is checked by `StageCascade::validate` below.
            let upper_cut_c = match (cascade_selected, i == last, d.up_to_c) {
                (true, _, _) => None,
                (false, true, None) => None,
                (false, false, Some(c)) => Some(c),
                (false, true, Some(_)) => {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' draw '{}' is the heaviest (last) draw and must OMIT \
                         up_to_c: it is the catch-all for everything above the last cut, so a \
                         finite top would drop every heavier component.",
                        d.outlet
                    )))
                }
                (false, false, None) => {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' draw '{}' omits up_to_c but is not the last draw: only \
                         the heaviest (last) draw may — every other draw needs a boiling-range top.",
                        d.outlet
                    )))
                }
            };
            if let Some(c) = upper_cut_c {
                let cut_k = c_to_k(c).value();
                if cut_k <= prev_cut {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' draw '{}' has up_to_c = {c} °C, not strictly above the \
                         previous cut: draws must be listed in ascending boiling order.",
                        d.outlet
                    )));
                }
                prev_cut = cut_k;
            }

            if draw_defs[..i].iter().any(|e| e.outlet == d.outlet) {
                return Err(SimError::Scenario(format!(
                    "column '{name}' draws to '{}' more than once: each draw feeds a distinct \
                     product node.",
                    d.outlet
                )));
            }

            let outlet = graph.find_node(&d.outlet).ok_or_else(|| {
                SimError::Scenario(format!(
                    "column '{name}' draw references unknown outlet node '{}'",
                    d.outlet
                ))
            })?;
            // A draw must end at a PRODUCT STORE. "Pressure-fixing" is necessary
            // (a free node would put a prescribed edge in the Jacobian) but NOT
            // sufficient: `fixed_pressure` is also `Some` for a Source and a
            // Column, and both are silently wrong outlets. Drawing to a Source
            // would vanish the product into an infinite supply — mass "conserved"
            // at the boundary, a plant that runs and lies. Drawing to another
            // Column would chain them, and the post-sweep two-pass draw write
            // reads the upstream draw edge before the downstream column's write
            // lands, so the second column silently sees a zero feed and does
            // nothing. Neither is modelled at this fidelity, so the outlet is
            // restricted to the three product-store kinds explicitly.
            match &graph.node(outlet).kind {
                NodeKind::Tank(_) | NodeKind::Sink { .. } | NodeKind::Atmosphere => {}
                // The first node of a draw LINE through pumps and coolers to its
                // store (M62.4b, docs/DESIGN.md §67.13), resolved once the pipes
                // exist (`resolve_draw_lines`).
                NodeKind::Pump { .. } | NodeKind::Cooler { .. } | NodeKind::WaterCooler { .. } => {}
                NodeKind::Source { .. } | NodeKind::Column { .. } => {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' draws to '{}', a source or column. A draw must end at a \
                         product store — a tank, sink, or atmosphere. Drawing to a source vanishes \
                         the product into a supply, and chaining columns is not supported at this \
                         fidelity.",
                        d.outlet
                    )));
                }
                _ => {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' draws to '{}', a free (non-pressure-fixing) node. A draw \
                         line must end at a product store (tank/sink/atmosphere); a valve or \
                         junction on a draw is not supported at this fidelity.",
                        d.outlet
                    )));
                }
            }
            resolved.push(if cascade_selected && d.phase.as_deref() == Some("water") {
                // The condenser's decanted water (M62.5): its stage and ratio
                // are the model's to check, `StageCascade::validate` below.
                ColumnDraw {
                    water: true,
                    ..ColumnDraw::by_stage(outlet, d.stage.unwrap_or(0), d.draw_ratio)
                }
            } else if cascade_selected {
                ColumnDraw::by_stage(outlet, d.stage.unwrap_or(0), d.draw_ratio)
            } else {
                ColumnDraw::by_cut(outlet, upper_cut_c.map(c_to_k))
            });
        }

        let spec = match (cascade_selected, cascade) {
            (true, Some(def)) => {
                // Pumparounds are heat on the stage balances, which only the
                // heat-balance cascade solves; `StageCascade` would read nothing.
                if !def.loops.is_empty() && scenario.fidelity.separation != "heat_balance" {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' declares pumparound loops, but [fidelity] separation \
                         is \"{}\": a loop's liquid joins the stage balances only \
                         separation = \"heat_balance\" solves (docs/DESIGN.md §77.1).",
                        scenario.fidelity.separation
                    )));
                }
                if !def.trays.is_empty() && scenario.fidelity.separation != "heat_balance" {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' declares its trays, but [fidelity] separation is                          \"{}\": a tray's hydraulics are read off the stage loads only                          separation = \"heat_balance\" solves (docs/DESIGN.md §78.2).",
                        scenario.fidelity.separation
                    )));
                }
                if def.holdup.is_some() && scenario.fidelity.separation != "heat_balance" {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' declares holdup, but [fidelity] separation is \
                         \"{}\": the liquid a column holds is integrated on the stage \
                         balances only separation = \"heat_balance\" solves (docs/DESIGN.md \
                         §79.2).",
                        scenario.fidelity.separation
                    )));
                }
                if def.condenser_limit.is_some() && def.holdup.is_none() {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' declares condenser_limit without holdup: its pressure \
                         rises on what its condenser cannot condense into the drum, so only a \
                         column that holds liquid declares one (docs/DESIGN.md §80.1)."
                    )));
                }
                // The condenser (M75.1, docs/DESIGN.md §80.1).
                let condenser = match &def.condenser_limit {
                    None => None,
                    Some(condenser) => {
                        if !condenser.margin.is_finite() || condenser.margin < 0.0 {
                            return Err(SimError::Scenario(format!(
                                "column '{name}' declares condenser_limit.margin = {}: its spare \
                                 capacity over the duty it settles on, finite and not below \
                                 zero (docs/DESIGN.md §80.1).",
                                condenser.margin
                            )));
                        }
                        if !condenser.coolant_c.is_finite() || condenser.coolant_c <= -273.15 {
                            return Err(SimError::Scenario(format!(
                                "column '{name}' declares condenser_limit.coolant_c = {}: its \
                                 coolant's temperature in °C, finite and above absolute zero \
                                 (docs/DESIGN.md §80.1).",
                                condenser.coolant_c
                            )));
                        }
                        if !condenser.overhead_m3.is_finite() || condenser.overhead_m3 <= 0.0 {
                            return Err(SimError::Scenario(format!(
                                "column '{name}' declares condenser_limit.overhead_m3 = {}: the \
                                 vapour space its pressure acts on, finite and above zero \
                                 (docs/DESIGN.md §80.1).",
                                condenser.overhead_m3
                            )));
                        }
                        if let Some(flow) = condenser.water_flow_kg_per_s {
                            if !flow.is_finite() || flow <= 0.0 {
                                return Err(SimError::Scenario(format!(
                                    "column '{name}' declares \
                                     condenser_limit.water_flow_kg_per_s = {flow}: its cooling \
                                     water's flow, finite and above zero — a condenser sized \
                                     on no water condenses nothing (docs/DESIGN.md §86.2)."
                                )));
                            }
                        }
                        let set_pressure = bar_to_pa(*pressure_bar);
                        let overhead_drop = match condenser.overhead_drop_bar {
                            None => None,
                            Some(bar) => {
                                if !bar.is_finite() || bar <= 0.0 {
                                    return Err(SimError::Scenario(format!(
                                        "column '{name}' declares \
                                         condenser_limit.overhead_drop_bar = {bar}: the top's \
                                         pressure over its drum at rest, finite and above zero \
                                         (docs/DESIGN.md §87)."
                                    )));
                                }
                                let design = bar_to_pa(bar);
                                // Read only once its pressure loop is built
                                // at "lumped" (`declare_column_loops`).
                                Some(refinery_core::graph::OverheadDrop {
                                    design,
                                    read: false,
                                })
                            }
                        };
                        // GAME VALUE: the larger of 110 % of the operating
                        // pressure and it plus 25 psi (1.72 bar), the common
                        // design-pressure rule. The operating pressure is the
                        // vessel's, its top's: the drum's set plus the
                        // overhead's drop the file declares (M90.2, DESIGN
                        // §87.2), read or not: the vessel's strength is a
                        // fact of the plant, not of the level it runs at.
                        let top_at_rest = set_pressure.value()
                            + overhead_drop
                                .as_ref()
                                .map_or(0.0, |drop| drop.design.value());
                        let design_pressure = refinery_core::units::Pascal(
                            (1.1 * top_at_rest).max(top_at_rest + 1.72e5),
                        );
                        Some(refinery_core::graph::ColumnCondenser {
                            margin: condenser.margin,
                            coolant: c_to_k(condenser.coolant_c),
                            overhead_volume: CubicMeter(condenser.overhead_m3),
                            set_pressure,
                            design_pressure,
                            // Its valve is a node on the map, resolved once
                            // every node and pipe exists
                            // (`resolve_column_reliefs`, M75.3.2).
                            relief: None,
                            // Likewise (`resolve_make_up_gas`, M94).
                            make_up_gas: None,
                            // Likewise (`resolve_off_gas`, M95.1).
                            off_gas: None,
                            // Running; only a command cuts it (M75.4).
                            coolant_lost: false,
                            // All free, no loop yet: `build_controls` builds
                            // one on it, and declares it (M89.1).
                            free_share: 1.0,
                            declared: refinery_core::traits::ColumnPressureLevel::Limit,
                            water_flow: condenser.water_flow_kg_per_s.map(KgPerSec),
                            overhead_drop,
                        })
                    }
                };
                let holdup = match &def.holdup {
                    None => None,
                    Some(holdup) => {
                        let start_held = match holdup.reboiler.as_str() {
                            "held" => true,
                            "free" => false,
                            other => {
                                return Err(SimError::Scenario(format!(
                                    "column '{name}' declares holdup.reboiler = \"{other}\": \
                                     it is \"held\" (the bottoms holds the base's level, the \
                                     reboiler at its duty) or \"free\" (the reboiler holds the \
                                     base's level) (docs/DESIGN.md §79.1)."
                                )))
                            }
                        };
                        if def.steam.is_some() {
                            return Err(SimError::Scenario(format!(
                                "column '{name}' declares holdup and steam: a column that \
                                 holds liquid is a dry one for now (docs/DESIGN.md §79.2)."
                            )));
                        }
                        if def.reboiler_duty_mw.is_some() {
                            return Err(SimError::Scenario(format!(
                                "column '{name}' declares both reboiler_duty_mw and \
                                 holdup.reboiler: a column that holds liquid says whether its \
                                 reboiler starts held in holdup.reboiler alone, and holds it at \
                                 the duty its first tick settles on (docs/DESIGN.md §79.2)."
                            )));
                        }
                        // The steel (M74.6, docs/DESIGN.md §79.16): derived
                        // from the trays, or the column's whole mass declared.
                        let steel = match (holdup.steel.as_deref(), holdup.steel_t) {
                            (None, None) => None,
                            (Some("derived"), None) => {
                                Some(refinery_core::graph::ColumnSteel::Derived)
                            }
                            (None, Some(tonnes)) if tonnes.is_finite() && tonnes > 0.0 => {
                                Some(refinery_core::graph::ColumnSteel::Declared {
                                    mass: refinery_core::units::Kg(tonnes * 1000.0),
                                })
                            }
                            (None, Some(tonnes)) => {
                                return Err(SimError::Scenario(format!(
                                    "column '{name}' declares holdup.steel_t = {tonnes}: the \
                                     column's whole steel in tonnes, finite and above zero \
                                     (docs/DESIGN.md §79.16)."
                                )))
                            }
                            (Some(_), Some(_)) => {
                                return Err(SimError::Scenario(format!(
                                    "column '{name}' declares both holdup.steel and \
                                     holdup.steel_t: the steel is derived from the trays \
                                     (steel = \"derived\") or its mass declared (steel_t), not \
                                     both (docs/DESIGN.md §79.16)."
                                )))
                            }
                            (Some(other), None) => {
                                return Err(SimError::Scenario(format!(
                                    "column '{name}' declares holdup.steel = \"{other}\": it is \
                                     \"derived\" (from the trays), or the mass is declared as \
                                     steel_t in tonnes (docs/DESIGN.md §79.16)."
                                )))
                            }
                        };
                        let start_empty = match holdup.start.as_deref() {
                            None | Some("running") => false,
                            Some("empty") => true,
                            Some(other) => {
                                return Err(SimError::Scenario(format!(
                                    "column '{name}' declares holdup.start = \"{other}\": it is \
                                     \"running\" (the column starts full of its settled liquid, \
                                     the default) or \"empty\" (docs/DESIGN.md §79.16)."
                                )))
                            }
                        };
                        if start_empty && steel.is_none() {
                            return Err(SimError::Scenario(format!(
                                "column '{name}' declares holdup.start = \"empty\" without its \
                                 steel: a stage holding nothing is solvable only on the heat \
                                 its metal stores — declare steel = \"derived\" or steel_t \
                                 (docs/DESIGN.md §79.16)."
                            )));
                        }
                        Some(Box::new(refinery_core::graph::ColumnHoldup {
                            drum_volume: CubicMeter(holdup.drum_m3),
                            base_volume: CubicMeter(holdup.base_m3),
                            start_held,
                            tick: refinery_core::units::Seconds(scenario.simulation.dt),
                            steel,
                            start_empty,
                            total_reflux: false,
                            slop_drain_shut: false,
                            condenser,
                            state: None,
                        }))
                    }
                };
                if !def.pumparounds.is_empty() && scenario.fidelity.separation != "heat_balance" {
                    return Err(SimError::Scenario(format!(
                        "column '{name}' declares pumparounds, but [fidelity] separation is \
                         \"{}\": a pumparound is heat taken off a stage's energy balance, and \
                         only separation = \"heat_balance\" solves those (docs/DESIGN.md \
                         §65.4). Constant molar overflow would read nothing from it.",
                        scenario.fidelity.separation
                    )));
                }
                let spec = CascadeSpec {
                    stages: def.stages,
                    feed_stage: def.feed_stage,
                    reflux_ratio: def.reflux_ratio,
                    pumparounds: def
                        .pumparounds
                        .iter()
                        .map(|p| refinery_core::graph::Pumparound {
                            stage: p.stage,
                            duty: Watt(p.duty_mw * 1.0e6),
                        })
                        .collect(),
                    // Resolved to its edge once the pipes exist
                    // (`resolve_steam_inlets`).
                    steam: None,
                    reboiler_duty: def.reboiler_duty_mw.map(|mw| Watt(mw * 1.0e6)),
                    // Each loop's line resolved once the pipes exist
                    // (`resolve_loop_lines`, M72.2).
                    loops: def
                        .loops
                        .iter()
                        .map(|l| refinery_core::graph::PumparoundLoop {
                            draw_stage: l.draw_stage,
                            return_stage: l.return_stage,
                            flow: KgPerSec(l.flow_kg_per_s),
                            return_temperature: c_to_k(l.return_temperature_c),
                            cooler_capacity: Watt(l.cooler_capacity_mw * 1.0e6),
                            start_duty: Watt(l.start_duty_mw * 1.0e6),
                            line: Vec::new(),
                            cooler: None,
                        })
                        .collect(),
                    trays: def
                        .trays
                        .iter()
                        .map(|t| refinery_core::graph::TraySection {
                            from: t.from,
                            to: t.to,
                            diameter: Meter(t.diameter_m),
                            spacing: Meter(t.spacing_m),
                            weir_height: Meter(t.weir_height_m),
                            hole_diameter: Meter(t.hole_diameter_m),
                            hole_area_share: t.hole_area_share,
                            downcomer_share: t.downcomer_share,
                            clearance: Meter(t.clearance_m),
                            passes: t.passes,
                        })
                        .collect(),
                    holdup,
                };
                // One source of truth for the cascade's structural rules: the model
                // that has to satisfy them. Duplicating them here would be two
                // rule sets to keep in step, and M7.1's correction 3 is about the
                // opposite hazard — a contract kept only in the OTHER crate. Both
                // are avoided by having the loader call the model's own check and
                // add the file's vocabulary to whatever it says.
                refinery_solvers::StageCascade::validate(&spec, &resolved)
                    .map_err(|e| SimError::Scenario(format!("column '{name}': {e}")))?;
                Some(spec)
            }
            _ => None,
        };

        let col_id = graph.find_node(name).expect("column node was just added");
        if let NodeKind::Column {
            draws,
            cascade: slot,
            ..
        } = &mut graph.node_mut(col_id).kind
        {
            *draws = resolved;
            *slot = spec;
        }
    }
    Ok(())
}

/// Each cascade column's steam inlet, as the edge INTO the column its declared
/// pipe arrives on (M62.6, docs/DESIGN.md §67.18): the pipe itself, or its
/// downstream half where a `leak_to` split it (`split_for_leak`). The file's
/// rules are `validate::require_steam_inlets`'.
fn resolve_steam_inlets(graph: &mut PlantGraph, scenario: &ScenarioFile) -> Result<(), SimError> {
    for (name, def) in &scenario.nodes {
        let NodeDef::Column {
            cascade: Some(cascade),
            ..
        } = def
        else {
            continue;
        };
        let Some(steam) = &cascade.steam else {
            continue;
        };
        let column = graph.find_node(name).ok_or_else(|| {
            SimError::Scenario(format!("internal: column '{name}' was not built"))
        })?;
        let split = format!("{}__downstream", steam.pipe);
        let edge = graph
            .edge_ids()
            .find(|&edge| {
                let pipe = &graph.pipe(edge).name;
                (*pipe == steam.pipe || *pipe == split) && graph.endpoints(edge).1 == column
            })
            .ok_or_else(|| {
                SimError::Scenario(format!(
                    "column '{name}' takes steam by pipe '{}', which does not end at it",
                    steam.pipe
                ))
            })?;
        if let NodeKind::Column {
            cascade: Some(spec),
            ..
        } = &mut graph.node_mut(column).kind
        {
            spec.steam = Some(refinery_core::graph::SteamInlet {
                stage: steam.stage,
                edge,
            });
        }
    }
    Ok(())
}

/// Each column's relief on the map (M75.3.2, docs/DESIGN.md §80.6): the
/// `relief_valve` node `condenser_limit.relief.valve` names, one pipe into it
/// from the column and one out of it to the flare — a `sink` or the
/// atmosphere, whose pressure the valve vents against. The node is the
/// valve's datasheet (`cv_max`, `x_t`, its set and accumulation), copied onto
/// the column, which owns the vent: the node's own law never runs, and both
/// pipes carry the vent, prescribed.
///
/// Refused, each by name: a valve that is no node or no `relief_valve`; a pop
/// valve (`blowdown_bar`, DEFERRED C32); no `x_t`, or one outside (0, 1] — the
/// vent is a vapour; a set above the column's design pressure, the MAWP, or
/// at or below the pressure it runs at; full lift above 110 % of the design
/// pressure, gauge (API RP-520 as Ludwig Vol. 1B Fig. 9.7A states both); a
/// line of any other shape (a leak path on it puts a junction there); a flare
/// at or above the set; a valve two columns name. (A plant with the line
/// flash holds no relief valve at all, refused before this, §58.)
fn resolve_column_reliefs(graph: &mut PlantGraph, scenario: &ScenarioFile) -> Result<(), SimError> {
    let mut claimed: BTreeMap<NodeId, String> = BTreeMap::new();
    for (name, def) in &scenario.nodes {
        let NodeDef::Column {
            cascade: Some(cascade),
            ..
        } = def
        else {
            continue;
        };
        let Some(declared) = cascade
            .condenser_limit
            .as_ref()
            .and_then(|condenser| condenser.relief.as_ref())
        else {
            continue;
        };
        let valve_name = &declared.valve;
        let says = |why: String| {
            SimError::Scenario(format!(
                "column '{name}' declares condenser_limit.relief.valve = '{valve_name}': {why} \
                 (docs/DESIGN.md §80.6)."
            ))
        };
        let column = graph.find_node(name).ok_or_else(|| {
            SimError::Scenario(format!("internal: column '{name}' was not built"))
        })?;
        let condenser = match &graph.node(column).kind {
            NodeKind::Column {
                cascade: Some(spec),
                ..
            } => spec.holdup.as_ref().and_then(|holdup| holdup.condenser),
            _ => None,
        }
        .ok_or_else(|| {
            SimError::Scenario(format!(
                "internal: column '{name}' declares a relief and was built without its condenser"
            ))
        })?;
        let valve = graph
            .find_node(valve_name)
            .ok_or_else(|| says("no node has that name".into()))?;
        let NodeKind::ReliefValve {
            cv_max,
            set_pressure,
            accumulation,
            x_t,
            blowdown,
        } = &graph.node(valve).kind
        else {
            return Err(says(format!(
                "'{valve_name}' is not a `relief_valve`, and a column's relief is one ({:?})",
                graph.node(valve).kind
            )));
        };
        if blowdown.is_some() {
            return Err(says(
                "it declares blowdown_bar, a pop valve, and a column's relief is the \
                 gradual one: a pop needs the overhead's vapour as a stock (DEFERRED C32)"
                    .into(),
            ));
        }
        let x_t = match x_t {
            Some(x_t) if x_t.is_finite() && *x_t > 0.0 && *x_t <= 1.0 => *x_t,
            Some(x_t) => {
                return Err(says(format!(
                    "its x_t = {x_t} is outside (0, 1], the critical pressure-drop ratio"
                )))
            }
            None => {
                return Err(says(
                    "it declares no x_t: what it vents is a vapour, on the ISA gas law, which \
                     reads the critical pressure-drop ratio"
                        .into(),
                ))
            }
        };
        // API RP-520 (Ludwig Vol. 1B Fig. 9.7A): set no higher than the MAWP,
        // full lift — a single valve, not the fire case — no higher than
        // 110 % of it, gauge; the pressure held at 121 % of it past full
        // lift, gauge, the figure's highest level (§80.4). A part in 10⁹ of
        // room, so a set written in bar at the design pressure is at it.
        let atmosphere = refinery_core::units::P_ATM.value();
        let design = condenser.design_pressure.value();
        let gauge = design - atmosphere;
        let set = set_pressure.value();
        let full_lift = set + accumulation.value();
        let room = 1.0e-9 * design;
        if set > design + room {
            return Err(says(format!(
                "its set, {:.5} bar, is above the column's design pressure, {:.5} bar — a \
                 relief is set no higher than the vessel's maximum allowable working \
                 pressure (API RP-520)",
                set / 1e5,
                design / 1e5
            )));
        }
        // The top's pressure at rest: the drum's set and the overhead's
        // declared drop above it (M90.2, DESIGN §87.2).
        let top_at_rest = condenser.set_pressure.value()
            + condenser
                .overhead_drop
                .as_ref()
                .map_or(0.0, |drop| drop.design.value());
        if set <= top_at_rest {
            return Err(says(format!(
                "its set, {:.5} bar, is not above the {:.5} bar the column's top runs at: \
                 it would vent at rest",
                set / 1e5,
                top_at_rest / 1e5
            )));
        }
        if full_lift - atmosphere > 1.10 * gauge + room {
            return Err(says(format!(
                "its full lift, {:.5} bar, is above 110 % of the column's design pressure \
                 (gauge), {:.5} bar — the most a single relief's accumulation reaches (API \
                 RP-520)",
                full_lift / 1e5,
                (atmosphere + 1.10 * gauge) / 1e5
            )));
        }
        let (cv_max, set_pressure, accumulation) = (*cv_max, *set_pressure, *accumulation);
        // The line: one pipe in, from the column; one out, to the flare.
        let incident = graph.incident(valve);
        let into: Vec<_> = incident
            .iter()
            .filter(|(_, _, incoming)| *incoming)
            .collect();
        let out: Vec<_> = incident
            .iter()
            .filter(|(_, _, incoming)| !*incoming)
            .collect();
        let (inlet, outlet, flare) = match (into.as_slice(), out.as_slice()) {
            ([&(inlet, from, _)], [&(outlet, flare, _)]) if from == column => {
                (inlet, outlet, flare)
            }
            _ => {
                return Err(says(
                    "its line is one pipe into it, declared from the column, and one out of \
                     it, declared to the flare — nothing between (a leak path on a pipe puts \
                     a junction there)"
                        .into(),
                ))
            }
        };
        let flare_pressure = match &graph.node(flare).kind {
            NodeKind::Sink { pressure, .. } => pressure.value(),
            NodeKind::Atmosphere => atmosphere,
            other => {
                return Err(says(format!(
                    "its line ends at '{}' ({other:?}); a flare is a `sink` or the atmosphere",
                    graph.node(flare).name
                )))
            }
        };
        if flare_pressure >= set {
            return Err(says(format!(
                "its flare '{}' stands at {:.5} bar, not below its set, {:.5} bar",
                graph.node(flare).name,
                flare_pressure / 1e5,
                set / 1e5
            )));
        }
        if let Some(other) = claimed.insert(valve, name.clone()) {
            return Err(says(format!(
                "column '{other}' names it too; each column has its own relief"
            )));
        }
        let relief = refinery_core::graph::ColumnRelief {
            cv_max,
            x_t,
            set_pressure,
            accumulation,
            ceiling: refinery_core::units::Pascal(atmosphere + 1.21 * gauge),
            flare_pressure: refinery_core::units::Pascal(flare_pressure),
            valve,
            line: [inlet, outlet],
        };
        if let NodeKind::Column {
            cascade: Some(spec),
            ..
        } = &mut graph.node_mut(column).kind
        {
            if let Some(condenser) = spec.holdup.as_mut().and_then(|h| h.condenser.as_mut()) {
                condenser.relief = Some(relief);
            }
        }
    }
    Ok(())
}

/// Each column's make-up gas on the map (M94, docs/DESIGN.md §92): the
/// `check_valve` its supply comes through and the `relief_valve` that vents
/// it, `condenser_limit.make_up_gas` naming both. Each is its own datasheet,
/// copied onto the column, which owns the flows: the nodes' laws never run and
/// all four pipes are prescribed, as a column's relief's are
/// ([`resolve_column_reliefs`]).
///
/// Refused, each by name: a valve that is no node or not of its kind; no
/// `x_t`, or one outside (0, 1]; a vent that pops (`blowdown_bar`, C32); a
/// line of any other shape; a supply that is not one pure gas; a supply at or
/// above the drum's pressure at rest, or at or below nothing; a vent set at or
/// below it or above the column's design pressure, or venting to a pressure at
/// or above its set; a valve named twice.
fn resolve_make_up_gas(
    graph: &mut PlantGraph,
    slate: &Slate,
    scenario: &ScenarioFile,
) -> Result<(), SimError> {
    use refinery_core::graph::{GasValve, MakeUpGas, VentOpening, VentSpring};
    let mut claimed: BTreeMap<NodeId, String> = BTreeMap::new();
    for (name, def) in &scenario.nodes {
        let NodeDef::Column {
            cascade: Some(cascade),
            ..
        } = def
        else {
            continue;
        };
        let Some(declared) = cascade
            .condenser_limit
            .as_ref()
            .and_then(|condenser| condenser.make_up_gas.as_ref())
        else {
            continue;
        };
        let says = |key: &str, valve: &str, why: String| {
            SimError::Scenario(format!(
                "column '{name}' declares condenser_limit.make_up_gas.{key} = '{valve}': {why} \
                 (docs/DESIGN.md §92)."
            ))
        };
        let supply_says = |why: String| says("supply", &declared.supply, why);
        let vent_says = |why: String| says("vent", &declared.vent, why);
        let column = graph.find_node(name).ok_or_else(|| {
            SimError::Scenario(format!("internal: column '{name}' was not built"))
        })?;
        let condenser = match &graph.node(column).kind {
            NodeKind::Column {
                cascade: Some(spec),
                ..
            } => spec.holdup.as_ref().and_then(|holdup| holdup.condenser),
            _ => None,
        }
        .ok_or_else(|| {
            SimError::Scenario(format!(
                "internal: column '{name}' declares make-up gas and was built without its \
                 condenser"
            ))
        })?;
        let bar = |pascal: f64| pascal / 1e5;
        // Both read the drum, which stands at the set at rest.
        let at_rest = condenser.set_pressure.value();

        let supply = graph
            .find_node(&declared.supply)
            .ok_or_else(|| supply_says("no node has that name".into()))?;
        let NodeKind::CheckValve {
            cv_max,
            full_open,
            x_t,
        } = graph.node(supply).kind
        else {
            return Err(supply_says(
                "it is not a `check_valve`, which lets gas in and none back".into(),
            ));
        };
        let supply_x_t = gas_x_t(x_t).map_err(supply_says)?;
        let (into, out) = one_pipe_through(graph, supply)
            .filter(|(_, out)| out.1 == column)
            .ok_or_else(|| {
                supply_says(
                    "its line is one pipe into it, declared from a `source`, and one out of it, \
                     declared to the column — nothing between"
                        .into(),
                )
            })?;
        let NodeKind::Source {
            pressure,
            temperature,
            composition,
        } = &graph.node(into.1).kind
        else {
            return Err(supply_says(format!(
                "its line starts at '{}', which is no `source`",
                graph.node(into.1).name
            )));
        };
        let component = composition
            .fractions()
            .iter()
            .position(|share| *share == 1.0)
            .filter(|&i| slate.get(i).phase == Phase::Gas)
            .ok_or_else(|| {
                supply_says(format!(
                    "its supply '{}' is not one pure gas",
                    graph.node(into.1).name
                ))
            })?;
        // A regulator on the line holds less than the main (M99, §99).
        let regulated = declared.regulated_bar.map(bar_to_pa);
        if let Some(held) = regulated {
            if !(held.value() > 0.0 && held.value() < pressure.value()) {
                return Err(supply_says(format!(
                    "its regulated_bar = {} is not between nothing and the {:.5} bar of '{}', \
                     which the regulator takes it from",
                    bar(held.value()),
                    bar(pressure.value()),
                    graph.node(into.1).name
                )));
            }
        }
        let supply_pressure = regulated.unwrap_or(*pressure);
        if supply_pressure.value() >= at_rest {
            return Err(supply_says(format!(
                "its supply stands at {:.5} bar, not below the {:.5} bar the column's pressure is \
                 held at: it would flow at rest",
                bar(supply_pressure.value()),
                bar(at_rest)
            )));
        }
        let gas_supply = GasValve {
            cv_max,
            x_t: supply_x_t,
            valve: supply,
            line: [into.0, out.0],
        };
        let temperature = *temperature;

        let vent = resolve_drum_vent(
            graph,
            &scenario.controls,
            column,
            &condenser,
            &declared.vent,
            &vent_says,
        )?;
        let spring = match vent.opens {
            VentOpening::Spring {
                set_pressure,
                accumulation,
            } => Some(VentSpring {
                vent_set: set_pressure,
                vent_accumulation: accumulation,
            }),
            VentOpening::Positioned { .. } => {
                let off_gas = cascade
                    .condenser_limit
                    .as_ref()
                    .is_some_and(|condenser| condenser.off_gas.is_some());
                if !off_gas {
                    return Err(vent_says(
                        "it is a control valve, which lets the drum's own vapour go as well: \
                         declare off_gas = { vent } on it (§95), or make it a `relief_valve`"
                            .into(),
                    ));
                }
                None
            }
        };
        for (key, valve, says) in [
            (
                "supply",
                supply,
                &supply_says as &dyn Fn(String) -> SimError,
            ),
            ("vent", vent.vent.valve, &vent_says),
        ] {
            if let Some(other) = claimed.insert(valve, name.clone()) {
                return Err(says(format!(
                    "column '{other}' names it too; each column's {key} is its own"
                )));
            }
        }
        let gas = MakeUpGas {
            component,
            temperature,
            supply_pressure,
            regulated,
            supply: gas_supply,
            full_open,
            vent: vent.vent,
            spring,
            flare_pressure: vent.flare_pressure,
        };
        if let NodeKind::Column {
            cascade: Some(spec),
            ..
        } = &mut graph.node_mut(column).kind
        {
            if let Some(condenser) = spec.holdup.as_mut().and_then(|h| h.condenser.as_mut()) {
                condenser.make_up_gas = Some(gas);
            }
        }
    }
    Ok(())
}

/// Each closed tank's gas on the map (M99, docs/DESIGN.md §99): the two valves
/// `blanket` names, their datasheets and lines copied onto the tank, which owns
/// the flows. What the tank holds is worked out once the thermo model exists
/// ([`fill_gas_spaces`]).
///
/// Refused, each by name: a tank with no `blanket_bar` to start at; a valve
/// that is no `valve`, has no `x_t`, or is another's; a line of any other shape;
/// a supply that is not one pure gas; a vent to anywhere but an `atmosphere` or a
/// `sink`.
fn resolve_gas_spaces(
    graph: &mut PlantGraph,
    slate: &Slate,
    scenario: &ScenarioFile,
) -> Result<(), SimError> {
    use refinery_core::graph::{GasSpace, GasValve};
    for (name, def) in &scenario.nodes {
        let NodeDef::Tank {
            blanket: Some(declared),
            blanket_bar,
            ..
        } = def
        else {
            continue;
        };
        let refuse =
            |why: String| SimError::Scenario(format!("tank '{name}' {why} (docs/DESIGN.md §99)."));
        if blanket_bar.is_none() {
            return Err(refuse(
                "declares blanket and no blanket_bar, the pressure it starts at".into(),
            ));
        }
        let tank = graph
            .find_node(name)
            .ok_or_else(|| SimError::Scenario(format!("internal: tank '{name}' was not built")))?;
        // `valve`'s datasheet, and the far ends of its two pipes.
        let gas_valve = |key: &str, valve: &str| {
            let says = |why: String| {
                SimError::Scenario(format!(
                    "tank '{name}' declares blanket.{key} = '{valve}': {why} (docs/DESIGN.md §99)."
                ))
            };
            let node = graph
                .find_node(valve)
                .ok_or_else(|| says("no node has that name".into()))?;
            let NodeKind::Valve { cv_max, x_t, .. } = graph.node(node).kind else {
                return Err(says("it is not a `valve`".into()));
            };
            if let Some(owner) = graph.gas_valve_owner(node) {
                return Err(says(format!(
                    "'{}' names it too; each one's valves are its own",
                    graph.node(owner).name
                )));
            }
            let x_t = gas_x_t(x_t).map_err(says)?;
            let ((into, from), (out, to)) = one_pipe_through(graph, node)
                .filter(|&((_, from), (_, to))| match key {
                    "supply" => to == tank,
                    _ => from == tank,
                })
                .ok_or_else(|| {
                    says(
                        match key {
                            "supply" => {
                                "its line is one pipe into it, declared from a `source`, and one \
                                 out of it, declared to the tank — nothing between"
                            }
                            _ => {
                                "its line is one pipe into it, declared from the tank, and one \
                                 out of it, declared to an `atmosphere` or a `sink` — nothing \
                                 between"
                            }
                        }
                        .into(),
                    )
                })?;
            Ok((
                GasValve {
                    cv_max,
                    x_t,
                    valve: node,
                    line: [into, out],
                },
                if key == "supply" { from } else { to },
            ))
        };
        let (supply, main) = gas_valve("supply", &declared.supply)?;
        let (vent, flare) = gas_valve("vent", &declared.vent)?;
        let component = match &graph.node(main).kind {
            NodeKind::Source { composition, .. } => composition
                .fractions()
                .iter()
                .position(|share| *share == 1.0)
                .filter(|&i| slate.get(i).phase == Phase::Gas),
            _ => None,
        }
        .ok_or_else(|| {
            refuse(format!(
                "declares blanket.supply = '{}', whose line starts at '{}': it is no `source` of \
                 one pure gas",
                declared.supply,
                graph.node(main).name
            ))
        })?;
        if !matches!(
            graph.node(flare).kind,
            NodeKind::Atmosphere | NodeKind::Sink { .. }
        ) {
            return Err(refuse(format!(
                "declares blanket.vent = '{}', whose line ends at '{}': it is no `atmosphere` or \
                 `sink`",
                declared.vent,
                graph.node(flare).name
            )));
        }
        if let NodeKind::Tank(state) = &mut graph.node_mut(tank).kind {
            state.gas_space = Some(Box::new(GasSpace {
                component,
                mass: Kg(0.0),
                mixture: Composition::pure(slate.len(), component),
                latent: JPerKg(0.0),
                supply,
                vent,
            }));
        }
    }
    Ok(())
}

/// The gas each closed tank holds at its declared pressure (M99, docs/DESIGN.md
/// §99): what is left of `blanket_bar` over the liquid's own vapour pressure.
fn fill_gas_spaces(
    graph: &mut PlantGraph,
    thermo: &dyn ThermoModel,
    slate: &Slate,
) -> Result<(), SimError> {
    use refinery_core::gas_space::settle;
    for node in graph.node_ids().collect::<Vec<_>>() {
        let name = graph.node(node).name.clone();
        let NodeKind::Tank(tank) = &mut graph.node_mut(node).kind else {
            continue;
        };
        let (Some(component), Some(declared)) = (
            tank.gas_space.as_ref().map(|space| space.component),
            tank.blanket,
        ) else {
            continue;
        };
        let refuse =
            |why: String| SimError::Scenario(format!("tank '{name}' {why} (docs/DESIGN.md §99)."));
        let vapour = thermo
            .bubble_pressure(slate, &tank.composition, tank.temperature)
            .map_err(|e| {
                refuse(format!(
                    "declares blanket, whose pressure stands on the liquid's own vapour \
                     pressure, which this plant's thermo model does not give: {e}"
                ))
            })?;
        let gas = declared.value() - vapour.value();
        if gas < 0.0 {
            return Err(refuse(format!(
                "declares blanket_bar = {:.5}, under the {:.5} bar its own liquid makes at {:.2} \
                 K: a closed tank stands no lower",
                declared.value() / 1e5,
                vapour.value() / 1e5,
                tank.temperature.value()
            )));
        }
        // The ideal gas law, by its own one owner: a kilogram's pressure.
        let of_one = tank.gas_pressure(slate, Kg(1.0), slate.get(component).molar_mass.value());
        let mass = Kg(gas / of_one.value());
        let state = settle(slate, thermo, tank, component, mass)?;
        if let Some(space) = tank.gas_space.as_mut() {
            space.mass = mass;
            space.mixture = state.mixture;
            space.latent = state.latent;
        }
        tank.blanket = Some(state.pressure);
    }
    Ok(())
}

/// A reflux drum's vent on the map, `name` (M94, M95.1; docs/DESIGN.md §92,
/// §94): a `relief_valve` off `column` to its flare, or a `valve` whose loop
/// holds the column's pressure (M96.1, §95), its datasheet copied.
/// `says` words a refusal, which names the key it was declared under.
fn resolve_drum_vent(
    graph: &PlantGraph,
    controls: &[ControlDef],
    column: NodeId,
    condenser: &refinery_core::graph::ColumnCondenser,
    name: &str,
    says: &dyn Fn(String) -> SimError,
) -> Result<refinery_core::graph::OffGas, SimError> {
    use refinery_core::graph::VentOpening;
    let bar = |pascal: f64| pascal / 1e5;
    let at_rest = condenser.set_pressure.value();
    let vent = graph
        .find_node(name)
        .ok_or_else(|| says("no node has that name".into()))?;
    // `vent_set`: the drum's pressure it starts to open at.
    let (cv_max, x_t, opens, vent_set) = match &graph.node(vent).kind {
        NodeKind::ReliefValve {
            blowdown: Some(_), ..
        } => {
            return Err(says(
                "it declares blowdown_bar, a pop valve, and the vent opens gradually".into(),
            ))
        }
        NodeKind::ReliefValve {
            cv_max,
            set_pressure,
            accumulation,
            x_t,
            blowdown: None,
        } => (
            *cv_max,
            *x_t,
            VentOpening::Spring {
                set_pressure: *set_pressure,
                accumulation: *accumulation,
            },
            *set_pressure,
        ),
        NodeKind::Valve {
            cv_max,
            opening,
            x_t,
        } => (
            *cv_max,
            *x_t,
            VentOpening::Positioned { opening: *opening },
            controlled_vent_set(controls, name, &graph.node(column).name, *opening, says)?,
        ),
        _ => {
            return Err(says(
                "it is not a `relief_valve`, which opens as the drum's pressure rises, nor a \
                 `valve` a pressure loop drives"
                    .into(),
            ))
        }
    };
    let vent_x_t = gas_x_t(x_t).map_err(says)?;
    let (into, out) = one_pipe_through(graph, vent)
        .filter(|(into, _)| into.1 == column)
        .ok_or_else(|| {
            says(
                "its line is one pipe into it, declared from the column, and one out of it, \
                     declared to the flare — nothing between"
                    .into(),
            )
        })?;
    let flare_pressure = match &graph.node(out.1).kind {
        NodeKind::Sink { pressure, .. } => *pressure,
        NodeKind::Atmosphere => refinery_core::units::P_ATM,
        _ => {
            return Err(says(format!(
                "its line ends at '{}'; a flare is a `sink` or the atmosphere",
                graph.node(out.1).name
            )))
        }
    };
    if vent_set.value() <= at_rest || vent_set.value() > condenser.design_pressure.value() {
        return Err(says(format!(
            "its set, {:.5} bar, is not above the {:.5} bar the column's pressure is held at \
                 and within its design pressure, {:.5} bar",
            bar(vent_set.value()),
            bar(at_rest),
            bar(condenser.design_pressure.value())
        )));
    }
    if flare_pressure.value() >= vent_set.value() {
        return Err(says(format!(
            "its flare '{}' stands at {:.5} bar, not below its set, {:.5} bar",
            graph.node(out.1).name,
            bar(flare_pressure.value()),
            bar(vent_set.value())
        )));
    }
    if condenser.relief.is_some_and(|relief| relief.valve == vent) {
        return Err(says("it is the column's relief valve already".into()));
    }
    Ok(refinery_core::graph::OffGas {
        vent: refinery_core::graph::GasValve {
            cv_max,
            x_t: vent_x_t,
            valve: vent,
            line: [into.0, out.0],
        },
        opens,
        flare_pressure,
    })
}

/// The pressure [Pa] the loop on `vent`, a control valve on `column`'s reflux
/// drum, holds (M96.1, docs/DESIGN.md §95): one loop, on that column's
/// pressure, and the valve shut at load.
fn controlled_vent_set(
    controls: &[ControlDef],
    vent: &str,
    column: &str,
    opening: f64,
    says: &dyn Fn(String) -> SimError,
) -> Result<refinery_core::units::Pascal, SimError> {
    let drives =
        |def: &&ControlDef| matches!(&def.actuator, ActuatorDef::Node(node) if node == vent);
    let Some(def) = controls.iter().find(drives) else {
        return Err(says(format!(
            "it is a control valve that no loop drives, so nothing would open it: declare a \
             [[controls]] loop on '{column}''s pressure with the valve its actuator, or make it \
             a `relief_valve`"
        )));
    };
    if def.measurement.node.as_deref() != Some(column) || def.measurement.variable != "pressure" {
        return Err(says(format!(
            "its loop '{}' does not measure '{column}''s pressure, which is what a drum's vent \
             holds",
            def.name
        )));
    }
    let Some(set) = def.setpoint_bar else {
        return Err(says(format!(
            "its loop '{}' declares no setpoint_bar",
            def.name
        )));
    };
    if opening != 0.0 || def.initial_output.is_some_and(|start| start != 0.0) {
        return Err(says(format!(
            "it starts open (opening = {opening}, its loop '{}''s initial_output = {}); a column \
             starts with all its overhead condensed, so its vent starts shut: write 0 in both",
            def.name,
            def.initial_output.unwrap_or(0.0)
        )));
    }
    Ok(refinery_core::units::Pascal(set * 1e5))
}

/// Each column's off-gas vent on the map (M95.1, docs/DESIGN.md §94),
/// `condenser_limit.off_gas` naming it: checked as a make-up gas's vent is
/// ([`resolve_drum_vent`]), and the same valve where the column declares both.
fn resolve_off_gas(graph: &mut PlantGraph, scenario: &ScenarioFile) -> Result<(), SimError> {
    for (name, def) in &scenario.nodes {
        let NodeDef::Column {
            cascade: Some(cascade),
            ..
        } = def
        else {
            continue;
        };
        let Some(limit) = cascade.condenser_limit.as_ref() else {
            continue;
        };
        let Some(declared) = limit.off_gas.as_ref() else {
            continue;
        };
        let says = |why: String| {
            SimError::Scenario(format!(
                "column '{name}' declares condenser_limit.off_gas.vent = '{}': {why} \
                 (docs/DESIGN.md §94).",
                declared.vent
            ))
        };
        if let Some(gas) = limit.make_up_gas.as_ref() {
            if gas.vent != declared.vent {
                return Err(says(format!(
                    "its make_up_gas names the vent '{}'; a drum has one vent, which carries both",
                    gas.vent
                )));
            }
        }
        let internal = || {
            SimError::Scenario(format!(
                "internal: column '{name}' declares off-gas and was built without its condenser"
            ))
        };
        let column = graph.find_node(name).ok_or_else(internal)?;
        let condenser = match &graph.node(column).kind {
            NodeKind::Column {
                cascade: Some(spec),
                ..
            } => spec.holdup.as_ref().and_then(|holdup| holdup.condenser),
            _ => None,
        }
        .ok_or_else(internal)?;
        let vent = resolve_drum_vent(
            graph,
            &scenario.controls,
            column,
            &condenser,
            &declared.vent,
            &says,
        )?;
        if let NodeKind::Column {
            cascade: Some(spec),
            ..
        } = &mut graph.node_mut(column).kind
        {
            if let Some(condenser) = spec.holdup.as_mut().and_then(|h| h.condenser.as_mut()) {
                condenser.off_gas = Some(vent);
            }
        }
    }
    Ok(())
}

/// A valve's `x_t` where what it passes is a gas: declared, in (0, 1].
fn gas_x_t(x_t: Option<f64>) -> Result<f64, String> {
    match x_t {
        Some(x_t) if x_t.is_finite() && x_t > 0.0 && x_t <= 1.0 => Ok(x_t),
        Some(x_t) => Err(format!(
            "its x_t = {x_t} is outside (0, 1], the critical pressure-drop ratio"
        )),
        None => Err(
            "it declares no x_t: it passes a gas, on the ISA gas law, which reads the \
                     critical pressure-drop ratio"
                .into(),
        ),
    }
}

/// The one pipe into `node` and the one out of it, each with its far end;
/// `None` where it has any others.
#[allow(clippy::type_complexity)]
fn one_pipe_through(
    graph: &PlantGraph,
    node: NodeId,
) -> Option<((EdgeId, NodeId), (EdgeId, NodeId))> {
    let incident = graph.incident(node);
    let mut into = incident.iter().filter(|(_, _, incoming)| *incoming);
    let mut out = incident.iter().filter(|(_, _, incoming)| !*incoming);
    match (into.next(), into.next(), out.next(), out.next()) {
        (Some(&(a, from, _)), None, Some(&(b, to, _)), None) => Some(((a, from), (b, to))),
        _ => None,
    }
}

/// Resolve each pumparound loop into its LINE — the pipes from its column
/// through pumps and one cooler back into the column (M72.2, docs/DESIGN.md
/// §77.2) — and refuse, by name, a line that is not one. Run before the
/// topology is validated, so the walk checks each node's pipes itself: one
/// declared from it, onward. Refused: a line through any other kind (a
/// junction, a valve, a leak path's split, a cooling-water cooler — its duty a
/// result the column cannot hold to a return temperature); a second cooler or
/// none; a line pump declaring `npsh_required_m`, as on a draw line; a line
/// that ends anywhere but its own column.
fn resolve_loop_lines(graph: &mut PlantGraph, scenario: &ScenarioFile) -> Result<(), SimError> {
    for (name, def) in &scenario.nodes {
        let NodeDef::Column {
            cascade: Some(cascade),
            ..
        } = def
        else {
            continue;
        };
        if cascade.loops.is_empty() {
            continue;
        }
        let column = graph.find_node(name).ok_or_else(|| {
            SimError::Scenario(format!("internal: column '{name}' was not built"))
        })?;
        for (index, declared) in cascade.loops.iter().enumerate() {
            let outlet = graph.find_node(&declared.outlet).ok_or_else(|| {
                SimError::Scenario(format!(
                    "column '{name}' pumparound loop references unknown outlet node '{}'",
                    declared.outlet
                ))
            })?;
            let first = graph
                .incident(column)
                .into_iter()
                .find(|&(_, other, incoming)| !incoming && other == outlet)
                .map(|(edge, _, _)| edge)
                .ok_or_else(|| {
                    SimError::Scenario(format!(
                        "column '{name}' pumparound loop to '{}' has no pipe from the column",
                        declared.outlet
                    ))
                })?;
            let mut line = vec![first];
            let mut cooler = None;
            let mut at = outlet;
            loop {
                let here = &graph.node(at).name;
                match &graph.node(at).kind {
                    NodeKind::Pump { suction, .. } => {
                        if suction.is_some() {
                            return Err(SimError::Scenario(format!(
                                "pump '{here}' is on a pumparound loop of column '{name}' and \
                                 declares npsh_required_m: a line pump is pinned at its line's \
                                 pressure, and M50's suction model reads the flow solve's state \
                                 of its inlet (docs/DESIGN.md §67.13, §77.2). Remove the key"
                            )));
                        }
                    }
                    NodeKind::Cooler { .. } => {
                        if cooler.is_some() {
                            return Err(SimError::Scenario(format!(
                                "the pumparound loop of column '{name}' through '{}' has a \
                                 second cooler, '{here}': the column drives one cooler to its \
                                 loop's return temperature (docs/DESIGN.md §77.2)",
                                declared.outlet
                            )));
                        }
                        cooler = Some(at);
                    }
                    NodeKind::WaterCooler { .. } => {
                        return Err(SimError::Scenario(format!(
                            "the pumparound loop of column '{name}' runs through '{here}', a \
                             cooling-water cooler: its duty is a result of its water, so the \
                             loop's return temperature would lag the column's own; a loop's \
                             cooler is a `cooler` the column drives (docs/DESIGN.md §77.2)"
                        )));
                    }
                    NodeKind::Junction if here.ends_with("__leak_point") => {
                        return Err(SimError::Scenario(format!(
                            "a pipe on the pumparound loop of column '{name}' declares a leak \
                             path: a loop's flow is prescribed, and a hole in it would be a \
                             pressure-driven flow off it (docs/DESIGN.md §3b, §77.2)"
                        )));
                    }
                    other => {
                        return Err(SimError::Scenario(format!(
                            "the pumparound loop of column '{name}' runs through '{here}' \
                             ({other:?}): a loop's line holds only pumps and one cooler between \
                             the column and its return (docs/DESIGN.md §77.2)"
                        )));
                    }
                }
                let mut out = graph
                    .incident(at)
                    .into_iter()
                    .filter(|&(_, _, incoming)| !incoming);
                let (edge, next) = match (out.next(), out.next()) {
                    (Some((edge, next, _)), None) => (edge, next),
                    _ => {
                        return Err(SimError::Scenario(format!(
                            "the pumparound loop of column '{name}' does not leave '{here}' by \
                             exactly one pipe declared from it: a loop's pipes run from the \
                             column back to it, each declared from upstream (docs/DESIGN.md \
                             §77.2)"
                        )))
                    }
                };
                line.push(edge);
                if next == column {
                    break;
                }
                if matches!(
                    graph.node(next).kind,
                    NodeKind::Column { .. }
                        | NodeKind::Tank(_)
                        | NodeKind::Sink { .. }
                        | NodeKind::Atmosphere
                        | NodeKind::Source { .. }
                ) || line.len() > graph.edge_ids().count()
                {
                    return Err(SimError::Scenario(format!(
                        "the pumparound loop of column '{name}' through '{}' ends at '{}' \
                         instead of coming back into its column (docs/DESIGN.md §77.2)",
                        declared.outlet,
                        graph.node(next).name
                    )));
                }
                at = next;
            }
            let Some(cooler) = cooler else {
                return Err(SimError::Scenario(format!(
                    "the pumparound loop of column '{name}' through '{}' has no cooler: a loop \
                     returns at its cooler's temperature, and its line needs one `cooler` \
                     (docs/DESIGN.md §77.2)",
                    declared.outlet
                )));
            };
            if let NodeKind::Column {
                cascade: Some(spec),
                ..
            } = &mut graph.node_mut(column).kind
            {
                spec.loops[index].line = line;
                spec.loops[index].cooler = Some(cooler);
            }
        }
    }
    Ok(())
}

/// Resolve every draw whose outlet is not its store into its LINE — the pipes
/// from the column through pumps, coolers and check valves (M86.3,
/// docs/DESIGN.md §84.3), furnaces and catalyst beds (M91.2, §88.2; a bed in
/// its hydrogen loop since M91.3, §88.3) to a product store (M62.4b, §67.13) —
/// and refuse, by name, a line that is not one.
///
/// Each node on a line has one pipe in and one out (`validate_degrees`), each
/// pipe declared from upstream to downstream, so the walk is the outlet pipe of
/// each node in turn. Refused: a line through any other kind (a junction other
/// than a hole's that vents to the outside, a valve); a furnace whose coil has
/// cells; a pipe stored
/// against the flow; a line pump declaring `npsh_required_m`, whose model reads
/// the flow solve's state of its inlet, which a pinned pump has none of. Its gas
/// pocket reads the march's two-phase state (`network::march_draw_lines`).
fn resolve_draw_lines(graph: &mut PlantGraph) -> Result<(), SimError> {
    let is_store = |graph: &PlantGraph, id: NodeId| {
        matches!(
            graph.node(id).kind,
            NodeKind::Tank(_) | NodeKind::Sink { .. } | NodeKind::Atmosphere
        )
    };
    let mut lines: Vec<(NodeId, usize, Vec<EdgeId>)> = Vec::new();
    for column in graph.node_ids().collect::<Vec<_>>() {
        let NodeKind::Column { draws, .. } = &graph.node(column).kind else {
            continue;
        };
        let column_name = &graph.node(column).name;
        for (index, draw) in draws.iter().enumerate() {
            if is_store(graph, draw.outlet) {
                continue;
            }
            let first = graph
                .incident(column)
                .into_iter()
                .find(|&(_, other, incoming)| !incoming && other == draw.outlet)
                .map(|(edge, _, _)| edge)
                .ok_or_else(|| {
                    SimError::Scenario(format!(
                        "column '{column_name}' draw to '{}' has no pipe from the column",
                        graph.node(draw.outlet).name
                    ))
                })?;
            let mut line = vec![first];
            let mut at = draw.outlet;
            loop {
                let name = &graph.node(at).name;
                match &graph.node(at).kind {
                    NodeKind::Pump { suction, .. } => {
                        if suction.is_some() {
                            return Err(SimError::Scenario(format!(
                                "pump '{name}' is on the draw line of column '{column_name}' and \
                                 declares npsh_required_m: a line pump is pinned at its line's \
                                 pressure, and M50's suction model reads the flow solve's state \
                                 of its inlet, which a pinned pump has none of (docs/DESIGN.md \
                                 §67.13). Remove the key"
                            )));
                        }
                    }
                    // A check valve (M86.3, docs/DESIGN.md §84.3): the march
                    // solves its disc's lift at the line's flow, and holds the
                    // line at no flow where nothing reaches the store.
                    NodeKind::Cooler { .. }
                    | NodeKind::WaterCooler { .. }
                    | NodeKind::CheckValve { .. } => {}
                    // A furnace heating the line and a catalyst bed reacting
                    // it, at the draw's flow (M91.2, docs/DESIGN.md §88.2).
                    NodeKind::Furnace { .. } => {}
                    NodeKind::BedReactor { .. } => {}
                    NodeKind::CoilCell { furnace } => {
                        return Err(SimError::Scenario(format!(
                            "furnace '{}' is on the draw line of column '{column_name}' and \
                             declares coil cells: a draw line takes a furnace whose coil is \
                             one cell, not one marched cell by cell (docs/DESIGN.md §88.2). \
                             Remove its coil_cells",
                            graph.node(*furnace).name
                        )));
                    }
                    // A holed pipe's junction (M91.2, docs/DESIGN.md §88.2):
                    // the hole takes its flow off the line at the pressure the
                    // line reaches there, and must vent to the outside — a
                    // pinned pressure, never a holdup the march cannot read.
                    NodeKind::Junction if name.ends_with("__leak_point") => {
                        let vent = graph.line_hole(at).map(|hole| graph.endpoints(hole).1);
                        if !vent.is_some_and(|v| matches!(graph.node(v).kind, NodeKind::Atmosphere))
                        {
                            return Err(SimError::Scenario(format!(
                                "a pipe on the draw line of column '{column_name}' has a hole \
                                 at '{name}' that does not vent to an atmosphere node: a hole \
                                 on a draw line leaks to the outside (docs/DESIGN.md §88.2)"
                            )));
                        }
                    }
                    other => {
                        return Err(SimError::Scenario(format!(
                            "the draw line of column '{column_name}' runs through '{name}' \
                             ({other:?}): a draw line holds only pumps, coolers, check \
                             valves, furnaces and catalyst beds between the column and its \
                             product store (docs/DESIGN.md §67.13, §84.3, §88.2)"
                        )));
                    }
                }
                // Onward by the line's own pipe: a hole leaves its junction
                // too, to an atmosphere — a store — and is never the line.
                let mut out = graph
                    .incident(at)
                    .into_iter()
                    .filter(|&(edge, _, incoming)| {
                        !incoming && !matches!(graph.pipe(edge).leak, LeakRole::Orifice { .. })
                    });
                let (edge, next) = match (out.next(), out.next()) {
                    (Some((edge, next, _)), None) => (edge, next),
                    _ => {
                        return Err(SimError::Scenario(format!(
                            "the draw line of column '{column_name}' does not leave '{name}' by \
                             exactly one pipe declared from it: a draw line's pipes run from the \
                             column to its store, each declared from upstream (docs/DESIGN.md \
                             §67.13)"
                        )))
                    }
                };
                line.push(edge);
                if is_store(graph, next) {
                    break;
                }
                if next == column || line.len() > graph.edge_ids().count() {
                    return Err(SimError::Scenario(format!(
                        "the draw line of column '{column_name}' through '{}' loops back \
                         instead of reaching a product store",
                        graph.node(draw.outlet).name
                    )));
                }
                at = next;
            }
            lines.push((column, index, line));
        }
    }
    for (column, index, line) in lines {
        if let NodeKind::Column { draws, .. } = &mut graph.node_mut(column).kind {
            draws[index].line = line;
        }
    }
    Ok(())
}

/// Build every furnace coil's cells and segments (M62.4c, docs/DESIGN.md
/// §67.14): `coil_cells − 1` cells ahead of the furnace, `{furnace}__cell_k`,
/// joined to each other and to the furnace by `{furnace}__coil_k`, the coil's
/// bore and an equal share of its length each. Returns each celled furnace's
/// first cell, where the pipes declared into the furnace land.
fn build_coil_cells(
    graph: &mut PlantGraph,
    scenario: &ScenarioFile,
    slate: &Slate,
) -> Result<BTreeMap<NodeId, NodeId>, SimError> {
    let mut inlets = BTreeMap::new();
    for (name, def) in &scenario.nodes {
        let NodeDef::Furnace {
            coil_cells: Some(cells),
            coil_length_m: Some(length),
            coil_diameter_m: Some(diameter),
            ..
        } = def
        else {
            continue;
        };
        let furnace = graph.find_node(name).ok_or_else(|| {
            SimError::Scenario(format!("internal: furnace '{name}' was not built"))
        })?;
        let mut chain = Vec::new();
        for k in 1..*cells {
            let cell = format!("{name}__cell_{k}");
            if scenario.nodes.contains_key(&cell) {
                return Err(SimError::Scenario(format!(
                    "furnace '{name}' builds a coil cell named '{cell}', and this plant \
                     already has a node by that name. Rename one"
                )));
            }
            chain.push(graph.add_node(Node {
                name: cell,
                kind: NodeKind::CoilCell { furnace },
                heat_input: Watt::ZERO,
            }));
        }
        chain.push(furnace);
        let segments = (*cells - 1) as f64;
        for (k, pair) in chain.windows(2).enumerate() {
            graph.add_pipe(
                pair[0],
                pair[1],
                Pipe {
                    name: format!("{name}__coil_{}", k + 1),
                    length: Meter(length / segments),
                    diameter: Meter(*diameter),
                    friction_factor: default_friction_factor(),
                    elevation_change: Meter(0.0),
                    leak: LeakRole::None,
                    ambient_ua: WattPerKelvin(0.0),
                    stream: Stream::stagnant(slate.len(), T_AMBIENT, P_ATM),
                },
            );
        }
        inlets.insert(furnace, chain[0]);
    }
    Ok(inlets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use refinery_core::units::Pascal;

    /// **The two instances one key builds are one model** (M92.1,
    /// docs/DESIGN.md §89.1): the engine's line flash and the flow solver's
    /// are each built from the file's dissolving laws, and answer the same
    /// question with the same bits.
    #[test]
    fn the_engines_and_the_solvers_gas_flash_agree_to_the_bit() {
        let file = crate::load_str(
            r#"
[meta]
name = "two_instances"
description = "Two instances of one line flash."
[simulation]
dt = 0.5
[fidelity]
flow = "newton"
thermo = "trouton"
line_flash = "equilibrium_with_gases"
[[components]]
name = "gas_oil"
tb_c = 380.0
molar_mass_kg_per_mol = 0.30
density_kg_per_m3 = 900.0
cp_j_per_kg_k = 2400.0
[[components.gas_solubility]]
gas = "hydrogen"
stand_in = "n-eicosane"
a_mpa = 117.55717829642199
b_mpa = 97.048355832363995
c_mpa_per_k = -0.37114383527897199
held_above_c = 150.05
[[components]]
name = "hydrogen"
phase = "gas"
tb_c = -252.87
molar_mass_kg_per_mol = 0.002016
cp_j_per_kg_k = 14300.0
[nodes.a]
type = "source"
pressure_bar = 150.0
temperature_c = 66.0
composition = { gas_oil = 1.0 }
[nodes.b]
type = "sink"
pressure_bar = 140.0
temperature_c = 66.0
composition = { gas_oil = 1.0 }
[[pipes]]
name = "line"
from = "a"
to = "b"
length_m = 10.0
diameter_m = 0.1
"#,
        )
        .unwrap();
        let slate = build_slate(&file.components).unwrap();
        let engines = select_line_flash(&file.fidelity.line_flash, &file, &slate).unwrap();
        let solvers = select_line_flash(&file.fidelity.line_flash, &file, &slate).unwrap();
        let thermo = select_thermo(&file.fidelity.thermo).unwrap();
        let enthalpy = select_enthalpy(&file.fidelity.heat_capacity).unwrap();
        let mixed = Composition::from_weights(&[0.9, 0.1]).unwrap();
        for (kelvin, pascal) in [(338.15, 150e5), (668.15, 150e5), (500.0, 20e5)] {
            let ask = |model: &dyn LineFlashModel| {
                (
                    model
                        .settle(
                            &slate,
                            &mixed,
                            Kelvin(kelvin),
                            Pascal(pascal),
                            thermo.as_ref(),
                            enthalpy.as_ref(),
                        )
                        .unwrap(),
                    model
                        .density(
                            &slate,
                            &mixed,
                            Kelvin(kelvin),
                            Pascal(pascal),
                            thermo.as_ref(),
                            enthalpy.as_ref(),
                        )
                        .unwrap(),
                )
            };
            let (engine, solver) = (ask(engines.as_ref()), ask(solvers.as_ref()));
            assert_eq!(engine, solver);
            // The laws reached the model: with them some hydrogen dissolves,
            // so less of the stream is vapour than with a gas that never does.
            let lawless = refinery_solvers::EquilibriumWithGases::new(Vec::new()).unwrap();
            let without = ask(&lawless).0.vapour.unwrap().mass_fraction;
            let with = engine.0.vapour.unwrap().mass_fraction;
            assert!(with < without, "{with} with the laws, {without} without");
        }
    }
}
