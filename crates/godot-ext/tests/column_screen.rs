//! Gates for the column screen's scripted timelines (M60.4, `demo/column.gd`).
//!
//! As `furnace_screen.rs` does for the furnace screen: the scene is
//! demonstrated, not gated, but the story its `--auto` runs tell is — these
//! tests send the scene's own command text through the same [`Session`] the
//! gdext binding forwards to, at the ticks of its `TIMELINES`, and pin what each
//! step is there to show. The plants' physics is gated in
//! `crates/scenarios/tests` (`crude_unit.rs`, `heat_balance_column.rs`); these
//! tests own only the timelines.
//!
//! **The command text is the scene's**: Godot's `JSON.stringify` sorts the keys
//! and writes every number as a float, ids cast to int by the scene.

use refinery_godot_ext::bridge::Session;
use serde_json::Value;

fn scenario_src(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scenarios")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// A loaded session and the ids the scene resolves at load.
struct Screen {
    session: Session,
    furnace: i64,
    column: i64,
    feed_pipe: i64,
}

impl Screen {
    /// `_load`'s resolution: a name missing from the plant halts the scene.
    fn load(scenario: &str, furnace: &str, feed_pipe: &str, draws: &[&str]) -> Self {
        let mut session = Session::default();
        assert_eq!(session.load_scenario(&scenario_src(scenario)), "null");
        let furnace = session.node_id(furnace);
        let column = session.node_id("column");
        let feed_pipe = session.edge_id(feed_pipe);
        assert!(
            furnace >= 0 && column >= 0 && feed_pipe >= 0,
            "{scenario}: names"
        );
        for draw in draws {
            assert!(session.edge_id(draw) >= 0, "{scenario} has no draw {draw}");
        }
        Screen {
            session,
            furnace,
            column,
            feed_pipe,
        }
    }

    fn run_to(&mut self, tick: i64) {
        while self.session.tick_index() < tick {
            assert_eq!(
                self.session.tick(),
                "null",
                "tick {}",
                self.session.tick_index() + 1
            );
        }
    }

    fn send(&mut self, json: &str) {
        assert_eq!(self.session.apply_command_json(json), "null", "{json}");
    }

    fn snapshot(&self) -> Value {
        serde_json::from_str(&self.session.snapshot_json()).unwrap()
    }

    fn column_node(&self) -> Value {
        self.snapshot()["nodes"][self.column as usize].clone()
    }

    /// (feed °C, flash share, reflux ran, condenser MW, reboiler MW)
    fn reading(&self) -> (f64, f64, f64, f64, f64) {
        let snapshot = self.snapshot();
        let column = &snapshot["nodes"][self.column as usize];
        let feed = snapshot["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"].as_i64() == Some(self.feed_pipe))
            .unwrap()["stream"]["temperature"]
            .as_f64()
            .unwrap();
        let op = &column["column_operation"];
        (
            feed - 273.15,
            op["feed_vapour_fraction"].as_f64().unwrap(),
            op["reflux_ratio"].as_f64().unwrap(),
            column["column_duty"]["condenser_w"].as_f64().unwrap() / 1e6,
            column["column_duty"]["reboiler_w"].as_f64().unwrap() / 1e6,
        )
    }
}

/// **The crude unit** (`AUTO_CRUDE`): the furnace up to 30 MW at 600 heats the
/// feed and flashes more of it; the reflux down to 1.5 at 1 500 (where M60's
/// solve halted; Newton runs it, DESIGN §66.7) and the pumparounds to 150 % at
/// 2 400 are run as set; the column publishes ten stage temperatures rising
/// down the column.
#[test]
fn slow_the_crude_unit_timeline() {
    let mut screen = Screen::load(
        "crude_unit.toml",
        "furnace",
        "transfer_line",
        &[
            "naphtha_draw",
            "kerosene_draw",
            "diesel_draw",
            "gas_oil_draw",
            "residue_draw",
        ],
    );
    screen.run_to(600);
    let (feed, flash, reflux, _, _) = screen.reading();
    assert!((350.0..362.0).contains(&feed), "{feed}");
    assert_eq!(reflux, 4.0);
    let stages: Vec<f64> = screen.column_node()["column_operation"]["stage_temperatures_k"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_f64().unwrap())
        .collect();
    assert_eq!(stages.len(), 10);
    assert!(stages.windows(2).all(|w| w[1] > w[0]), "{stages:?}");

    let furnace = screen.furnace;
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":30000000.0,"node":{furnace}}}"#
    ));
    screen.run_to(1500);
    let (hotter, more, _, _, _) = screen.reading();
    assert!(hotter > feed + 10.0, "{hotter} after {feed}");
    assert!(more > flash, "{more} after {flash}");

    let column = screen.column;
    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":1.5}}"#
    ));
    screen.run_to(2400);
    assert_eq!(screen.reading().2, 1.5);

    for (i, mw) in [15.0, 15.0, 10.0].iter().enumerate() {
        screen.send(&format!(
            r#"{{"cmd":"set_pumparound_duty","duty":{:.1},"node":{column},"pumparound":{i}}}"#,
            mw * 1.5e6
        ));
    }
    screen.run_to(3300);
    assert_eq!(screen.reading().2, 1.5);
}

/// **The hot-feed column past its limit** (`AUTO_HOT`): the furnace to 70 MW
/// at 600 and to 110 MW at 1 500 runs the reflux up past its setting of 2;
/// the setting dropped to 0 at 2 400 changes nothing — the column runs at what
/// the floor needs.
#[test]
fn the_hot_feed_timeline() {
    let mut screen = Screen::load(
        "crude_column_hot_feed.toml",
        "preheater",
        "hot_feed_line__downstream",
        &["naphtha_draw", "distillate_draw", "bottoms_draw"],
    );
    let (furnace, column) = (screen.furnace, screen.column);
    screen.run_to(600);
    assert_eq!(screen.reading().2, 2.0);
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":70000000.0,"node":{furnace}}}"#
    ));
    screen.run_to(1500);
    let at_70 = screen.reading();
    assert!(at_70.2 > 2.0, "{at_70:?}");
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":110000000.0,"node":{furnace}}}"#
    ));
    screen.run_to(2400);
    let at_110 = screen.reading();
    assert!(at_110.2 > at_70.2 + 1.0, "{at_110:?} after {at_70:?}");
    assert!(at_110.3 > at_70.3 + 10.0, "the condenser carries the heat");
    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":0.0}}"#
    ));
    screen.run_to(3000);
    let floor = screen.reading();
    assert!(
        (floor.2 - at_110.2).abs() < 1e-3 * at_110.2,
        "set to 0, ran at {} where the floor needs {}",
        floor.2,
        at_110.2
    );
}

/// **The overheated column** (`AUTO_OVERHEATED`): running above its setting of
/// 2 from the start; set to 8 at 600, above what its floor needs, it runs as
/// set.
#[test]
fn the_overheated_timeline() {
    let mut screen = Screen::load(
        "crude_column_overheated.toml",
        "preheater",
        "hot_feed_line__downstream",
        &["naphtha_draw", "distillate_draw", "bottoms_draw"],
    );
    let column = screen.column;
    screen.run_to(600);
    assert!(screen.reading().2 > 3.0, "{:?}", screen.reading());
    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":8.0}}"#
    ));
    screen.run_to(1200);
    assert_eq!(screen.reading().2, 8.0);
}

