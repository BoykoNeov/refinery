//! The translation layer: the half of M6 that DESIGN §8 calls **gateable**.
//!
//! Untrusted text in, plain data out. No Godot types appear here — the
//! `godot` feature's binding is a thin marshalling shell over this module, so
//! that everything with a decision in it can be tested by `cargo test`.
//! (gdext's `Dictionary`/`GString` need a live Godot runtime; a translation
//! layer written in terms of them would be untestable by this repo's means.)
//!
//! # What this module is responsible for
//!
//! 1. **The trust boundary.** Ids are validated *here*, against the set this
//!    bridge read from the engine, and an id that fails is never forwarded —
//!    it comes back as `unknown_id`, a stable code a scene can branch on.
//!
//!    Until M27 this guard was the only thing standing between a stale id and
//!    a panic, because `Engine::apply` indexed its graph directly. M27 moved a
//!    refusal into `core` (rule 5: the engine never panics), so an
//!    out-of-range id reaching the engine is now an ordinary
//!    `SimError::InvalidCommand`. **The guard stays anyway, and is not
//!    redundant**: without it the same mistake would reach a scene as
//!    `invalid_command`, the code that also means "a valve opening above 1",
//!    and a scene could no longer tell "your id is stale, re-resolve the name"
//!    from "your value is wrong". `core_refuses_an_out_of_range_id` in the
//!    tests pins the engine half; `an_out_of_range_id_is_refused_by_the_bridge_
//!    not_forwarded` pins this one.
//!
//! 2. **Names.** `Command` addresses nodes and edges by numeric id, and that
//!    JSON shape is a frontend contract (DESIGN §7, §3b) — so this module does
//!    not invent a second, name-addressed command format. It exposes lookup
//!    instead: a scene resolves `"discharge_valve"` to an id once at startup
//!    and sends the contract's own JSON thereafter. One wire format, plus a
//!    phone book.
//!
//! 3. **Errors.** `SimError` becomes an `ErrorReport { code, message }` — a
//!    stable string a scene can branch on, plus prose for a log.
//!
//! 4. **Not-yet-loaded.** [`Session`] is a [`Bridge`] that may not exist yet.
//!    A Godot node is constructed before it is told which scenario to run, so
//!    something must answer "what happens if you tick before loading?" — and
//!    answering it in the binding would put a decision on the side `cargo
//!    test` cannot reach, which is the failure this whole split exists to
//!    prevent. Every `Session` method is total: JSON out instead of `Result`,
//!    `-1` instead of a missing id, and a code for every refusal. The binding
//!    is then one forwarding line per method.
//!
//! # Pre-tick state: floats are `null`, and that is not a bug
//!
//! Before the first tick, `node.pressure_pa`, `node.temperature_k` and
//! `edge.dissipation_w` are NaN by design (`core/src/snapshot.rs`), and
//! `serde_json` writes NaN as `null`. This module emits the engine's own JSON
//! unchanged, nulls included: substituting a number would invent data the
//! solver has not produced. Two consequences worth knowing before a scene
//! author reports them as defects:
//!
//! - Pre-tick JSON does **not** deserialize back into a `Snapshot` (`null` is
//!   not an `f64`). Post-tick JSON does.
//! - Pre-tick, `nodes[i].temperature_k` is `null` while
//!   `nodes[i].kind.temperature` (a tank's own state) is a real number. The
//!   first is a *solved* quantity, the second is *stored* — they are not
//!   two views of one thing.
//!
//! `tick_index() == 0` is the test for "nothing has been solved yet".

use std::collections::BTreeMap;

use refinery_core::graph::{EdgeId, LoopId, NodeId, TripId};
use refinery_core::snapshot::Command;
use refinery_core::{Engine, SimError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Everything that can go wrong between a frontend and the engine.
///
/// `Sim` keeps the whole `SimError` — including `SolverDiverged`'s
/// per-iteration `residual_history` — for Rust callers and tests.
/// [`ErrorReport`], the shape that crosses into a game, drops the history:
/// it is unbounded, it grows with the iteration count, and it would be
/// marshalled every failed tick inside `_physics_process` for a payload no
/// HUD reads. The summary (`iterations`, final `residual`) survives in the
/// message, because `SimError`'s own `Display` already carries it.
#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("command is not valid JSON for a Command: {0}")]
    BadJson(String),

    /// A [`Session`] method was called before any scenario loaded.
    #[error("no scenario is loaded; call load_scenario() first")]
    NotLoaded,

    /// Only the binding constructs this: `res://` paths are Godot's to read
    /// (a `.pck` is not a filesystem), so the failure arrives here already
    /// worded. It lives in this enum anyway, so the code below stays the one
    /// exhaustive place where a frontend-visible code is decided.
    #[error("{0}")]
    FileUnreadable(String),

    #[error("{0}")]
    UnknownId(String),

    #[error("{0}")]
    UnknownName(String),

    #[error("{0}")]
    DuplicateName(String),

    /// A rewind to a tick the run has not reached, or before its start.
    #[error("{0}")]
    BadRewind(String),

    /// `recover` with no command to undo: nothing the player sent is left in
    /// the record, so going back cannot change what the plant does.
    #[error("{0}")]
    NothingToUndo(String),

    /// A replay that did not retrace the run it replays: a command refused
    /// that was accepted (or the reverse), or a tick that failed. The engine is
    /// deterministic, so this is a bug, never a player's doing; the session is
    /// left as it was.
    #[error("{0}")]
    ReplayDiverged(String),

    /// A save that is not one: not JSON, not the shape of a save, or a record
    /// out of tick order or past the save's own tick (M77).
    #[error("{0}")]
    BadSave(String),

    /// A save in a format this bridge does not read.
    #[error("{0}")]
    SaveFormat(String),

    /// A save whose replay did not retrace the run it was made from, or whose
    /// plant file no longer loads: what an engine changed between saving and
    /// loading looks like. The message names both engines and the tick.
    #[error("{0}")]
    SaveDiverged(String),

    #[error(transparent)]
    Sim(#[from] SimError),
}

/// What crosses into the game: a stable code plus prose.
///
/// The code is the part a scene may branch on and is therefore a contract —
/// treat it like the `#[serde(tag = "cmd")]` names. The message is for logs
/// and is free to change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorReport {
    pub code: &'static str,
    pub message: String,
}

