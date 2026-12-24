//! M92.4c — a cooler on a line of gas and liquid (docs/DESIGN.md §89.9): an
//! effluent of hydrogen, vaporised oil and liquid oil at 340 °C and 150 bar,
//! cooled by a fixed duty or by cooling water, the oil condensing out of the
//! hydrogen as it falls.

use refinery_core::graph::NodeKind;
use refinery_core::snapshot::{EdgeSnapshot, NodeSnapshot, Snapshot};

const CP: [f64; 3] = [2500.0, 2400.0, 14300.0];
/// Water's own [J/(kg·K)], as the engine's cooling water.
const WATER_CP: f64 = 4186.0;

/// The effluent through `coolers` (name, TOML body), one after another, into a
/// letdown valve. The pipes are short and
/// wide, so every cooler stands at nearly one pressure.
fn plant(solver: &str, coolers: &[(String, String)]) -> String {
    let slate = crate::gas_liquid_furnace::SLATE;
    let mut src = format!(
        r#"
[meta]
name = "mixed_cooler"
description = "Hydrogen and oil cooled together (M92.4c)."

[simulation]
dt = 0.5

[fidelity]
flow = "{solver}"
thermo = "trouton"
line_flash = "equilibrium_with_gases"
{slate}
[nodes.oil]
type = "source"
pressure_bar = 150.0
temperature_c = 340.0
composition = {{ diesel = 0.4, gas_oil = 0.6 }}

[nodes.hydrogen]
type = "source"
pressure_bar = 150.0
temperature_c = 340.0
composition = {{ hydrogen = 1.0 }}

[nodes.effluent]
type = "junction"

[nodes.letdown]
type = "valve"
kv = 60.0
opening = 0.5

[nodes.product]
type = "sink"
pressure_bar = 120.0
temperature_c = 50.0
composition = {{ gas_oil = 1.0 }}

[[pipes]]
name = "product_line"
from = "letdown"
to = "product"
length_m = 20.0
diameter_m = 0.15

[[pipes]]
name = "oil_line"
from = "oil"
to = "effluent"
length_m = 20.0
diameter_m = 0.10

[[pipes]]
name = "hydrogen_line"
from = "hydrogen"
to = "effluent"
length_m = 20.0
diameter_m = 0.08
"#
    );
    let mut from = "effluent".to_string();
    for (name, body) in coolers {
        src += &format!("\n[nodes.{name}]\n{body}\n");
        src += &pipe(&format!("to_{name}"), &from, name);
        from.clone_from(name);
    }
    src + &pipe("cooled", &from, "letdown")
}

fn pipe(name: &str, from: &str, to: &str) -> String {
    format!(
        "\n[[pipes]]\nname = \"{name}\"\nfrom = \"{from}\"\nto = \"{to}\"\nlength_m = 1.0\n\
         diameter_m = 0.4\n"
    )
}

fn by_water(ua: f64, water: f64) -> Vec<(String, String)> {
    let body = format!(
        "type = \"water_cooler\"\nua_kw_per_k = {ua}\nwater_inlet_c = 25.0\n\
         water_flow_kg_per_s = {water}"
    );
    vec![("cooler".into(), body)]
}

fn run(src: &str) -> Snapshot {
    let file = refinery_scenarios::load_str(src).unwrap();
    let mut engine = refinery_scenarios::build_engine(&file).unwrap();
    for t in 0..40 {
        engine.tick().unwrap_or_else(|e| panic!("tick {t}: {e}"));
    }
    engine.snapshot()
}

fn node<'a>(s: &'a Snapshot, name: &str) -> &'a NodeSnapshot {
    s.nodes.iter().find(|n| n.name == name).unwrap()
}

fn edge<'a>(s: &'a Snapshot, name: &str) -> &'a EdgeSnapshot {
    s.edges.iter().find(|e| e.name == name).unwrap()
}

/// What a stream leaving `name` by `pipe` carries [J/kg], over the liquid at
/// 0 K: its sensible heat and its vapour's latent heat.
fn heat(s: &Snapshot, name: &str, pipe: &str) -> f64 {
    let stream = &edge(s, pipe).stream;
    let cp: f64 = stream
        .composition
        .fractions()
        .iter()
        .zip(CP)
        .map(|(x, c)| x * c)
        .sum();
    cp * node(s, name).temperature_k + stream.latent.map_or(0.0, |l| l.value())
}