/// **The stripped crude unit** (`AUTO_STRIPPED`, M64.4): its reboiler held at
/// zero, the reflux a result. The steam valve wide open at 600 strips the
/// bottom cooler; the pumparounds to 8 MW each at 1 500 take heat off the trays
/// and the reflux and the condenser fall; the furnace to 65 MW at 2 400 flashes
/// more of the feed and the reflux rises again; the pumparounds to 12 MW each at
/// 3 300 run (M67.4; the scene's 3 400 furnace press is held by its region and
/// sends nothing). The reboiler stays at zero throughout.
#[test]
fn slow_the_stripped_timeline() {
    let mut screen = Screen::load(
        "crude_unit_stripped.toml",
        "furnace",
        "transfer_line",
        &[
            "naphtha_suction",
            "water_draw",
            "kerosene_suction",
            "diesel_suction",
            "gas_oil_suction",
            "residue_suction",
        ],
    );
    let steam_valve = screen.session.node_id("steam_valve");
    let steam_pipe = screen.session.edge_id("stripping_steam");
    assert!(steam_valve >= 0 && steam_pipe >= 0, "the steam's names");
    // (bottom stage °C, steam kg/s)
    let stripping = |screen: &Screen| {
        let snapshot = screen.snapshot();
        let stages = snapshot["nodes"][screen.column as usize]["column_operation"]
            ["stage_temperatures_k"]
            .as_array()
            .unwrap()
            .clone();
        let steam = snapshot["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"].as_i64() == Some(steam_pipe))
            .unwrap()["stream"]["mass_flow"]
            .as_f64()
            .unwrap();
        (stages.last().unwrap().as_f64().unwrap() - 273.15, steam)
    };
    let (furnace, column) = (screen.furnace, screen.column);

    screen.run_to(600);
    let start = screen.reading();
    assert_eq!(start.4, 0.0, "the reboiler held at zero");
    assert!((start.2 - 3.460).abs() < 1e-3, "{start:?}");
    let (bottom, steam) = stripping(&screen);
    assert!((bottom - 363.63).abs() < 0.05, "{bottom}");

    screen.send(&format!(
        r#"{{"cmd":"set_valve_opening","node":{steam_valve},"opening":1.0}}"#
    ));
    screen.run_to(1500);
    let (stripped, more_steam) = stripping(&screen);
    assert!(more_steam > 2.0 * steam, "{more_steam} after {steam}");
    assert!(stripped < bottom - 8.0, "{stripped} after {bottom}");
    let steamed = screen.reading();
    assert_eq!(steamed.4, 0.0);

    for i in 0..3 {
        screen.send(&format!(
            r#"{{"cmd":"set_pumparound_duty","duty":8000000.0,"node":{column},"pumparound":{i}}}"#
        ));
    }
    screen.run_to(2400);
    let cooled = screen.reading();
    assert!(cooled.2 < steamed.2 - 1.5, "{cooled:?} after {steamed:?}");
    assert!(cooled.3 < steamed.3 - 15.0, "the condenser carries less");
    assert_eq!(cooled.4, 0.0);

    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":65000000.0,"node":{furnace}}}"#
    ));
    screen.run_to(3300);
    let fired = screen.reading();
    assert!(
        fired.1 > cooled.1 && fired.0 > cooled.0 + 5.0,
        "{fired:?} after {cooled:?}"
    );
    assert!(
        fired.2 > cooled.2 + 0.1,
        "the reflux rises: {fired:?} after {cooled:?}"
    );
    assert_eq!(fired.4, 0.0);

    for i in 0..3 {
        screen.send(&format!(
            r#"{{"cmd":"set_pumparound_duty","duty":12000000.0,"node":{column},"pumparound":{i}}}"#
        ));
    }
    screen.run_to(3600);
    assert_eq!(screen.reading().4, 0.0);
}

/// **The cold crude unit's start-up** (`AUTO_COLD` and `WALKS`, M66.4): the
/// furnace to 58 MW at 10; at 500 the pumparounds off and the reboiler held
/// (the screen holds its 400-tick reboiler press, and its first press to turn
/// them off, with the reboiler free, §72.12; it sends 50 %, the reboiler, then
/// off — the same commands before tick 501); from 500 to 2 390, every 10
/// ticks, the reboiler key — held at the duty it runs at less 2.5 MW, the
/// scene's own arithmetic (its 1 005-tick steam press is the screen's to
/// hold, while the reboiler is held, and sends nothing; M67.5). The reboiler never
/// rises and the column declines none of the walk: since M67 (§72.1) it cuts
/// its gas oil back where the feed is still too cool for the step, and lands
/// on zero on tick 821 (M66: 2 321, after 1 534 declined ticks); on 2 700 it
/// is held there, the feed 368.1 °C, the reflux 3.088, the gas oil back to
/// 81 % of its share.
#[test]
fn slow_the_cold_start_up_timeline() {
    let mut screen = Screen::load(
        "crude_unit_cold.toml",
        "furnace",
        "transfer_line",
        &[
            "naphtha_suction",
            "water_draw",
            "kerosene_suction",
            "diesel_suction",
            "gas_oil_suction",
            "residue_suction",
        ],
    );
    let (furnace, column) = (screen.furnace, screen.column);
    let declined = |screen: &Screen| !screen.column_node()["column_reboiler_declined"].is_null();

    screen.run_to(10);
    let cold = screen.reading();
    assert!((cold.4 - 87.945).abs() < 0.01 && cold.2 == 4.0, "{cold:?}");
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":58000000.0,"node":{furnace}}}"#
    ));
    screen.run_to(500);
    for i in 0..3 {
        screen.send(&format!(
            r#"{{"cmd":"set_pumparound_duty","duty":0.0,"node":{column},"pumparound":{i}}}"#
        ));
    }
    let mut last = f64::INFINITY;
    let mut zero_at = None;
    let mut declined_ticks = 0;
    for tick in 500..=2_700i64 {
        screen.run_to(tick);
        let running = screen.reading().4;
        assert!(running <= last, "tick {tick}: {running} MW after {last} MW");
        last = running;
        if declined(&screen) {
            declined_ticks += 1;
        }
        if running == 0.0 && zero_at.is_none() {
            zero_at = Some(tick);
        }
        if tick <= 2_390 && (tick - 500) % 10 == 0 && running > 0.0 {
            let target = (running - 2.5).max(0.0) * 1.0e6;
            screen.send(&format!(
                r#"{{"cmd":"set_reboiler_duty","duty":{target:?},"node":{column}}}"#
            ));
        }
    }
    // A tick after `crude_unit_cold_reference.rs`'s 2 320: the scene sends each
    // command after its tick, that test before it.
    assert_eq!(zero_at, Some(821), "the tick it reached zero");
    assert_eq!(declined_ticks, 0);
    let end = screen.reading();
    assert_eq!(end.4, 0.0, "{end:?}");
    assert!(!declined(&screen));
    assert!(
        (end.2 - 3.088).abs() < 1e-3 && (end.0 - 368.1).abs() < 0.1,
        "{end:?}"
    );
    let cut = &screen.column_node()["column_draws_cut_back"];
    assert_eq!(cut[0]["draw"], 4, "{cut}");
    let share = cut[0]["of_declared"].as_f64().unwrap();
    assert!((share - 0.811).abs() < 0.005, "the gas oil at {share}");
}

/// The crude unit settled at its file's state, then its three keys sent at
/// once (the region's one-jump route), run `ticks` on: whether it ran.
fn crude_jump_runs(furnace: f64, reflux: f64, pumparounds: f64, ticks: i64) -> bool {
    let mut screen = Screen::load(
        "crude_unit.toml",
        "furnace",
        "transfer_line",
        &["naphtha_draw"],
    );
    screen.run_to(1000);
    let (furnace_id, column) = (screen.furnace, screen.column);
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":{:?},"node":{furnace_id}}}"#,
        furnace * 1.0e6
    ));
    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":{reflux:?}}}"#
    ));
    for (i, mw) in [15.0, 15.0, 10.0].iter().enumerate() {
        screen.send(&format!(
            r#"{{"cmd":"set_pumparound_duty","duty":{:?},"node":{column},"pumparound":{i}}}"#,
            mw * pumparounds * 1.0e6
        ));
    }
    (0..ticks).all(|_| screen.session.tick() == "null")
}

/// **The crude unit's region is the column's** (M67.3, DESIGN §72.8): the
/// table the scene holds its keys by holds the file's own setting, and on
/// either side of its edge the column does what the table says — at 20 MW and
/// a reflux of 1, the pumparounds at 50 % run and at 25 % do not; at 0 MW and
/// a reflux of 1.5, at 25 % they run and off they do not. A column that moves
/// its edge fails this, and the region is measured again.
#[test]
fn slow_the_crude_units_region_is_the_columns() {
    let region = region("crude");
    assert!(
        region_allows(&region, [20.0, 4.0, 1.0]),
        "the file's setting"
    );
    for (furnace, reflux, inside, outside) in [(20.0, 1.0, 0.5, 0.25), (0.0, 1.5, 0.25, 0.0)] {
        assert!(region_allows(&region, [furnace, reflux, inside]));
        assert!(!region_allows(&region, [furnace, reflux, outside]));
        assert!(
            crude_jump_runs(furnace, reflux, inside, 300),
            "{furnace} MW, reflux {reflux}, pumparounds {inside}"
        );
        assert!(
            !crude_jump_runs(furnace, reflux, outside, 300),
            "{furnace} MW, reflux {reflux}, pumparounds {outside}"
        );
    }
}