impl From<&BridgeError> for ErrorReport {
    fn from(err: &BridgeError) -> Self {
        // Exhaustive on purpose, both levels: a new `BridgeError` or a new
        // `SimError` variant must be given a code here or the crate stops
        // building. That is the whole mechanism keeping the code set honest.
        let code = match err {
            BridgeError::BadJson(_) => "bad_json",
            BridgeError::NotLoaded => "not_loaded",
            BridgeError::FileUnreadable(_) => "file_unreadable",
            BridgeError::UnknownId(_) => "unknown_id",
            BridgeError::UnknownName(_) => "unknown_name",
            BridgeError::DuplicateName(_) => "duplicate_name",
            BridgeError::BadRewind(_) => "bad_rewind",
            BridgeError::NothingToUndo(_) => "nothing_to_undo",
            BridgeError::ReplayDiverged(_) => "replay_diverged",
            BridgeError::BadSave(_) => "bad_save",
            BridgeError::SaveFormat(_) => "save_format",
            BridgeError::SaveDiverged(_) => "save_diverged",
            BridgeError::Sim(sim) => match sim {
                SimError::SolverDiverged { .. } => "solver_diverged",
                SimError::NonFiniteState { .. } => "non_finite_state",
                SimError::InvalidCommand(_) => "invalid_command",
                SimError::Scenario(_) => "scenario",
                SimError::Numerical(_) => "numerical",
                SimError::AnchoringUnsettled { .. } => "anchoring_unsettled",
            },
        };
        ErrorReport {
            code,
            message: err.to_string(),
        }
    }
}

/// What a command addresses. Extracting this is what forces the match on
/// `Command` to be exhaustive — see [`Bridge::apply_command_json`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Referent {
    Node(NodeId),
    Edge(EdgeId),
    /// A control loop (M8.2). Carried for exhaustiveness and **deliberately not
    /// validated here**, which is the same reachability argument that put the
    /// node and edge guards here in the first place: `Engine::apply` looks a
    /// `LoopId` up through `PlantGraph::control`/`control_mut`, which return
    /// `Option` and refuse an out-of-range id as an invalid command. There is no
    /// panic for a guard to stand in front of. It carries its id anyway so that
    /// the match stays wildcard-free. Since M27.1 the guard against a loop lookup
    /// that indexes belongs in `Engine::check_command_ids`, which refuses an
    /// unknown node or edge id the same way; this arm would add only an
    /// `unknown_id` code for loops.
    Loop(LoopId),
    /// A trip (M22, docs/DESIGN.md §26). Forwarded unchecked for `Loop`'s
    /// reason: `Engine::apply` looks a `TripId` up through `PlantGraph::trip`,
    /// which returns `Option` and refuses an out-of-range id as an invalid
    /// command, so there is no panic for a guard here to stand in front of.
    Trip(TripId),
}

/// The id a command addresses, for validation before it reaches the engine.
///
/// **Wildcard-free on purpose.** A new `Command` variant does not compile
/// until its referent is declared here, which is the only thing standing
/// between a future command and an id that reaches a scene as the wrong error
/// code (see the top of this module). `Engine::apply`'s own check is
/// wildcard-free for the same reason. If a variant is ever added that addresses nothing, add a
/// `Referent::None` arm — deliberately, not by falling through a `_`.
fn referent(cmd: &Command) -> Referent {
    match cmd {
        Command::SetValveOpening { node, .. } => Referent::Node(*node),
        Command::SetPumpOn { node, .. } => Referent::Node(*node),
        Command::VentPump { node } => Referent::Node(*node),
        Command::SetCompressorOn { node, .. } => Referent::Node(*node),
        Command::SetLiquidProtection { node, .. } => Referent::Node(*node),
        Command::RepairCompressor { node } => Referent::Node(*node),
        Command::PuncturePipe { edge, .. } => Referent::Edge(*edge),
        Command::SetHeatInput { node, .. } => Referent::Node(*node),
        Command::SetFurnaceDuty { node, .. } => Referent::Node(*node),
        Command::SetCoolerDuty { node, .. } => Referent::Node(*node),
        Command::SetCoolingWaterFlow { node, .. } => Referent::Node(*node),
        Command::SetCoolingWaterInlet { node, .. } => Referent::Node(*node),
        Command::SetControllerMode { loop_id, .. } => Referent::Loop(*loop_id),
        Command::SetSetpoint { loop_id, .. } => Referent::Loop(*loop_id),
        Command::ReplaceTubes { node } => Referent::Node(*node),
        Command::RepairBedWall { node } => Referent::Node(*node),
        Command::ResetTrip { trip_id } => Referent::Trip(*trip_id),
        Command::ManualTrip { trip_id } => Referent::Trip(*trip_id),
        Command::SetReservoirPressure { node, .. } => Referent::Node(*node),
        Command::SetSourceTemperature { node, .. } => Referent::Node(*node),
        Command::SetSourceComposition { node, .. } => Referent::Node(*node),
        Command::SetRefluxRatio { node, .. } => Referent::Node(*node),
        Command::SetPumparoundDuty { node, .. } => Referent::Node(*node),
        Command::SetLoopFlow { node, .. } => Referent::Node(*node),
        Command::SetLoopReturnTemperature { node, .. } => Referent::Node(*node),
        Command::SetReboilerDuty { node, .. } => Referent::Node(*node),
        Command::SetTotalReflux { node, .. } => Referent::Node(*node),
        Command::SetSlopDrain { node, .. } => Referent::Node(*node),
        Command::SetCondenserCooling { node, .. } => Referent::Node(*node),
        Command::SetCondenserFreeShare { node, .. } => Referent::Node(*node),
    }
}