/// The water cooler's duty [W], its water's outlet [K], and the stream's
/// temperature [K] after it — once its books are checked: what the stream lost
/// is what the water took, less the friction heat of the pipe before it. On the
/// flow that ENTERS the cooler, as its heat balance is: the flow that leaves
/// differs by the flow solver's own tolerance, 4 parts in 10⁹ here.
fn cooled(s: &Snapshot) -> (f64, f64, f64) {
    let cooler = node(s, "cooler");
    let duty = cooler.water_cooler.as_ref().unwrap().duty_w;
    let outlet = cooler.water_cooler.as_ref().unwrap().water_outlet_k;
    let mass = edge(s, "to_cooler").stream.mass_flow.value();
    assert!(mass > 5.0, "{mass} kg/s");
    let lost = mass * (heat(s, "effluent", "to_cooler") - heat(s, "cooler", "cooled"))
        + edge(s, "to_cooler").dissipation_w;
    assert!(
        (lost - duty).abs() < 1e-12 * duty,
        "lost {lost}, took {duty}"
    );
    let NodeKind::WaterCooler { water_flow, .. } = &node(s, "cooler").kind else {
        panic!("not a water cooler")
    };
    let rise = duty / (water_flow.value() * WATER_CP);
    assert!((outlet - 298.15 - rise).abs() < 1e-6, "{outlet} {rise}");
    (duty, outlet, cooler.temperature_k)
}

/// **The water cooler's rating, by ten coolers in series.** The same effluent
/// gives a tenth of the water cooler's duty to each of ten coolers of a FIXED
/// duty, which know nothing of water or of areas: their temperatures are the
/// stream's own condensing curve. Each tenth over its log-mean difference to
/// the water, the ten summed, is the conductance the water cooler was given.
fn the_rating(solver: &str) {
    let ua = 60.0;
    let s = run(&plant(solver, &by_water(ua, 100.0)));
    let (duty, water_outlet, cold) = cooled(&s);
    let (before, after) = (
        node(&s, "effluent").vapour_fraction.unwrap(),
        node(&s, "cooler").vapour_fraction.unwrap(),
    );
    assert!(before > after + 0.03, "nothing condensed: {before} {after}");
    let mass = edge(&s, "cooled").stream.mass_flow.value();
    let tenth = duty / 10.0;
    let fixed: Vec<_> = (1..=10)
        .map(|i| {
            let body = format!("type = \"cooler\"\nduty_mw = {}", tenth / 1e6);
            (format!("step_{i}"), body)
        })
        .collect();
    let t = run(&plant(solver, &fixed));
    let apart = edge(&t, "cooled").stream.mass_flow.value() / mass - 1.0;
    assert!(apart.abs() < 2e-3, "the two plants flow {apart} apart");
    assert!((node(&t, "step_10").temperature_k - cold).abs() < 0.3);
    let mut hot = node(&t, "effluent").temperature_k;
    let mut water = water_outlet;
    let mut area = 0.0;
    for i in 1..=10 {
        let next = node(&t, &format!("step_{i}")).temperature_k;
        let next_water = water - (water_outlet - 298.15) / 10.0;
        let (a, b) = (hot - water, next - next_water);
        area += tenth / ((a - b) / (a / b).ln());
        (hot, water) = (next, next_water);
    }
    assert!(
        (area / (ua * 1e3) - 1.0).abs() < 5e-5,
        "{solver}: {area} W/K"
    );
}

#[test]
fn a_water_cooler_condenses_oil_out_of_hydrogen_newton() {
    the_rating("newton");
}

#[test]
fn a_water_cooler_condenses_oil_out_of_hydrogen_simple() {
    the_rating("simple");
}

/// More water or more area cools further, never past the water's own inlet.
#[test]
fn no_cooler_passes_its_water() {
    let mut last = f64::INFINITY;
    for (ua, water) in [(20.0, 100.0), (60.0, 100.0), (60.0, 200.0), (5000.0, 200.0)] {
        let (_, outlet, cold) = cooled(&run(&plant("newton", &by_water(ua, water))));
        assert!(cold < last && cold > 298.15, "{ua} {water}: {cold} K");
        assert!(outlet < 373.15);
        last = cold;
    }
    assert!(last < 299.15, "a vast cooler ends at its water: {last} K");
}