/// A plant's measured region as the scene reads it (`demo/column_region_*.json`).
fn region(plant: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../demo/column_region_{plant}.json"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// Whether a region allows its keys at `values` (in its `keys` order), all on
/// its grid: `allowed` nests one list per key but the last, a string (three
/// keys, or the loop plant's four, M72.6).
fn region_allows<const N: usize>(region: &Value, values: [f64; N]) -> bool {
    let keys = region["keys"].as_array().unwrap();
    let at: Vec<usize> = keys
        .iter()
        .zip(values)
        .map(|(key, value)| {
            region["grid"][key.as_str().unwrap()]
                .as_array()
                .unwrap()
                .iter()
                .position(|x| (x.as_f64().unwrap() - value).abs() < 1e-6)
                .unwrap_or_else(|| panic!("{key} {value} is not on the grid"))
        })
        .collect();
    assert_eq!(at.len(), keys.len(), "one value per key");
    let (last, outer) = at.split_last().unwrap();
    let row = outer.iter().fold(&region["allowed"], |node, &i| &node[i]);
    row.as_str().unwrap().as_bytes()[*last] == b'1'
}

/// A steam-stripped plant started from its file with its furnace at
/// `furnace` MW and its coil declared where that furnace settles it (the
/// regions' own start, M67.4), then the steam valve and the pumparounds
/// (`pumparound_mw`, one per pumparound) sent at once on tick 20 (the regions'
/// one-jump route), run 100 ticks on: whether it ran. `file`'s furnace is its
/// first `duty_mw = ` line, its coil its `coil_temperature_c`.
fn settled_jump_runs(
    file: &str,
    (furnace, coil_c): (f64, f64),
    steam: f64,
    pumparound_mw: [f64; 3],
) -> bool {
    let src: String = scenario_src(file)
        .lines()
        .scan((false, false), |done, line| {
            let out = if !done.0 && line.starts_with("duty_mw = ") {
                done.0 = true;
                format!("duty_mw = {furnace:?}")
            } else if !done.1 && line.starts_with("coil_temperature_c = ") {
                done.1 = true;
                format!("coil_temperature_c = {coil_c:?}")
            } else {
                line.to_string()
            };
            Some(out + "\n")
        })
        .collect();
    let mut session = Session::default();
    assert_eq!(session.load_scenario(&src), "null");
    let (column, valve) = (session.node_id("column"), session.node_id("steam_valve"));
    for _ in 0..20 {
        assert_eq!(session.tick(), "null", "the settled start");
    }
    let mut send = |json: String| assert_eq!(session.apply_command_json(&json), "null");
    send(format!(
        r#"{{"cmd":"set_valve_opening","node":{valve},"opening":{steam:?}}}"#
    ));
    for (i, mw) in pumparound_mw.iter().enumerate() {
        send(format!(
            r#"{{"cmd":"set_pumparound_duty","duty":{:?},"node":{column},"pumparound":{i}}}"#,
            mw * 1.0e6
        ));
    }
    (0..100).all(|_| session.tick() == "null")
}

/// A region's settled coil at a grid furnace [°C].
fn region_coil(region: &Value, furnace: f64) -> f64 {
    let at = region["grid"]["furnace"]
        .as_array()
        .unwrap()
        .iter()
        .position(|f| f.as_f64() == Some(furnace))
        .unwrap();
    region["coil_c"][at].as_f64().unwrap()
}

/// **The stripped crude unit's region is the column's** (M67.4, DESIGN §72.9):
/// the table allows the file's setting (58 MW, between its grid's 57.5 and
/// 60, the steam valve at 40 %, no pumparounds), and holds the coil its
/// furnace settles at; on either side of its edge the column does what the
/// table says, at four points along its pumparound ceiling — at 45 MW with
/// the steam wide open, 11 MW of pumparound runs and 12 does not; at 40 MW,
/// 47.5 and 52.5, with the steam at 100 %, 40 % and 10 %, likewise a megawatt
/// apart (each outside one fails within a few ticks of the move, so a 100-tick
/// run judges it). A column that moves its edge fails this, and the region is
/// measured again.
#[test]
fn slow_the_stripped_units_region_is_the_columns() {
    let region = region("stripped");
    assert!(region_allows(&region, [57.5, 0.4, 0.0]));
    assert!(region_allows(&region, [60.0, 0.4, 0.0]));
    let file = "crude_unit_stripped.toml";
    for (furnace, steam, inside, outside) in [
        (45.0, 1.0, 11.0, 12.0),
        (40.0, 1.0, 10.0, 11.0),
        (47.5, 0.4, 11.0, 12.0),
        (52.5, 0.1, 11.0, 12.0),
    ] {
        assert!(region_allows(&region, [furnace, steam, inside]));
        assert!(!region_allows(&region, [furnace, steam, outside]));
        let settled = (furnace, region_coil(&region, furnace));
        assert!(
            settled_jump_runs(file, settled, steam, [inside; 3]),
            "{inside} MW at {furnace} MW, steam {steam}"
        );
        assert!(
            !settled_jump_runs(file, settled, steam, [outside; 3]),
            "{outside} MW at {furnace} MW, steam {steam}"
        );
    }
}

/// **The cold crude unit's region, its reboiler free, is the column's**
/// (M67.5, DESIGN §72.10): the table allows the file's setting (20 MW, the
/// steam valve at 40 %, the pumparounds at their 15/15/10 MW), and at its edge
/// — the hottest furnace with the pumparounds off — the column does what the
/// table says: at 65 MW and 40 % steam, half the pumparounds runs and none does
/// not. (A quarter runs here too, but fails some 8 400 ticks on at full steam,
/// so the region closes it at every steam setting, §72.12.) At 62.5 MW with
/// the steam wide open, a quarter runs and none fails at the move. The rest of
/// its edge, no pumparounds from 50 MW, fails only some 7 500 ticks on, too
/// late for a test (C19).
#[test]
fn slow_the_cold_units_region_is_the_columns() {
    let region = region("cold");
    assert!(region_allows(&region, [20.0, 0.4, 1.0]));
    assert!(region_allows(&region, [65.0, 0.4, 0.5]));
    assert!(!region_allows(&region, [65.0, 0.4, 0.25]));
    assert!(!region_allows(&region, [65.0, 0.4, 0.0]));
    let at_65 = (65.0, region_coil(&region, 65.0));
    let file = "crude_unit_cold.toml";
    assert!(
        settled_jump_runs(file, at_65, 0.4, [7.5, 7.5, 5.0]),
        "half the pumparounds at 65 MW"
    );
    assert!(
        !settled_jump_runs(file, at_65, 0.4, [0.0; 3]),
        "no pumparounds at 65 MW"
    );
    assert!(region_allows(&region, [62.5, 1.0, 0.25]));
    assert!(!region_allows(&region, [62.5, 1.0, 0.0]));
    let at_62 = (62.5, region_coil(&region, 62.5));
    assert!(
        settled_jump_runs(file, at_62, 1.0, [3.75, 3.75, 2.5]),
        "a quarter of the pumparounds at 62.5 MW"
    );
    assert!(
        !settled_jump_runs(file, at_62, 1.0, [0.0; 3]),
        "no pumparounds at 62.5 MW"
    );
}

/// The loop plant's file flows (kg/s) and return temperatures (°C), as the
/// scene reads them from the column at load (`crude_unit_loops.toml`).
const LOOP_FLOWS: [f64; 3] = [85.0, 95.0, 65.0];
const LOOP_RETURNS_C: [f64; 3] = [150.0, 215.0, 270.0];

impl Screen {
    /// The loop plant (M72.6): the scene's names for it.
    fn loops() -> Self {
        Screen::load(
            "crude_unit_loops.toml",
            "furnace",
            "transfer_line",
            &[
                "naphtha_draw",
                "kerosene_draw",
                "diesel_draw",
                "gas_oil_draw",
                "residue_draw",
            ],
        )
    }

    /// The tray plant (M73.4): the loop plant with its trays sized, the same
    /// names.
    fn trays() -> Self {
        Screen::load(
            "crude_unit_trays.toml",
            "furnace",
            "transfer_line",
            &[
                "naphtha_draw",
                "kerosene_draw",
                "diesel_draw",
                "gas_oil_draw",
                "residue_draw",
            ],
        )
    }

    /// The trays the column names flooding and weeping (stages, top down);
    /// empty while none does.
    fn trays_named(&self) -> (Vec<u64>, Vec<u64>) {
        let op = self.column_node()["column_operation"].clone();
        let named = |key: &str| -> Vec<u64> {
            op[key]
                .as_array()
                .map(|l| l.iter().map(|x| x.as_u64().unwrap()).collect())
                .unwrap_or_default()
        };
        assert_eq!(
            op["trays"].as_array().map(Vec::len),
            Some(12),
            "a tray per stage above the reboiler"
        );
        (named("trays_flooding"), named("trays_weeping"))
    }

    /// `_set_loops_flow`: every loop at `share` of its file's flow.
    fn send_loops_flow(&mut self, share: f64) {
        let column = self.column;
        for (i, flow) in LOOP_FLOWS.iter().enumerate() {
            self.send(&format!(
                r#"{{"cmd":"set_loop_flow","flow":{:?},"node":{column},"pumparound_loop":{i}}}"#,
                flow * share
            ));
        }
    }

    /// `_set_loops_return`: every loop returning `kelvin` from its file's.
    fn send_loops_return(&mut self, kelvin: f64) {
        let column = self.column;
        for (i, celsius) in LOOP_RETURNS_C.iter().enumerate() {
            self.send(&format!(
                r#"{{"cmd":"set_loop_return_temperature","node":{column},"pumparound_loop":{i},"temperature":{:?}}}"#,
                celsius + 273.15 + kelvin
            ));
        }
    }

    /// Each loop's cooler duty (MW) and whether it runs at its capacity.
    fn loop_duties(&self) -> Vec<(f64, bool)> {
        self.column_node()["column_operation"]["loops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|run| {
                (
                    run["duty_w"].as_f64().unwrap() / 1e6,
                    run["at_capacity"].as_bool().unwrap_or(false),
                )
            })
            .collect()
    }
}