/// One engine plus the phone book a frontend needs to talk to it.
pub struct Bridge {
    engine: Engine,
    /// name → id. `BTreeMap`, not `HashMap`: nothing here runs in the tick
    /// loop, but `node_names()` feeds a scene and iteration order must not be
    /// a source of run-to-run difference (CLAUDE.md rule 3).
    nodes: BTreeMap<String, NodeId>,
    edges: BTreeMap<String, EdgeId>,
    /// The ids the engine actually has, as read from its first snapshot.
    /// Kept separately from the maps above so that validation stays correct
    /// independently of naming.
    node_ids: Vec<u32>,
    edge_ids: Vec<u32>,
    /// The scenario TOML this plant was built from, kept to build it again:
    /// a rewind is this file plus [`Bridge::record`] replayed (M76).
    source: String,
    /// Everything besides a good tick that moved the engine, in order, its
    /// tick index never decreasing (a rewind truncates it). See [`Logged`].
    record: Vec<Logged>,
}

/// One thing besides a good tick that moved the engine (M76,
/// `docs/plans/failed-tick-recovery.md`): a command that reached it, or a
/// tick that failed.
///
/// **A refused command is recorded too.** `Engine::apply` notes that a command
/// arrived before it judges the command, and on a plant whose lines carry
/// vapour that note changes how the next tick starts (M69.2) — so a replay
/// that left the refusal out would rebuild a different plant
/// (`a_refused_command_is_replayed_too`). A command the BRIDGE refused (bad
/// JSON, an unknown id) never reached the engine and is not recorded.
///
/// **So is a failed tick.** A failed tick is not all-or-nothing — the trips,
/// latches and loops run before the solve — so the attempt moves the plant,
/// and a frontend that carries on after one (a correcting command, then good
/// ticks) has a plant that went through it (`a_failed_tick_is_replayed_too`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Logged {
    /// The tick index when it happened: it acts before tick `at_tick + 1`.
    at_tick: u64,
    what: Happened,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Happened {
    /// A command, its JSON exactly as the frontend sent it, and whether the
    /// engine accepted it. A replay must get the same answer.
    Command { json: String, accepted: bool },
    /// A tick that returned `Err`. A replay must fail it again.
    FailedTick,
}

/// What [`Bridge::recover`] did, for the screen to say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recovery {
    /// The tick index the plant now stands at: the one the undone command was
    /// sent at.
    pub rewound_to: u64,
    /// The accepted commands undone, each as the JSON it was sent as.
    pub dropped: Vec<String>,
}

/// The save format [`Bridge::save_json`] writes and [`Bridge::from_save`]
/// reads. A change to [`SaveFile`]'s shape that an older save cannot be read
/// as is a new number — and [`Bridge::from_save`] refuses every other number,
/// so a new one loses every save made before it. A field a save may lack
/// (`#[serde(default)]`, like `fingerprint`) keeps the number: a save without
/// it is still a whole save of this format.
const SAVE_FORMAT: u64 = 1;

/// The engine a save was made by: the workspace version. Written, and named
/// when a save does not load; never a refusal by itself — a save from another
/// version that replays the same is the same plant.
const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A save, as written (M77). Its own type, not [`Logged`] with derives, so
/// the record's in-memory shape can change without changing format 1.
#[derive(Debug, Serialize, Deserialize)]
struct SaveFile {
    format: u64,
    engine: String,
    /// The screen's note, verbatim (which screen, which plant).
    frontend: serde_json::Value,
    /// The scenario TOML as loaded — the plant, whatever its file says now.
    scenario_source: String,
    /// The tick index the save stands at.
    tick: u64,
    record: Vec<SavedEntry>,
    /// The plant as saved, as [`snapshot_fingerprint`] of its snapshot. After
    /// the replay the loaded plant's is compared with it: a different one is
    /// an engine (or plant format) that changed since the save, and the save
    /// still loads, with a note saying so. Saves made before this field
    /// existed have none and load unchecked, as they always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
}

/// A plant's snapshot JSON as a short fingerprint: `fnv1a64:` and 16 hex
/// digits. FNV-1a 64 is the corpus's hash too (crates/cli, `Fnv1a64`): a
/// fingerprint of "did these bytes change", the same on every platform and
/// every Rust release — std's `DefaultHasher` is neither promised.
fn snapshot_fingerprint(snapshot_json: &str) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for &byte in snapshot_json.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    format!("fnv1a64:{hash:016x}")
}

/// One [`Logged`] in a save. `tick` is its `at_tick`: it acted before tick
/// `tick + 1`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
enum SavedEntry {
    /// A command that reached the engine, as the frontend sent it, and
    /// whether the engine accepted it.
    Command {
        tick: u64,
        json: String,
        accepted: bool,
    },
    /// A tick that failed.
    FailedTick { tick: u64 },
}

impl From<&Logged> for SavedEntry {
    fn from(logged: &Logged) -> Self {
        let tick = logged.at_tick;
        match &logged.what {
            Happened::Command { json, accepted } => SavedEntry::Command {
                tick,
                json: json.clone(),
                accepted: *accepted,
            },
            Happened::FailedTick => SavedEntry::FailedTick { tick },
        }
    }
}