/// **The loop plant** (`AUTO_LOOPS`, M72.6): the furnace to 30 MW at 600; the
/// loops' flow to 150 % at 1 500 takes more heat off the trays; to 200 % at
/// 2 400 runs two coolers at their capacity; their return 40 K warmer at 3 300
/// takes less off and frees them; the reflux to 1.5 at 3 600 runs as set; the
/// return key pressed to +60 K at 3 900 is past the table's edge, which the
/// reflux at 2.0 clears — the screen holds it, and the column runs on.
#[test]
fn slow_the_loop_plant_timeline() {
    let mut screen = Screen::loops();
    screen.run_to(600);
    assert_eq!(screen.reading().2, 4.0);
    let total = |duties: &[(f64, bool)]| duties.iter().map(|d| d.0).sum::<f64>();
    let at_file = screen.loop_duties();
    assert!(at_file.iter().all(|d| !d.1), "{at_file:?}");

    let furnace = screen.furnace;
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":30000000.0,"node":{furnace}}}"#
    ));
    screen.run_to(1500);
    let before = total(&screen.loop_duties());

    screen.send_loops_flow(1.5);
    screen.run_to(2400);
    let faster = total(&screen.loop_duties());
    assert!(faster > before + 5.0, "{faster} MW after {before}");

    screen.send_loops_flow(2.0);
    screen.run_to(3300);
    let full = screen.loop_duties();
    assert_eq!(full.iter().filter(|d| d.1).count(), 2, "{full:?}");

    screen.send_loops_return(40.0);
    screen.run_to(3600);
    let warmer = screen.loop_duties();
    assert!(warmer.iter().all(|d| !d.1), "{warmer:?}");
    assert!(
        total(&warmer) < total(&full) - 5.0,
        "{warmer:?} after {full:?}"
    );

    let column = screen.column;
    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":1.5}}"#
    ));
    screen.run_to(3900);
    assert_eq!(screen.reading().2, 1.5);

    let region = region("loops");
    assert!(region_allows(&region, [30.0, 1.5, 2.0, 40.0]));
    assert!(!region_allows(&region, [30.0, 1.5, 2.0, 60.0]));
    assert!(region_allows(&region, [30.0, 2.0, 2.0, 60.0]));
    screen.run_to(4200);
    assert_eq!(screen.reading().2, 1.5);
}

/// The loop plant settled at its file's state, then its four keys sent at once
/// (the region's one-jump route), run `ticks` on: whether it ran.
fn loops_jump_runs(furnace: f64, reflux: f64, flow: f64, ret: f64, ticks: i64) -> bool {
    loop_plant_jump_runs(Screen::loops(), [furnace, reflux, flow, ret], ticks)
}

/// A loop plant (`Screen::loops` or `::trays`) settled at its file's state,
/// then its four keys — furnace MW, reflux, loops' flow share, return K — sent
/// at once (the regions' one-jump route), run `ticks` on: whether it ran.
fn loop_plant_jump_runs(
    mut screen: Screen,
    [furnace, reflux, flow, ret]: [f64; 4],
    ticks: i64,
) -> bool {
    screen.run_to(1000);
    let (furnace_id, column) = (screen.furnace, screen.column);
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":{:?},"node":{furnace_id}}}"#,
        furnace * 1.0e6
    ));
    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":{reflux:?}}}"#
    ));
    screen.send_loops_flow(flow);
    screen.send_loops_return(ret);
    (0..ticks).all(|_| screen.session.tick() == "null")
}

/// **The loop plant's region is the column's** (M72.6, DESIGN §77.15): the
/// table holds the file's own setting, and on either side of its edge the
/// column does what the table says — at 20 MW and a reflux of 1, the loops at
/// half their flow run returning as declared and not 20 K warmer; at 0 MW and
/// a reflux of 2, at a quarter of their flow they run 20 K warmer and not
/// 40 K. A failing jump fails on its first tick, so a short run decides it.
#[test]
fn slow_the_loop_units_region_is_the_columns() {
    let region = region("loops");
    assert!(
        region_allows(&region, [20.0, 4.0, 1.0, 0.0]),
        "the file's setting"
    );
    for (furnace, reflux, flow, inside, outside) in
        [(20.0, 1.0, 0.5, 0.0, 20.0), (0.0, 2.0, 0.25, 20.0, 40.0)]
    {
        assert!(region_allows(&region, [furnace, reflux, flow, inside]));
        assert!(!region_allows(&region, [furnace, reflux, flow, outside]));
        assert!(
            loops_jump_runs(furnace, reflux, flow, inside, 100),
            "{furnace} MW, reflux {reflux}, flow {flow}, return {inside:+} K"
        );
        assert!(
            !loops_jump_runs(furnace, reflux, flow, outside, 100),
            "{furnace} MW, reflux {reflux}, flow {flow}, return {outside:+} K"
        );
    }
}

/// **The tray plant** (`AUTO_TRAYS`, M73.4, DESIGN §78.11): the loop plant on
/// sized trays, the furnace at the file's 20 MW. The reflux down to 1.5 at 600
/// and the middle trays weep; up to 6 at 1 500 and the top four flood; to 10 at
/// 2 400 and all twelve flood while the column runs as set, the pressure over
/// it less than the drops it reads (capped at flood, §78.9); back to 2 at
/// 3 300, every tray inside its window. The loops' flow to 200 % at 3 600 and
/// their return 20 K colder at 3 900 flood the trays their liquid runs down;
/// the reflux to 1 at 4 200 and the top two weep while 9 and 10 still flood;
/// their return to +40 K at 4 500 and every tray weeps; the return key pressed
/// to +60 K at 4 800 is past the table's edge, which the reflux at 2.0 clears —
/// the screen holds it, and the column runs on.
#[test]
fn slow_the_tray_plant_timeline() {
    let mut screen = Screen::trays();
    let none: Vec<u64> = vec![];
    let all: Vec<u64> = (1..=12).collect();
    let column = screen.column;
    let reflux = |screen: &mut Screen, ratio: f64| {
        screen.send(&format!(
            r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":{ratio:?}}}"#
        ))
    };
    screen.run_to(600);
    assert_eq!(
        screen.trays_named(),
        (none.clone(), none.clone()),
        "the file's"
    );

    reflux(&mut screen, 1.5);
    screen.run_to(1500);
    assert_eq!(screen.trays_named(), (none.clone(), (3..=8).collect()));

    reflux(&mut screen, 6.0);
    screen.run_to(2400);
    assert_eq!(screen.trays_named(), ((1..=4).collect(), none.clone()));

    reflux(&mut screen, 10.0);
    screen.run_to(3300);
    assert_eq!(screen.trays_named(), (all.clone(), none.clone()));
    assert_eq!(screen.reading().2, 10.0, "flooded, the column runs as set");
    let trays = screen.column_node()["column_operation"]["trays"].clone();
    let trays = trays.as_array().unwrap();
    let span =
        trays[11]["pressure_pa"].as_f64().unwrap() - trays[0]["pressure_pa"].as_f64().unwrap();
    let read: f64 = trays[..11]
        .iter()
        .map(|t| t["pressure_drop_pa"].as_f64().unwrap())
        .sum();
    assert!(span < read, "capped: {span} Pa over {read} Pa read");

    reflux(&mut screen, 2.0);
    screen.run_to(3600);
    assert_eq!(screen.trays_named(), (none.clone(), none.clone()));

    screen.send_loops_flow(2.0);
    screen.run_to(3900);
    assert_eq!(screen.trays_named(), ((9..=11).collect(), none.clone()));

    screen.send_loops_return(-20.0);
    screen.run_to(4200);
    assert_eq!(screen.trays_named(), ((9..=12).collect(), none.clone()));

    reflux(&mut screen, 1.0);
    screen.run_to(4500);
    assert_eq!(
        screen.trays_named(),
        ((9..=10).collect(), (1..=2).collect())
    );

    screen.send_loops_return(40.0);
    screen.run_to(4800);
    assert_eq!(screen.trays_named(), (none.clone(), all.clone()));

    let region = region("trays");
    assert!(region_allows(&region, [20.0, 1.0, 2.0, 40.0]));
    assert!(!region_allows(&region, [20.0, 1.0, 2.0, 60.0]));
    assert!(region_allows(&region, [20.0, 2.0, 2.0, 60.0]));
    assert!(!region_allows(&region, [20.0, 1.5, 2.0, 60.0]));
    screen.run_to(5100);
    assert_eq!(screen.reading().2, 1.0);
}

/// **The tray plant's region is the column's** (M73.4, DESIGN §78.11): the
/// table holds the file's own setting, and on either side of its edge the
/// column does what the table says — at 20 MW and a reflux of 2, the loops
/// returning 60 K warm run at 125 % of their flow and not at 100 % (the loop
/// plant needs 150 % there: the one place below 25 MW the trays moved the
/// edge); at 0 MW and a reflux of 1, at half their flow they run returning as
/// declared and not 20 K warmer. A failing jump fails on its first tick
/// (every one measured did), so a short run decides it.
#[test]
fn slow_the_tray_units_region_is_the_columns() {
    let trays = region("trays");
    assert!(
        region_allows(&trays, [20.0, 4.0, 1.0, 0.0]),
        "the file's setting"
    );
    for (inside, outside) in [
        ([20.0, 2.0, 1.25, 60.0], [20.0, 2.0, 1.0, 60.0]),
        ([0.0, 1.0, 0.5, 0.0], [0.0, 1.0, 0.5, 20.0]),
    ] {
        assert!(region_allows(&trays, inside), "{inside:?}");
        assert!(!region_allows(&trays, outside), "{outside:?}");
        assert!(
            loop_plant_jump_runs(Screen::trays(), inside, 100),
            "{inside:?} runs"
        );
        assert!(
            !loop_plant_jump_runs(Screen::trays(), outside, 100),
            "{outside:?} does not"
        );
    }
    let loops = region("loops");
    assert!(
        !region_allows(&loops, [20.0, 2.0, 1.25, 60.0]),
        "the loop plant's edge"
    );
}

impl Screen {
    /// The holdup plant (M74.4): the tray plant holding liquid, the same names.
    fn holdup() -> Self {
        Screen::load(
            "crude_unit_holdup.toml",
            "furnace",
            "transfer_line",
            &[
                "naphtha_draw",
                "kerosene_draw",
                "diesel_draw",
                "gas_oil_draw",
                "residue_draw",
            ],
        )
    }

    /// What the column that holds liquid read this tick.
    fn holdup_reading(&self) -> Value {
        self.column_node()["column_operation"]["holdup"].clone()
    }

    /// A product's flow [kg/s], by its draw pipe.
    fn draw_flow(&self, pipe: &str) -> f64 {
        let id = self.session.edge_id(pipe);
        self.snapshot()["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"].as_i64() == Some(id))
            .unwrap()["stream"]["mass_flow"]
            .as_f64()
            .unwrap()
    }
}

/// **The holdup plant** (`AUTO_HOLDUP`, M74.4, DESIGN §79.8): the tray plant
/// holding liquid, its reboiler held from its first tick (scheme B). The
/// reflux up to 6 at 600 takes the distillate down at once while the drum's
/// level dips, and four minutes on the drum is still climbing back; the
/// reboiler held at 150 MW at 3 000 boils the base down until it reads dry,
/// the reboiler throttled under its hold and the bottoms stopped; freed at
/// 6 000 on its low base, the reboiler takes the base's level, the bottoms
/// back at its share of the feed and the base climbing; the reflux down to
/// 0.5 at 9 000 fills the drum — full, the distillate at its ceiling — and by
/// 11 700 the drum is back inside its range.
#[test]
fn slow_the_holdup_plant_timeline() {
    let mut screen = Screen::holdup();
    let column = screen.column;
    let level = |h: &Value, key: &str| h[key].as_f64().unwrap();
    screen.run_to(600);
    let start = screen.holdup_reading();
    assert_eq!(start["reboiler_held"], true, "held from its first tick");
    assert!((level(&start, "drum_level") - 0.5).abs() < 1e-3, "{start}");
    assert!((level(&start, "base_level") - 0.5).abs() < 1e-3, "{start}");
    let distillate = screen.draw_flow("naphtha_draw");
    assert!((distillate - 22.8).abs() < 0.1, "{distillate}");

    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":6.0}}"#
    ));
    screen.run_to(900);
    assert!(screen.draw_flow("naphtha_draw") < distillate - 4.0);
    let dipped = level(&screen.holdup_reading(), "drum_level");
    assert!(dipped < 0.46, "{dipped}");
    screen.run_to(3000);
    let climbing = level(&screen.holdup_reading(), "drum_level");
    assert!(
        climbing > dipped + 0.01 && climbing < 0.49,
        "four minutes on the drum still climbs: {dipped} to {climbing}"
    );

    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":150000000.0,"node":{column}}}"#
    ));
    let mut dry = 0;
    for tick in 3001..=6000 {
        screen.run_to(tick);
        if screen.holdup_reading()["base_limit"] == "dry" {
            dry += 1;
            assert!(screen.reading().4 < 150.0, "the dry base throttles it");
            assert_eq!(screen.draw_flow("residue_draw"), 0.0, "the bottoms stopped");
        }
    }
    assert!(dry > 0, "the base never read dry");
    let low = level(&screen.holdup_reading(), "base_level");

    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":null,"node":{column}}}"#
    ));
    screen.run_to(9000);
    let freed = screen.holdup_reading();
    assert_eq!(freed["reboiler_held"], false);
    assert!(level(&freed, "base_level") > low + 0.1, "{low} to {freed}");
    let bottoms = screen.draw_flow("residue_draw");
    assert!(
        (bottoms - 29.0).abs() < 0.01,
        "its share of the feed: {bottoms}"
    );

    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":0.5}}"#
    ));
    screen.run_to(9600);
    let full = screen.holdup_reading();
    assert_eq!(full["drum_limit"], "full", "{full}");
    assert_eq!(full["drum_loop_at_max"], true, "{full}");
    screen.run_to(11700);
    let back = screen.holdup_reading();
    assert_eq!(back["drum_limit"], "normal", "{back}");
    assert_eq!(back["drum_loop_at_max"], false, "{back}");
}

/// **The holdup plant's reboiler held at nothing, at its worst corner**
/// (M74.5, DESIGN §79.10, §79.13): T/G now hold the reboiler down to 0 MW (the
/// 80 MW floor of M74.4, §79.8, lifted). At 0 MW with the furnace off, the
/// reflux at 0.5 and the loops taking their most heat out (twice their flow,
/// returning 60 K cold), stages stop boiling — refused before M74.5 at 70 MW
/// here — and the column runs on; held back at 86 MW, every stage boils again.
#[test]
fn slow_the_holdup_reboiler_held_at_nothing_runs_at_its_worst_corner() {
    let mut screen = Screen::holdup();
    let (column, furnace) = (screen.column, screen.furnace);
    screen.run_to(600);
    screen.send(&format!(
        r#"{{"cmd":"set_furnace_duty","duty":0.0,"node":{furnace}}}"#
    ));
    screen.send(&format!(
        r#"{{"cmd":"set_reflux_ratio","node":{column},"reflux_ratio":0.5}}"#
    ));
    screen.send_loops_flow(2.0);
    screen.send_loops_return(-60.0);
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":0.0,"node":{column}}}"#
    ));
    let vapour = |screen: &Screen| -> Vec<f64> {
        screen.column_node()["column_operation"]["stage_vapour_mol_s"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect()
    };
    let mut cold = 0;
    for tick in (900..=6600).step_by(300) {
        screen.run_to(tick);
        cold += vapour(&screen).iter().filter(|v| **v < 1.0e-3).count();
    }
    assert!(cold > 0, "no stage stopped boiling at 0 MW");
    assert_eq!(screen.holdup_reading()["reboiler_held"], true);
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":86000000.0,"node":{column}}}"#
    ));
    screen.run_to(9600);
    let back = vapour(&screen);
    assert!(
        back.iter().all(|v| *v >= 1.0e-3),
        "held back at 86 MW, a stage still not boiling: {back:?}"
    );
}

impl Screen {
    /// The overfill plant (M75.4): the holding plant with its condenser a
    /// limit, its drain and its relief to the flare — the same names.
    fn overfill() -> Self {
        Screen::load(
            "crude_unit_overfill.toml",
            "furnace",
            "transfer_line",
            &[
                "naphtha_draw",
                "kerosene_draw",
                "diesel_draw",
                "gas_oil_draw",
                "residue_draw",
            ],
        )
    }

    /// The condenser's reading this tick (M75.1).
    fn condenser(&self) -> Value {
        self.holdup_reading()["condenser"].clone()
    }

    /// The relief's vent this tick [kg/s] (M75.3).
    fn venting(&self) -> f64 {
        self.column_node()["column_operation"]["relief"]["flow_kg_s"]
            .as_f64()
            .unwrap()
    }
}