impl From<SavedEntry> for Logged {
    fn from(entry: SavedEntry) -> Self {
        match entry {
            SavedEntry::Command {
                tick,
                json,
                accepted,
            } => Logged {
                at_tick: tick,
                what: Happened::Command { json, accepted },
            },
            SavedEntry::FailedTick { tick } => Logged {
                at_tick: tick,
                what: Happened::FailedTick,
            },
        }
    }
}

impl Bridge {
    /// Build an engine from scenario TOML **source**, not a path.
    ///
    /// Deliberate: Godot addresses files as `res://…`, which is not a
    /// filesystem path once a game is exported into a `.pck`. Reading is the
    /// binding's job (via Godot's `FileAccess`); translation is this module's.
    ///
    /// Fails if two nodes or two edges share a name — see [`Bridge::node_id`].
    pub fn load(toml_src: &str) -> Result<Self, BridgeError> {
        let file = refinery_scenarios::load_str(toml_src)?;
        let engine = refinery_scenarios::build_engine(&file)?;

        // Names and ids are real before the first tick even though the solved
        // floats are not, so the phone book can be built immediately.
        let snapshot = engine.snapshot();

        let mut nodes = BTreeMap::new();
        let mut node_ids = Vec::with_capacity(snapshot.nodes.len());
        for node in &snapshot.nodes {
            node_ids.push(node.id.0);
            if nodes.insert(node.name.clone(), node.id).is_some() {
                return Err(BridgeError::DuplicateName(format!(
                    "two nodes are named '{}', so a frontend cannot address either \
                     one by name",
                    node.name
                )));
            }
        }

        let mut edges = BTreeMap::new();
        let mut edge_ids = Vec::with_capacity(snapshot.edges.len());
        for edge in &snapshot.edges {
            edge_ids.push(edge.id.0);
            if edges.insert(edge.name.clone(), edge.id).is_some() {
                return Err(BridgeError::DuplicateName(format!(
                    "two edges are named '{}', so a frontend cannot address either \
                     one by name. Note that declaring `leak_to` on a pipe adds \
                     '<pipe>__downstream' and '<pipe>__leak' (docs/DESIGN.md §3b)",
                    edge.name
                )));
            }
        }

        Ok(Bridge {
            engine,
            nodes,
            edges,
            node_ids,
            edge_ids,
            source: toml_src.to_string(),
            record: Vec::new(),
        })
    }

    /// Advance one fixed timestep.
    ///
    /// On `Err` the engine is left wherever it got to; this bridge adds no
    /// rollback and does not refuse later ticks. A diverged solve is not
    /// necessarily terminal — closing a valve may make the next one solve —
    /// so the decision to stop, reload or carry on belongs to the frontend.
    ///
    /// The failed attempt is recorded (see [`Logged`]): it moved the plant,
    /// so a later [`Bridge::rewind`] repeats it.
    pub fn tick(&mut self) -> Result<(), BridgeError> {
        let result = self.engine.tick().map_err(BridgeError::Sim);
        if result.is_err() {
            let at_tick = self.tick_index();
            self.record.push(Logged {
                at_tick,
                what: Happened::FailedTick,
            });
        }
        result
    }