/// **The overfill plant** (`AUTO_OVERFILL`, M75.4, DESIGN §80.7): the drain
/// shut at 600 changes nothing while the drum holds its level; the cooling
/// cut at 1 200 sends the pressure up, the relief lifting about a minute on
/// and holding it inside its band, never at the ceiling, the flare taking
/// the vent; restored at 4 200, the column is back at its set 1.8 bar and the
/// relief shut by 6 000; total reflux at 6 000 lifts the relief about
/// seven and a half minutes on (10 515 measured — the column the cooling
/// story left behind; from rest it lifts at 349 s); taken off at 12 000, the
/// pressure falls back below the relief's set.
#[test]
fn slow_the_overfill_plant_timeline() {
    let mut screen = Screen::overfill();
    let column = screen.column;
    let pressure = |screen: &Screen| screen.condenser()["pressure_pa"].as_f64().unwrap();
    let flag = |screen: &Screen, key: &str| screen.condenser()[key].as_bool().unwrap_or(false);
    screen.run_to(600);
    assert_eq!(pressure(&screen), 1.8e5);
    screen.send(&format!(
        r#"{{"cmd":"set_slop_drain","node":{column},"open":false}}"#
    ));
    screen.run_to(1200);
    assert_eq!(pressure(&screen), 1.8e5, "the shut drain changes nothing");
    assert_eq!(screen.holdup_reading()["drain_shut"], true);
    assert_eq!(screen.holdup_reading()["drum_limit"], "normal");

    screen.send(&format!(
        r#"{{"cmd":"set_condenser_cooling","node":{column},"on":false}}"#
    ));
    let (mut lifted, mut peak, mut vent_max) = (None, 0.0_f64, 0.0_f64);
    for tick in 1201..=4200 {
        screen.run_to(tick);
        assert!(!flag(&screen, "at_ceiling"), "tick {tick}");
        if flag(&screen, "at_design") && lifted.is_none() {
            lifted = Some(tick);
        }
        peak = peak.max(pressure(&screen));
        vent_max = vent_max.max(screen.venting());
    }
    println!("OVERFILL cooling: lifted {lifted:?}, peak {peak}, vent {vent_max}");
    let lifted = lifted.expect("the relief lifted");
    assert!((1700..1900).contains(&lifted), "{lifted}");
    assert!(peak > 3.52e5 && peak < 3.77e5, "{peak}");
    assert!(vent_max > 50.0, "{vent_max}");

    screen.send(&format!(
        r#"{{"cmd":"set_condenser_cooling","node":{column},"on":true}}"#
    ));
    screen.run_to(6000);
    assert_eq!(pressure(&screen), 1.8e5, "back at its set");
    assert_eq!(screen.venting(), 0.0);

    screen.send(&format!(
        r#"{{"cmd":"set_total_reflux","node":{column},"on":true}}"#
    ));
    let mut lifted = None;
    for tick in 6001..=12000 {
        screen.run_to(tick);
        if flag(&screen, "at_design") && lifted.is_none() {
            lifted = Some(tick);
        }
    }
    println!(
        "OVERFILL total reflux: lifted {lifted:?}, at 12000 {} Pa, vent {}",
        pressure(&screen),
        screen.venting()
    );
    let lifted = lifted.expect("the relief lifted on total reflux");
    assert!((10000..11000).contains(&lifted), "{lifted}");
    assert!(screen.venting() > 0.0);

    screen.send(&format!(
        r#"{{"cmd":"set_total_reflux","node":{column},"on":false}}"#
    ));
    screen.run_to(15000);
    println!(
        "OVERFILL after: {} Pa, vent {}",
        pressure(&screen),
        screen.venting()
    );
    assert!(pressure(&screen) < 3.52e5, "{}", pressure(&screen));
    assert_eq!(screen.venting(), 0.0);
}

impl Screen {
    /// The holding plant with its product pumps (M86.5): `variant` "grade" or
    /// "lifted", its draws by their lines' first pipes.
    fn pumps(variant: &str) -> Self {
        Screen::load(
            &format!("crude_unit_holdup_pumps_{variant}.toml"),
            "furnace",
            "transfer_line",
            &[
                "naphtha_suction",
                "kerosene_suction",
                "diesel_suction",
                "gas_oil_suction",
                "residue_suction",
            ],
        )
    }

    /// The scene's F1–F5 command: product `pump` stopped or started.
    fn send_pump(&mut self, pump: &str, on: bool) {
        let node = self.session.node_id(&format!("{pump}_pump"));
        assert!(node >= 0, "no {pump} pump");
        self.send(&format!(
            r#"{{"cmd":"set_pump_on","node":{node},"on":{on}}}"#
        ));
    }

    /// What the column sent to slop this tick [kg/s].
    fn slop(&self) -> f64 {
        self.column_node()["column_operation"]["slop"]
            .as_array()
            .map_or(0.0, |vessels| {
                vessels
                    .iter()
                    .map(|v| v["flow_kg_s"].as_f64().unwrap())
                    .sum()
            })
    }
}

/// **The holding plant, its tanks at grade** (`AUTO_PUMPS_GRADE`, M86.5,
/// DESIGN §84.5): the residue pump stopped at 600 cuts the bottoms to about
/// half and the base climbs; started at 6 600, the bottoms runs above its
/// flow, emptying the base; the kerosene pump stopped at 7 200 cuts the
/// kerosene to about half, its rest raising the naphtha and the residue;
/// started at 10 200, the kerosene is back.
#[test]
fn slow_the_holding_plant_at_grade_timeline() {
    let mut screen = Screen::pumps("grade");
    let level = |h: &Value, key: &str| h[key].as_f64().unwrap();
    screen.run_to(600);
    let residue = screen.draw_flow("residue_suction");
    let naphtha = screen.draw_flow("naphtha_suction");
    screen.send_pump("residue", false);
    screen.run_to(6600);
    let cut = screen.draw_flow("residue_suction") / residue;
    assert!(cut > 0.5 && cut < 0.56, "the bottoms at {cut} of its flow");
    let base = level(&screen.holdup_reading(), "base_level");
    assert!(base > 0.6, "the base at {base}");
    screen.send_pump("residue", true);
    screen.run_to(7200);
    assert!(
        screen.draw_flow("residue_suction") > residue,
        "not emptying"
    );
    assert!(level(&screen.holdup_reading(), "base_level") < base);
    let kerosene = screen.draw_flow("kerosene_suction");
    let naphtha_before = screen.draw_flow("naphtha_suction");
    screen.send_pump("kerosene", false);
    screen.run_to(10200);
    let cut = screen.draw_flow("kerosene_suction") / kerosene;
    assert!(cut > 0.53 && cut < 0.6, "the kerosene at {cut} of its flow");
    assert!(screen.draw_flow("naphtha_suction") > 1.01 * naphtha_before);
    assert!(screen.draw_flow("naphtha_suction") > naphtha);
    screen.send_pump("kerosene", true);
    screen.run_to(10800);
    let back = screen.draw_flow("kerosene_suction") / kerosene;
    assert!(
        (back - 1.0).abs() < 1e-3,
        "the kerosene at {back} of its flow"
    );
}

/// **The holding plant, its tanks on high ground** (`AUTO_PUMPS_LIFTED`,
/// M86.5, DESIGN §84.5): the residue pump stopped at 600 stops the bottoms;
/// by 13 800 the base is full, the bottoms to slop; started, the bottoms runs
/// above its flow; the naphtha pump stopped at 14 400 stops the distillate
/// and the drum climbs; started at 18 000, the distillate runs above its
/// flow, emptying the drum.
#[test]
fn slow_the_holding_plant_lifted_timeline() {
    let mut screen = Screen::pumps("lifted");
    let level = |h: &Value, key: &str| h[key].as_f64().unwrap();
    screen.run_to(600);
    let residue = screen.draw_flow("residue_suction");
    let naphtha = screen.draw_flow("naphtha_suction");
    screen.send_pump("residue", false);
    screen.run_to(13800);
    assert!(
        screen.draw_flow("residue_suction") < 1e-9,
        "the bottoms runs"
    );
    let held = screen.holdup_reading();
    assert_eq!(held["base_limit"], "full", "{held}");
    assert!(screen.slop() > 0.9 * residue, "slop {}", screen.slop());
    screen.send_pump("residue", true);
    screen.run_to(14400);
    assert!(
        screen.draw_flow("residue_suction") > residue,
        "not emptying"
    );
    screen.send_pump("naphtha", false);
    screen.run_to(18000);
    assert!(
        screen.draw_flow("naphtha_suction") < 1e-9,
        "the distillate runs"
    );
    let drum = level(&screen.holdup_reading(), "drum_level");
    assert!(drum > 0.6, "the drum at {drum}");
    screen.send_pump("naphtha", true);
    screen.run_to(18600);
    assert!(
        screen.draw_flow("naphtha_suction") > naphtha,
        "not emptying"
    );
    assert!(level(&screen.holdup_reading(), "drum_level") < drum);
}

impl Screen {
    /// The pressure plant (M89.3): the overfill plant with its pressure loop,
    /// its water, its charge and furnace loops — the same names.
    fn pressure() -> Self {
        let screen = Screen::load(
            "crude_unit_pressure.toml",
            "furnace",
            "transfer_line",
            &[
                "naphtha_draw",
                "kerosene_draw",
                "diesel_draw",
                "gas_oil_draw",
                "residue_draw",
            ],
        );
        assert!(screen.session.edge_id("charge_line") >= 0);
        screen
    }

    /// Loop `id`'s faceplate this tick.
    fn control(&self, id: usize) -> Value {
        self.snapshot()["controls"][id].clone()
    }

    /// The furnace's outlet [K].
    fn outlet(&self) -> f64 {
        self.snapshot()["nodes"][self.furnace as usize]["temperature_k"]
            .as_f64()
            .unwrap()
    }
}

/// **The pressure plant** (`AUTO_PRESSURE`, M89.3, DESIGN §86.3): water 10 K
/// warmer at 600, held, the pressure loop freeing tubes; 15 K warmer at 3 000,
/// past its 15 % spare, every tube free and the pressure up; back to 35 °C at
/// 5 400 and the set; the water stopped at 7 200, the relief lifting and
/// venting; restored at 8 400; the feed halved at 10 800 and the reboiler
/// turned down to 72.5 MW, as an operator keeps the trays in their window, its
/// loop holding the half, the furnace's bringing its outlet back to 355 °C, no
/// tray flooding and, settled, none weeping; the full feed and reboiler at
/// 16 800; the furnace's loop to MANUAL at 21 000 with the feed and reboiler
/// turned down again, its outlet climbing past 410 °C, the column's pressure
/// still held and its trays, on a feed 60 K hotter, neither flooding nor
/// weeping.
#[test]
fn slow_the_pressure_plant_timeline() {
    let mut screen = Screen::pressure();
    let column = screen.column;
    let pressure = |screen: &Screen| screen.condenser()["pressure_pa"].as_f64().unwrap();
    let share = |screen: &Screen| screen.control(0)["output"].as_f64().unwrap();
    let charge = |screen: &Screen| {
        let id = screen.session.edge_id("charge_line");
        screen.snapshot()["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"].as_i64() == Some(id))
            .unwrap()["stream"]["mass_flow"]
            .as_f64()
            .unwrap()
    };
    screen.run_to(600);
    assert!((pressure(&screen) - 1.8e5).abs() < 10.0);
    let rest = share(&screen);
    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_inlet","node":{column},"temperature":318.15}}"#
    ));
    screen.run_to(3000);
    println!(
        "PRESSURE 45 C: {} Pa, tubes {}",
        pressure(&screen),
        share(&screen)
    );
    assert!((pressure(&screen) - 1.8e5).abs() < 100.0, "held");
    assert!(share(&screen) > rest && share(&screen) < 1.0);

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_inlet","node":{column},"temperature":323.15}}"#
    ));
    screen.run_to(5400);
    println!(
        "PRESSURE 50 C: {} Pa, tubes {}",
        pressure(&screen),
        share(&screen)
    );
    assert!(pressure(&screen) > 1.82e5, "beaten");
    assert_eq!(share(&screen), 1.0);

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_inlet","node":{column},"temperature":308.15}}"#
    ));
    screen.run_to(7200);
    assert!((pressure(&screen) - 1.8e5).abs() < 100.0, "back at its set");

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_flow","flow":0.0,"node":{column}}}"#
    ));
    let mut lifted = None;
    for tick in 7201..=8400 {
        screen.run_to(tick);
        if lifted.is_none() && screen.condenser()["at_design"].as_bool().unwrap_or(false) {
            lifted = Some(tick);
        }
    }
    println!(
        "PRESSURE water stopped: lifted {lifted:?}, {} Pa, vent {}",
        pressure(&screen),
        screen.venting()
    );
    assert!(lifted.is_some(), "the relief lifted");
    assert!(screen.venting() > 1.0);

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_flow","flow":1000.0,"node":{column}}}"#
    ));
    screen.run_to(10800);
    println!("PRESSURE water back: {} Pa", pressure(&screen));
    assert!(pressure(&screen) < 1.81e5);
    assert_eq!(screen.venting(), 0.0);

    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"kg_per_s":51.7846,"variable":"flow"}}"#,
    );
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":72500000.0,"node":{column}}}"#
    ));
    let (mut flooded, mut wept) = (Vec::new(), Vec::new());
    for tick in (11100..=16800).step_by(300) {
        screen.run_to(tick);
        let (flooding, weeping) = screen.trays_named();
        flooded.extend(flooding);
        if tick >= 13800 {
            wept.extend(weeping);
        }
    }
    println!(
        "PRESSURE feed halved: charge {}, outlet {} K, {} Pa, flooded {flooded:?}, wept {wept:?}",
        charge(&screen),
        screen.outlet(),
        pressure(&screen)
    );
    assert!(flooded.is_empty(), "the reboiler turned down with the feed");
    assert!(wept.is_empty(), "but not below the trays' window");
    assert!((charge(&screen) - 51.7846).abs() < 0.01);
    assert!((screen.outlet() - 628.15).abs() < 1.5);
    assert!((pressure(&screen) - 1.8e5).abs() < 100.0);

    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"kg_per_s":103.5692,"variable":"flow"}}"#,
    );
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":86700000.0,"node":{column}}}"#
    ));
    screen.run_to(21000);
    assert!((charge(&screen) - 103.5692).abs() < 0.05);

    screen.send(r#"{"cmd":"set_controller_mode","loop_id":2,"mode":"manual"}"#);
    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"kg_per_s":51.7846,"variable":"flow"}}"#,
    );
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":72500000.0,"node":{column}}}"#
    ));
    let mut troubled = Vec::new();
    for tick in (21300..=27000).step_by(300) {
        screen.run_to(tick);
        let (flooding, weeping) = screen.trays_named();
        troubled.extend(flooding.into_iter().chain(weeping));
    }
    assert!(
        troubled.is_empty(),
        "the hotter feed still inside the trays' window"
    );
    println!(
        "PRESSURE firing held: outlet {} K, {} Pa",
        screen.outlet(),
        pressure(&screen)
    );
    assert_eq!(screen.control(2)["mode"], "manual");
    assert!(screen.outlet() > 273.15 + 410.0);
    assert!((pressure(&screen) - 1.8e5).abs() < 100.0);
}

impl Screen {
    /// The overhead plant (M90.2): the pressure plant measured at its reflux
    /// drum, the same names.
    fn overhead() -> Self {
        let screen = Screen::load(
            "crude_unit_overhead.toml",
            "furnace",
            "transfer_line",
            &[
                "naphtha_draw",
                "kerosene_draw",
                "diesel_draw",
                "gas_oil_draw",
                "residue_draw",
            ],
        );
        assert!(screen.session.edge_id("charge_line") >= 0);
        screen
    }
}