    /// The engine's own snapshot JSON, verbatim. See the module docs for what
    /// `null` means in it before the first tick.
    ///
    /// Infallible by type, not by luck: `Snapshot` is vectors, tuples,
    /// strings and floats, with no map keys and no `Serialize` impl that can
    /// fail, so `serde_json` has nothing to fail on. Returning a `Result`
    /// would hand a scene an error branch that can never be taken.
    pub fn snapshot_json(&self) -> String {
        serde_json::to_string(&self.engine.snapshot())
            .unwrap_or_else(|err| format!(r#"{{"bridge_error":"{err}"}}"#))
    }

    /// The last `last` things that happened to this plant, oldest first, as a
    /// JSON array of `refinery_core::journal::Entry` (M102, DESIGN §102). A
    /// save does not hold it: the replay that loads one writes it again.
    pub fn journal_json(&self, last: usize) -> String {
        let journal = self.engine.journal();
        let first = journal.len().saturating_sub(last);
        serde_json::to_string(&journal[first..])
            .unwrap_or_else(|err| format!(r#"{{"bridge_error":"{err}"}}"#))
    }

    /// Parse one `Command` (the contract's own JSON, DESIGN §7), validate the
    /// id it addresses, and apply it.
    ///
    /// Nothing reaches the engine until both steps pass, so an invalid
    /// command cannot leave the plant half-modified.
    ///
    /// A command that reached the engine is recorded, accepted or not, for a
    /// later [`Bridge::rewind`] — see [`Logged`] for why a refusal is kept.
    pub fn apply_command_json(&mut self, json: &str) -> Result<(), BridgeError> {
        let at_tick = self.tick_index();
        let result = self.forward_command_json(json);
        if matches!(result, Ok(()) | Err(BridgeError::Sim(_))) {
            self.record.push(Logged {
                at_tick,
                what: Happened::Command {
                    json: json.to_string(),
                    accepted: result.is_ok(),
                },
            });
        }
        result
    }

    /// The tick index after the last tick that succeeded.
    ///
    /// It is simply the tick index: `Engine::tick` advances its counter as its
    /// very last step, after everything that can fail, so a failed tick leaves
    /// it where the last good one put it — while the rest of the plant may
    /// have moved (the trips, latches and loops run before the solve).
    pub fn last_good_tick(&self) -> u64 {
        self.tick_index()
    }

    /// Put the plant back as tick `to_tick` left it, before any command sent
    /// (or tick failed) at that tick index: rebuilt from its scenario and the
    /// record before `to_tick` — every command and failed attempt, each at its
    /// own tick, in its own order. The record from `to_tick` on is forgotten.
    ///
    /// Takes as long as the ticks took (the replay runs them all again).
    /// All or nothing: on any `Err` the plant is left exactly as it was.
    pub fn rewind(&mut self, to_tick: i64) -> Result<(), BridgeError> {
        let now = self.tick_index();
        let to_tick = u64::try_from(to_tick)
            .ok()
            .filter(|to| *to <= now)
            .ok_or_else(|| {
                BridgeError::BadRewind(format!(
                    "cannot rewind to tick {to_tick}: this run is at tick {now}, and a \
                     rewind goes back to a tick between 0 and that"
                ))
            })?;
        let kept = self
            .record
            .partition_point(|logged| logged.at_tick < to_tick);
        *self = Bridge::rebuild(&self.source, to_tick, &self.record[..kept])?;
        Ok(())
    }

    /// Undo the last command the engine accepted: put the plant back as it
    /// stood just before that command was sent, with every command before it
    /// replayed — however many good ticks ran since, so a command whose harm
    /// shows only ticks later is undone too (the user's choice, 2026-11-14).
    /// What came after it — refused commands, failed ticks — goes with it;
    /// what came before it at the same tick index stays, so the plant is the
    /// one the command was sent into.
    ///
    /// Called again, it undoes the accepted command before that one. With
    /// none left it is refused as `nothing_to_undo`: the plant itself cannot
    /// be solved, and going back would only fail again.
    pub fn recover(&mut self) -> Result<Recovery, BridgeError> {
        let (last, json) = self
            .record
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, logged)| match &logged.what {
                Happened::Command {
                    json,
                    accepted: true,
                } => Some((index, json.clone())),
                _ => None,
            })
            .ok_or_else(|| {
                BridgeError::NothingToUndo(
                    "no command sent to this plant is left to undo, so going back \
                     cannot change what it does"
                        .to_string(),
                )
            })?;
        let rewound_to = self.record[last].at_tick;
        *self = Bridge::rebuild(&self.source, rewound_to, &self.record[..last])?;
        Ok(Recovery {
            rewound_to,
            dropped: vec![json],
        })
    }

    /// A new bridge on scenario `source`, ticked to `to_tick` with `logged`
    /// replayed: each entry before tick `at_tick + 1`, then any left (at
    /// `to_tick` itself) after the last tick. `logged` must be in tick order
    /// (a prefix of a record is; a save is checked before it gets here).
    fn rebuild(source: &str, to_tick: u64, logged: &[Logged]) -> Result<Bridge, BridgeError> {
        let mut fresh = Bridge::load(source)?;
        let mut next = logged.iter().peekable();
        for tick in 0..to_tick {
            while let Some(logged) = next.next_if(|logged| logged.at_tick == tick) {
                fresh.replay_one(logged)?;
            }
            fresh.tick().map_err(|err| {
                BridgeError::ReplayDiverged(format!(
                    "replaying to tick {to_tick}, tick {} failed, which it did not \
                     the first time: {err}",
                    tick + 1
                ))
            })?;
        }
        for logged in next {
            fresh.replay_one(logged)?;
        }
        Ok(fresh)
    }

    /// Do one recorded thing again — send the command, or attempt the tick —
    /// and require the engine to answer as it did the first time.
    fn replay_one(&mut self, logged: &Logged) -> Result<(), BridgeError> {
        let (what, first, again) = match &logged.what {
            Happened::Command { json, accepted } => (
                json.as_str(),
                *accepted,
                self.apply_command_json(json).is_ok(),
            ),
            Happened::FailedTick => ("the tick", false, self.tick().is_ok()),
        };
        if first == again {
            Ok(())
        } else {
            let answer = |ok: bool| if ok { "succeeded" } else { "failed" };
            Err(BridgeError::ReplayDiverged(format!(
                "replaying {what} at tick {}: it {} the first time and {} now",
                logged.at_tick,
                answer(first),
                answer(again),
            )))
        }
    }

    /// The session as a save (M77, `docs/plans/save-and-load.md`): the
    /// scenario source, the tick, and the whole record — every command that
    /// reached the engine with its answer, and every failed tick, each at its
    /// tick. The engine is deterministic, so that IS the plant. `frontend` is
    /// a screen's own note (which screen, which plant), JSON, kept verbatim
    /// and not read here.
    pub fn save_json(&self, frontend: &str) -> Result<String, BridgeError> {
        let frontend: serde_json::Value = serde_json::from_str(frontend).map_err(|err| {
            BridgeError::BadJson(format!("a save's frontend note must be JSON: {err}"))
        })?;
        let save = SaveFile {
            format: SAVE_FORMAT,
            engine: ENGINE_VERSION.to_string(),
            frontend,
            scenario_source: self.source.clone(),
            tick: self.tick_index(),
            record: self.record.iter().map(SavedEntry::from).collect(),
            fingerprint: Some(snapshot_fingerprint(&self.snapshot_json())),
        };
        // Strings, numbers and a `Value`; serde has nothing to fail on.
        serde_json::to_string(&save).map_err(|err| BridgeError::BadSave(err.to_string()))
    }

    /// The plant a save holds: built from its own scenario source (not a
    /// path — a plant file edited since must not change what the save means)
    /// and its record replayed to its tick, exactly as [`Bridge::rewind`]
    /// replays. Takes as long as the ticks took.
    ///
    /// Beside the plant, what the load noticed, for the screen to say: "" when
    /// nothing, or — the save's fingerprint not matching the plant replayed —
    /// that the plant came out different from when it was saved. That is
    /// loaded, not refused: it is the saved plant file with the saved actions,
    /// replayed on this engine, and refusing would lose every save whenever
    /// the physics change.
    pub fn from_save(json: &str) -> Result<(Bridge, String), BridgeError> {
        // The format first, from the bare JSON: a save of another format is
        // `save_format` whatever else its shape is.
        let value: serde_json::Value = serde_json::from_str(json).map_err(|err| {
            BridgeError::BadSave(format!("a save is JSON, and this is not: {err}"))
        })?;
        let format = value
            .get("format")
            .ok_or_else(|| BridgeError::BadSave("this is not a save: it has no format".into()))?;
        match format.as_u64() {
            Some(SAVE_FORMAT) => {}
            Some(other) => {
                return Err(BridgeError::SaveFormat(format!(
                    "this save is in format {other}; this game reads format {SAVE_FORMAT}"
                )))
            }
            None => {
                return Err(BridgeError::BadSave(format!(
                    "this is not a save: its format is {format}, not a number"
                )))
            }
        }
        let save: SaveFile = serde_json::from_value(value)
            .map_err(|err| BridgeError::BadSave(format!("this is not a save: {err}")))?;

        let record: Vec<Logged> = save.record.into_iter().map(Logged::from).collect();
        if let Some(pair) = record
            .windows(2)
            .find(|pair| pair[1].at_tick < pair[0].at_tick)
        {
            return Err(BridgeError::BadSave(format!(
                "this save's record goes back in time, from tick {} to tick {}",
                pair[0].at_tick, pair[1].at_tick
            )));
        }
        if let Some(late) = record.iter().find(|logged| logged.at_tick > save.tick) {
            return Err(BridgeError::BadSave(format!(
                "this save stands at tick {} and records something at tick {}",
                save.tick, late.at_tick
            )));
        }

        let engines = if save.engine == ENGINE_VERSION {
            format!("made by this engine ({ENGINE_VERSION})")
        } else {
            format!(
                "made by engine {}, and this is engine {ENGINE_VERSION}",
                save.engine
            )
        };
        let bridge = Bridge::rebuild(&save.scenario_source, save.tick, &record).map_err(|err| {
            BridgeError::SaveDiverged(match err {
                BridgeError::ReplayDiverged(how) => {
                    format!("this save does not load as the plant it was ({engines}): {how}")
                }
                other => format!("the plant in this save does not load ({engines}): {other}"),
            })
        })?;
        let note = match &save.fingerprint {
            Some(saved) if *saved != snapshot_fingerprint(&bridge.snapshot_json()) => format!(
                "the plant came out different from when it was saved ({engines}): the \
                 same plant and the same actions, replayed, but the simulation has \
                 changed since, so its numbers may differ"
            ),
            _ => String::new(),
        };
        Ok((bridge, note))
    }

    /// Parse, validate and apply one command; [`Bridge::apply_command_json`]
    /// is this plus the record.
    fn forward_command_json(&mut self, json: &str) -> Result<(), BridgeError> {
        let cmd: Command =
            serde_json::from_str(json).map_err(|err| BridgeError::BadJson(err.to_string()))?;

        match referent(&cmd) {
            Referent::Node(id) => {
                if !self.node_ids.contains(&id.0) {
                    return Err(BridgeError::UnknownId(format!(
                        "no node with id {} in this plant (it has {} nodes). Resolve a \
                         name with node_id() rather than assuming an id survives a \
                         scenario edit",
                        id.0,
                        self.node_ids.len()
                    )));
                }
            }
            Referent::Edge(id) => {
                if !self.edge_ids.contains(&id.0) {
                    return Err(BridgeError::UnknownId(format!(
                        "no edge with id {} in this plant (it has {} edges). Resolve a \
                         name with edge_id() rather than assuming an id survives a \
                         scenario edit",
                        id.0,
                        self.edge_ids.len()
                    )));
                }
            }
            // Forwarded unchecked, on purpose — see `Referent::Loop`. A frontend
            // reads a loop's id and name together off `snapshot.controls`, so
            // there is no name->id phone book here the way there is for nodes and
            // edges; adding one is a frontend affordance and belongs with M8.5's
            // Godot slice, not with the engine seam.
            Referent::Loop(_) => {}
            // The same, for a trip: its id and name travel together on
            // `snapshot.trips`.
            Referent::Trip(_) => {}
        }

        self.engine.apply(cmd).map_err(BridgeError::Sim)
    }

    /// Resolve a node name to the id `Command` wants. Ids are Godot integers
    /// (`i64`) because that is what a scene will hold them in.
    pub fn node_id(&self, name: &str) -> Result<i64, BridgeError> {
        self.nodes
            .get(name)
            .map(|id| i64::from(id.0))
            .ok_or_else(|| BridgeError::UnknownName(format!("no node named '{name}'")))
    }

    /// Resolve an edge name to the id `Command` wants.
    ///
    /// For a pipe the scenario declared punctureable, the declared name
    /// resolves to the **upstream half** — the edge `PuncturePipe` addresses
    /// and the one carrying `leak_mass_flow` (DESIGN §3b). The other two edges
    /// the split creates are reachable as `<name>__downstream` and
    /// `<name>__leak`.
    pub fn edge_id(&self, name: &str) -> Result<i64, BridgeError> {
        self.edges
            .get(name)
            .map(|id| i64::from(id.0))
            .ok_or_else(|| BridgeError::UnknownName(format!("no edge named '{name}'")))
    }

    /// Tick index of the last completed tick; `0` means nothing has been
    /// solved yet, which is exactly when snapshot floats are `null`.
    pub fn tick_index(&self) -> u64 {
        self.engine.snapshot().tick
    }

    /// Every node name, ascending. For a scene building its own lookup.
    pub fn node_names(&self) -> Vec<String> {
        self.nodes.keys().cloned().collect()
    }

    /// Every edge name, ascending.
    pub fn edge_names(&self) -> Vec<String> {
        self.edges.keys().cloned().collect()
    }
}

// ---------------------------------------------------------------- Session

/// What a lookup returns when there is nothing to look up.
///
/// Ids are `u32` in the engine, so no real id is negative and the sentinel
/// cannot collide with one. A scene tests `id < 0`; it does not get an error
/// object, because resolving a name is a startup step a scene either got right
/// or must fix in its own source.
pub const MISSING_ID: i64 = -1;

/// The result of a fallible call, as the game reads it: `null` when it worked,
/// an [`ErrorReport`] object when it did not.
///
/// `null` rather than an empty string or a `success: true` field, so GDScript's
/// `JSON.parse_string(...)` yields a falsy value on the happy path and a
/// dictionary with `code`/`message` otherwise. One shape, one branch.
pub fn outcome_json(result: Result<(), BridgeError>) -> String {
    match result {
        Ok(()) => "null".to_string(),
        Err(err) => serde_json::to_string(&ErrorReport::from(&err))
            // `ErrorReport` is two strings; serde has nothing to fail on. The
            // fallback exists so this function cannot panic inside a frame.
            .unwrap_or_else(|_| {
                r#"{"code":"bridge_error","message":"unserializable"}"#.to_string()
            }),
    }
}

/// A plant's name and its one-line description, its file's `[meta]` (M87,
/// docs/ROADMAP.md): what a frontend shows of a plant before, or without,
/// loading it. `{"name", "description"}`, or the load's [`ErrorReport`] when
/// the source does not read as a plant. Nothing is built: the file is read
/// and checked, not run.
pub fn describe_json(toml_src: &str) -> String {
    match refinery_scenarios::load_str(toml_src) {
        Ok(file) => serde_json::json!({
            "name": file.meta.name,
            "description": file.meta.description,
        })
        .to_string(),
        Err(err) => outcome_json(Err(BridgeError::from(err))),
    }
}

/// A [`Bridge`] that may not exist yet, with every method total.
///
/// **This type exists so the gdext binding contains no decisions.** A Godot
/// node is constructed before it is told which scenario to run, so something
/// must answer "what happens if you tick before loading?" — and anything
/// answering that in terms of `GString`/`Variant` would be code `cargo test`
/// cannot reach (DESIGN §8). So it is answered here: every method takes and
/// returns plain Rust, every failure mode has a code, and the binding is a
/// one-line forward per method.
///
/// Errors are returned as JSON rather than `Result`, because that is the shape
/// that survives the crossing. [`Bridge`] keeps the `Result` API for Rust
/// callers and tests.
#[derive(Default)]
pub struct Session {
    bridge: Option<Bridge>,
    /// What the last save loaded noticed ([`Bridge::from_save`]); "" when it
    /// noticed nothing, or since a plant was loaded fresh.
    load_note: String,
}

impl Session {
    /// An empty session. Every accessor reports `not_loaded` until
    /// [`Session::load_scenario`] succeeds.
    pub fn new() -> Self {
        Self::default()
    }

    /// Load scenario TOML **source** (the binding reads `res://` itself).
    ///
    /// A failed load leaves the previously loaded plant in place, untouched —
    /// the same rule a refused `Command` follows. Swapping in a half-built
    /// plant, or dropping the running one, would make a typo in a scenario
    /// path destroy a running game.
    pub fn load_scenario(&mut self, toml_src: &str) -> String {
        match Bridge::load(toml_src) {
            Ok(bridge) => {
                self.bridge = Some(bridge);
                self.load_note.clear();
                outcome_json(Ok(()))
            }
            Err(err) => outcome_json(Err(err)),
        }
    }

    /// Whether a plant is loaded.
    pub fn is_loaded(&self) -> bool {
        self.bridge.is_some()
    }

    /// Advance one fixed timestep. See [`Bridge::tick`] for what an `Err`
    /// leaves behind.
    pub fn tick(&mut self) -> String {
        outcome_json(match self.bridge.as_mut() {
            Some(bridge) => bridge.tick(),
            None => Err(BridgeError::NotLoaded),
        })
    }

    /// Apply one `Command` in the contract's own JSON (DESIGN §7).
    pub fn apply_command_json(&mut self, json: &str) -> String {
        outcome_json(match self.bridge.as_mut() {
            Some(bridge) => bridge.apply_command_json(json),
            None => Err(BridgeError::NotLoaded),
        })
    }

    /// The engine's snapshot JSON, or the JSON `null` when nothing is loaded.
    ///
    /// `null` is deliberately the same "nothing here" value the pre-tick
    /// float fields use, so a scene that already handles those handles this.
    pub fn snapshot_json(&self) -> String {
        match self.bridge.as_ref() {
            Some(bridge) => bridge.snapshot_json(),
            None => "null".to_string(),
        }
    }

    /// Resolve a node name, or [`MISSING_ID`] for an unknown name **or** an
    /// unloaded session. The two are not distinguished: both mean "you cannot
    /// address that", and a scene's response to either is to fix its source.
    pub fn node_id(&self, name: &str) -> i64 {
        self.bridge
            .as_ref()
            .and_then(|bridge| bridge.node_id(name).ok())
            .unwrap_or(MISSING_ID)
    }

    /// Resolve an edge name, or [`MISSING_ID`]. For a punctureable pipe this
    /// is the upstream half — see [`Bridge::edge_id`].
    pub fn edge_id(&self, name: &str) -> i64 {
        self.bridge
            .as_ref()
            .and_then(|bridge| bridge.edge_id(name).ok())
            .unwrap_or(MISSING_ID)
    }

    /// Tick index, or [`MISSING_ID`] when nothing is loaded — distinguishable
    /// from the `0` of a loaded-but-unsolved plant, which is a state a scene
    /// legitimately sees.
    pub fn tick_index(&self) -> i64 {
        match self.bridge.as_ref() {
            Some(bridge) => bridge.tick_index() as i64,
            None => MISSING_ID,
        }
    }

    /// The last `last` things that happened to the plant as a JSON array, or
    /// `null` when nothing is loaded — see [`Bridge::journal_json`]. A negative
    /// `last` is none.
    pub fn journal_json(&self, last: i64) -> String {
        match self.bridge.as_ref() {
            Some(bridge) => bridge.journal_json(usize::try_from(last).unwrap_or(0)),
            None => "null".to_string(),
        }
    }

    /// Every node name as a JSON array, or `null` when nothing is loaded.
    pub fn node_names_json(&self) -> String {
        names_json(self.bridge.as_ref().map(Bridge::node_names))
    }

    /// Every edge name as a JSON array, or `null` when nothing is loaded.
    pub fn edge_names_json(&self) -> String {
        names_json(self.bridge.as_ref().map(Bridge::edge_names))
    }

    /// Put the plant back as tick `to_tick` left it, forgetting the commands
    /// sent from then on — see [`Bridge::rewind`]. `null`, or `{code, message}`
    /// with `bad_rewind` for a tick outside the run (the plant untouched).
    pub fn rewind(&mut self, to_tick: i64) -> String {
        outcome_json(match self.bridge.as_mut() {
            Some(bridge) => bridge.rewind(to_tick),
            None => Err(BridgeError::NotLoaded),
        })
    }

    /// Undo the last accepted command, for a screen whose tick just failed —
    /// see [`Bridge::recover`]. `{"rewound_to": N, "dropped": [json, …]}`, or
    /// `{code, message}` (`nothing_to_undo` when no command is left; the plant
    /// untouched). A scene tells the two apart by `has("code")`.
    pub fn recover(&mut self) -> String {
        let recovery = match self.bridge.as_mut() {
            Some(bridge) => bridge.recover(),
            None => Err(BridgeError::NotLoaded),
        };
        match recovery {
            // A number and strings; serde has nothing to fail on. The fallback
            // is `outcome_json`'s, so this cannot panic inside a frame.
            Ok(recovery) => serde_json::to_string(&recovery).unwrap_or_else(|_| {
                r#"{"code":"bridge_error","message":"unserializable"}"#.to_string()
            }),
            Err(err) => outcome_json(Err(err)),
        }
    }

    /// The session as a save — see [`Bridge::save_json`]: the save's JSON (an
    /// object with `format`), or `{code, message}` (`not_loaded`, or
    /// `bad_json` for a `frontend` note that is not JSON). A scene tells the
    /// two apart by `has("code")`, as with [`Session::recover`]. Writing it to
    /// a file is the scene's (only Godot can write `user://`).
    pub fn save_json(&self, frontend: &str) -> String {
        let save = match self.bridge.as_ref() {
            Some(bridge) => bridge.save_json(frontend),
            None => Err(BridgeError::NotLoaded),
        };
        match save {
            Ok(save) => save,
            Err(err) => outcome_json(Err(err)),
        }
    }

    /// Load a save's plant — see [`Bridge::from_save`]. `null`, or `{code,
    /// message}`: `bad_save`, `save_format`, `save_diverged`. Like
    /// [`Session::load_scenario`], a refused save leaves the running plant
    /// untouched.
    ///
    /// A save that loads but whose plant came out different from when it was
    /// saved is still `null`; [`Session::load_note`] then says so.
    pub fn load_save(&mut self, json: &str) -> String {
        match Bridge::from_save(json) {
            Ok((bridge, note)) => {
                self.bridge = Some(bridge);
                self.load_note = note;
                outcome_json(Ok(()))
            }
            Err(err) => outcome_json(Err(err)),
        }
    }

    /// What the last save loaded noticed, for the screen to say: "" when
    /// nothing, or that its plant came out different from when it was saved
    /// (an engine changed since). A refused save leaves the last note; a fresh
    /// plant clears it.
    pub fn load_note(&self) -> String {
        self.load_note.clone()
    }

    /// The tick index after the last tick that succeeded — a failed tick does
    /// not move it — or [`MISSING_ID`] when nothing is loaded.
    pub fn last_good_tick(&self) -> i64 {
        match self.bridge.as_ref() {
            Some(bridge) => bridge.last_good_tick() as i64,
            None => MISSING_ID,
        }
    }
}

fn names_json(names: Option<Vec<String>>) -> String {
    match names {
        Some(names) => serde_json::to_string(&names).unwrap_or_else(|_| "null".to_string()),
        None => "null".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::snapshot_fingerprint;

    /// The fingerprint is FNV-1a 64 itself, not merely some hash: the published
    /// test vectors (Fowler, Noll and Vo's FNV test suite, `fnv1a64` of "",
    /// "a" and "foobar"). A save's fingerprint must mean the same bytes on
    /// every build that reads it.
    #[test]
    fn the_fingerprint_is_fnv1a_64() {
        assert_eq!(snapshot_fingerprint(""), "fnv1a64:cbf29ce484222325");
        assert_eq!(snapshot_fingerprint("a"), "fnv1a64:af63dc4c8601ec8c");
        assert_eq!(snapshot_fingerprint("foobar"), "fnv1a64:85944171f73967e8");
    }
}