/// **The overhead plant** (`AUTO_OVERHEAD`, M90.2, DESIGN §87.2): the loop
/// holds the drum at 1.23 bar and the top runs 0.57 bar above it. Water 10 K
/// warmer at 600, held at the drum; 15 K warmer at 3 000, past its spare, the
/// drum up and the top above it; back to 35 °C at 5 400 and the set; the water
/// stopped at 7 200, the top to the relief and the drum with it (the vapour
/// stops flowing to a condenser that takes nothing, so the line drops
/// nothing); restored at 8 400; the feed halved at 10 800 and the reboiler
/// turned down to 72.5 MW, the gap closing as the vapour falls, tray 12
/// flooding the first half minute (the column still refilling what it
/// vented) and then the trays in their window; the full feed and reboiler at
/// 16 800, the gap reopening.
#[test]
fn slow_the_overhead_plant_timeline() {
    const SET: f64 = 1.23e5;
    const DROP: f64 = 0.57e5;
    let mut screen = Screen::overhead();
    let column = screen.column;
    let top = |screen: &Screen| screen.condenser()["pressure_pa"].as_f64().unwrap();
    let drum = |screen: &Screen| {
        screen.condenser()["overhead"]["drum_pressure_pa"]
            .as_f64()
            .unwrap()
    };
    let drop = |screen: &Screen| screen.condenser()["overhead"]["drop_pa"].as_f64().unwrap();
    let share = |screen: &Screen| screen.control(0)["output"].as_f64().unwrap();
    screen.run_to(600);
    assert!((drum(&screen) - SET).abs() < 10.0);
    assert!((top(&screen) - SET - DROP).abs() < 500.0);
    assert_eq!(screen.condenser()["set_pressure_pa"].as_f64(), Some(SET));
    let rest = share(&screen);
    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_inlet","node":{column},"temperature":318.15}}"#
    ));
    screen.run_to(3000);
    println!(
        "OVERHEAD 45 C: drum {} top {} Pa, tubes {}",
        drum(&screen),
        top(&screen),
        share(&screen)
    );
    assert!((drum(&screen) - SET).abs() < 100.0, "held");
    assert!(share(&screen) > rest && share(&screen) < 1.0);

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_inlet","node":{column},"temperature":323.15}}"#
    ));
    screen.run_to(5400);
    println!(
        "OVERHEAD 50 C: drum {} top {} Pa, tubes {}",
        drum(&screen),
        top(&screen),
        share(&screen)
    );
    assert!(drum(&screen) > SET + 2000.0, "beaten");
    assert_eq!(share(&screen), 1.0);

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_inlet","node":{column},"temperature":308.15}}"#
    ));
    screen.run_to(7200);
    println!(
        "OVERHEAD 35 C again: drum {} top {} Pa, tubes {}",
        drum(&screen),
        top(&screen),
        share(&screen)
    );
    assert!((drum(&screen) - SET).abs() < 2000.0, "back toward its set");

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_flow","flow":0.0,"node":{column}}}"#
    ));
    let mut lifted = None;
    let mut gap_lifted = 0.0;
    for tick in 7201..=8400 {
        screen.run_to(tick);
        if lifted.is_none() && screen.condenser()["at_design"].as_bool().unwrap_or(false) {
            lifted = Some(tick);
            gap_lifted = top(&screen) - drum(&screen);
        }
    }
    println!(
        "OVERHEAD water stopped: lifted {lifted:?} (top over drum {gap_lifted} Pa), top {} drum {} Pa, vent {}",
        top(&screen),
        drum(&screen),
        screen.venting()
    );
    assert!(lifted.is_some(), "the relief lifted");
    assert!(screen.venting() > 1.0);
    assert!(top(&screen) > drum(&screen), "the drum below the top");

    screen.send(&format!(
        r#"{{"cmd":"set_cooling_water_flow","flow":1000.0,"node":{column}}}"#
    ));
    screen.run_to(10800);
    println!(
        "OVERHEAD water back: drum {} top {} Pa",
        drum(&screen),
        top(&screen)
    );
    assert!((drum(&screen) - SET).abs() < 1000.0);
    assert_eq!(screen.venting(), 0.0);

    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"kg_per_s":51.7846,"variable":"flow"}}"#,
    );
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":72500000.0,"node":{column}}}"#
    ));
    // Half a minute in, tray 12 floods: the column, still refilling the
    // light ends it vented, takes the step from a top at ~1.76 bar (from
    // rest it does not, measured, §87.2). After that, none floods, and
    // settled, none weeps.
    let (mut first, mut flooded, mut wept) = (Vec::new(), Vec::new(), Vec::new());
    for tick in (11100..=16800).step_by(300) {
        screen.run_to(tick);
        let (flooding, weeping) = screen.trays_named();
        if tick == 11100 {
            first = flooding;
        } else {
            flooded.extend(flooding);
        }
        if tick >= 13800 {
            wept.extend(weeping);
        }
    }
    let halved = drop(&screen);
    println!(
        "OVERHEAD feed halved: drum {} top {} Pa, drop {halved} Pa, flooding at 11 100 {first:?}, after {flooded:?}, wept {wept:?}",
        drum(&screen),
        top(&screen)
    );
    assert!(first.iter().all(|&t| t == 12), "{first:?}");
    assert!(flooded.is_empty(), "the reboiler turned down with the feed");
    assert!(wept.is_empty(), "but not below the trays' window");
    assert!((drum(&screen) - SET).abs() < 100.0);
    assert!(halved < 0.7 * DROP, "the gap closing: {halved}");

    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"kg_per_s":103.5692,"variable":"flow"}}"#,
    );
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":86700000.0,"node":{column}}}"#
    ));
    screen.run_to(19800);
    println!(
        "OVERHEAD full feed: drum {} top {} Pa, drop {} Pa",
        drum(&screen),
        top(&screen),
        drop(&screen)
    );
    // The gap reopening with the vapour, not yet all the way: five minutes on,
    // the column is still regaining what half an hour of faults cost it
    // (0.47 of 0.57 bar, measured).
    assert!((drum(&screen) - SET).abs() < 500.0);
    assert!(drop(&screen) > 1.5 * halved, "the gap reopening");
}

/// **The joined plant** (`AUTO_JOINED`, M91.6, docs/DESIGN.md §88.6): the crude
/// unit upstream of a reactor. The crude furnace's outlet 20 K up at 240 and
/// back at 1 440, which the feed furnace's loop keeps from the bed; at 2 640
/// the feed halved and the reboiler turned down, and the reactor's charge
/// halves with the gas oil behind the drum; all of it back at 5 040, and at
/// 6 240 the crude turns light, 2 % of it gas (M95.1, §94): the drum's vent opens and
/// its loop holds the drum at 1.25 bar, then at 1.40 from 7 440 (M96, §95).
#[test]
fn slow_the_joined_plant_timeline() {
    let mut screen = Screen::load(
        "crude_unit_hydrocracker_nitrogen_main.toml",
        "furnace",
        "transfer_line",
        &[
            "naphtha_draw",
            "kerosene_draw",
            "diesel_draw",
            "gas_oil_draw",
            "residue_draw",
        ],
    );
    let bed = screen.session.node_id("gas_oil_bed");
    assert!(bed >= 0 && screen.session.node_id("feed_drum") >= 0);
    let bed_k = |screen: &Screen| {
        screen.snapshot()["nodes"][bed as usize]["kind"]["bed"]["temperature"]
            .as_f64()
            .unwrap()
    };
    let column = screen.column;
    screen.run_to(240);
    let rest = bed_k(&screen);
    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":2,"value":{"k":648.15,"variable":"temperature"}}"#,
    );
    screen.run_to(1440);
    println!(
        "JOINED hot: outlet {} K, bed {}",
        screen.outlet(),
        bed_k(&screen)
    );
    assert!((screen.outlet() - 648.15).abs() < 1.0);
    assert!(
        (bed_k(&screen) - rest).abs() < 1.0,
        "the drum and the feed furnace between"
    );

    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":2,"value":{"k":628.15,"variable":"temperature"}}"#,
    );
    screen.run_to(2640);
    assert!((screen.outlet() - 628.15).abs() < 1.0);
    let charge = |screen: &Screen| screen.draw_flow("charge_inlet");
    let full = (screen.draw_flow("gas_oil_draw"), charge(&screen));
    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"kg_per_s":51.7846,"variable":"flow"}}"#,
    );
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":72500000.0,"node":{column}}}"#
    ));
    screen.run_to(5040);
    let half = (screen.draw_flow("gas_oil_draw"), charge(&screen));
    println!(
        "JOINED half feed: gas oil, charge {full:?} -> {half:?} kg/s, bed {} K from {rest}",
        bed_k(&screen)
    );
    assert!(half.0 < 0.6 * full.0, "the gas oil follows the feed");
    assert!(half.1 < 0.6 * full.1, "and the charge follows the gas oil");
    assert!((bed_k(&screen) - rest).abs() < 8.0);

    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":1,"value":{"kg_per_s":103.5692,"variable":"flow"}}"#,
    );
    screen.send(&format!(
        r#"{{"cmd":"set_reboiler_duty","duty":86700000.0,"node":{column}}}"#
    ));
    screen.run_to(6240);
    let vent = |screen: &Screen| {
        let c =
            &screen.snapshot()["nodes"][column as usize]["column_operation"]["holdup"]["condenser"];
        (
            c["off_gas"]["oil_kg_s"].as_f64().unwrap(),
            c["overhead"]["drum_pressure_pa"].as_f64().unwrap() / 1e5,
        )
    };
    assert_eq!(vent(&screen).0, 0.0, "shut on ordinary crude");
    let source = screen.session.node_id("crude_source");
    screen.send(&format!(
        r#"{{"cmd":"set_source_composition","composition":{{"mass_fractions":[0.0784,0.1372,0.1568,0.196,0.1372,0.2744,0.02,0.0,0.0]}},"node":{source}}}"#
    ));
    screen.run_to(7440);
    let (off_gas, drum) = vent(&screen);
    println!("JOINED light crude: {off_gas} kg/s of off-gas, drum {drum} bar");
    assert!(off_gas > 2.0, "{off_gas}");
    assert!((drum - 1.25).abs() < 0.005, "{drum}");
    screen.send(
        r#"{"cmd":"set_setpoint","loop_id":9,"value":{"pa":140000.0,"variable":"pressure"}}"#,
    );
    screen.run_to(8640);
    let (less, higher) = vent(&screen);
    println!("JOINED vent at 1.40: {less} kg/s of off-gas, drum {higher} bar");
    assert!((higher - 1.40).abs() < 0.005, "{higher}");
    assert!(less < off_gas, "{less} {off_gas}");
}
