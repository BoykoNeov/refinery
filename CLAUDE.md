# Refinery Simulator — Project Guide

Headless, deterministic oil-refinery simulation engine in Rust. Science-based
approximations (pseudo-components, lumped kinetics, network hydraulics).
Frontends: Godot 4 game (GDExtension), CLI batch runner, future dashboards.
Fidelity is swappable per physical concern (simple ↔ complex) via trait
implementations selected in scenario config — never via `if simple_mode`.

## Workspace layout

```
crates/
  core/       # Types, units, plant graph, engine loop, solver TRAITS, snapshots.
              # ZERO heavy deps. Never imports Godot, never imports solvers.
  solvers/    # Trait IMPLEMENTATIONS (flow, thermo, kinetics). core + faer.
  scenarios/  # TOML plant format: schema.rs (document), build.rs (→ Engine),
              # validate.rs (load-time refusals). API re-exported from lib.rs.
  cli/        # `run` one scenario to JSON snapshots; `corpus` runs every
              # scenario: iterations, wall time, per-plant fingerprint.
  godot-ext/  # GDExtension adapter. The ONLY crate that knows Godot exists.
tools/        # steptime: per-tick wall time through the boiling stories, and
              # profile/story-diff scripts (own workspace; M56, DESIGN §61).
demo/         # Godot scenes: menu, five hand-drawn screens, the plant map;
              # screen.gd is what they share (the way in and out, the window)
docs/         # GAME.md (what a game still needs; visual direction) and
              # plans/ (one plan per item, written for a smaller model),
              # DESIGN.md (architecture + physics), ROADMAP.md (milestones),
              # DEFERRED.md (open hurdles, un-defer triggers — read before
              # scoping a slice), MILESTONES.md (close-out reports, newest first)
scenarios/    # *.toml plant definitions
.github/      # CI: fmt, clippy, test, godot-feature lint, corpus
```

## Hard architectural rules

1. **`core` is sacred.** No Godot types, no solver implementations, no I/O
   beyond serde. If `core` must change to satisfy a frontend, the adapter is wrong.
2. **Fidelity = trait impl selection.** `FlowSolver`, `ThermoModel`,
   `ReactionModel` are traits in `core`; impls live in `solvers`; scenario TOML
   picks which. `if fidelity == Simple` in shared code is a bug.
3. **Determinism is non-negotiable.**
   - Fixed timestep. Same scenario + same seed ⇒ bit-identical snapshots.
   - NEVER iterate a `HashMap`/`HashSet` in simulation code. Use `Vec`,
     `BTreeMap`, or `IndexMap`.
   - No parallelism in the tick loop (float reduction order). Revisit only
     with benchmarks and a determinism plan.
   - No wall-clock time or thread randomness in `core`/`solvers`; randomness,
     if ever needed, comes from a seeded RNG in engine state.
4. **SI units internally, everywhere.** Kelvin, Pascal, kg/s, m³, J. Unit
   newtypes from `core::units` are mandatory in public APIs — a bare `f64`
   crossing a crate boundary is a review failure. Display units only at
   frontend boundaries.
5. **No panics in the engine.** `core` and `solvers` return
   `Result<_, SimError>`. `unwrap`/`expect` only in tests and `cli`. A diverging
   solver is an `Err` with diagnostics — check for NaN/Inf after every solve.
6. **Frontends consume snapshots.** `Snapshot` is plain serde data. Commands in
   through `Engine::apply(Command)`, state out through `Engine::snapshot()`.

## Physics/numerics decisions (made — don't relitigate casually)

- **Quasi-steady hydraulics:** pressures/flows re-solved to steady state each
  tick (Newton on the network); only slow states integrate (inventories,
  temperatures, compositions). No pressure waves.
- **Crude = pseudo-components:** ~10–30 boiling-point cuts (Tb, MW, density).
- **Reactions = lumped kinetics** (e.g. 4-lump FCC), fixed-step RK4 per tick.
- **Network solve:** node pressures unknowns, branch flows from element
  characteristics (valve Cv, pump curve, pipe resistance), Newton–Raphson, faer.
- **Damage:** a leak is an extra edge to an `Atmosphere` sink; a fire is a heat
  source on a node. No special-case physics.

## Commands

```
cargo build --workspace
cargo test  --workspace -- --skip slow_       # FAST tier: every commit (~1 min)
cargo test  --workspace                       # FULL: + the slow_ tier (~10 min since M90.2's overhead plant; its screen replay at most ~4 min after M90.3)
cargo test  -p refinery-scenarios --test suite crude_unit::   # one file's tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo test -p refinery-solvers --release      # CI only: same tests, release mode
cargo run -p refinery-cli -- run scenarios/<file>.toml --ticks 6000
#   (relief_twin_vessels.toml is the M21 demo: add --solver simple)

# Corpus: every scenario's worst iterations/tick, wall time, snapshot fingerprint.
# --out before a change, --baseline after = "byte-identical" as an exit code.
# Release (wall time is a column). Baselines match by plant NAME only, so keep
# one baseline per fidelity — mixing them reads "moved" and fails. --jobs 16
# runs plants in parallel (~20–25 s on Newton, set by crude_unit_boiling and
# crude_unit_wet; on the game solver longer, set by crude_unit_stripped —
# DEFERRED A29; fingerprints unchanged, the wall
# column then meaningless — use --jobs 1 when wall time is the measurement).
cargo run --release -p refinery-cli -- corpus scenarios --ticks 6000 [--solver simple]
cargo run --release -p refinery-cli -- corpus scenarios --ticks 6000 --jobs 16 \
    --solver newton --baseline B/newton.json --out B/newton.json
```

**Which tests run when** (all at below-normal priority):

| when | what |
|---|---|
| while editing | the touched area: `--test suite <module>::`, or `-p <crate> --lib` |
| every commit with code | FAST tier, clippy, `fmt --check` (docs-only commits: none) |
| a commit that changes `crates/*/src` | FULL tier, plus the corpus on BOTH fidelities against the rolling baseline |
| a slice that adds code and tests | plus the targeted mutation pass (`--test suite <module>::` per mutation) |
| CI, every push | everything, incl. the release property tests |

- **Test layout.** Each crate's integration tests are ONE program,
  `tests/suite.rs`, each file a module (`#[path]`); add a new test file there
  or it never runs (`autotests = false`). Tests run in parallel across files.
  `[profile.test]` optimizes the workspace's crates (results unchanged).
- **The slow tier is a name prefix**: a test that takes ≥ 2 s of CPU is named
  `slow_…`; the FAST tier skips it with `--skip slow_`. A test that loops over
  both solvers is written as one `#[test]` per solver, so the halves run in
  parallel.
- **The rolling corpus baseline** lives in `W:\temp\claude\refinery-corpus\`
  (`B` above), one file per fidelity, always the LAST COMMITTED engine's
  fingerprints: an engine commit checks `--baseline` and refreshes it with
  `--out` in the same run. Kept on purpose across sessions (not temp cleanup);
  if it is missing, rebuild it once from a clean worktree of HEAD. A move the
  user approved is committed with its refreshed baseline.

CI runs the four gate commands, the godot-feature clippy, the release property
tests and the corpus under both fidelities. No baseline is committed, so CI only
asserts every plant runs; the before/after comparison is local, per the table.

**Godot.** `godot-ext` builds by default as its pure-Rust bridge only; the gdext
binding is behind the `godot` feature (needs Godot ≥ 4.7):

```
cargo build  -p refinery-godot-ext --features godot --target-dir target/godot --profile godot
cargo clippy -p refinery-godot-ext --features godot --all-targets -- -D warnings
```

- Run that clippy (and record it) whenever the binding changes — the workspace
  lint never sees the binding.
- `--target-dir` is REQUIRED: the crate is `cdylib`+`rlib`, so `cargo test
  --workspace` would overwrite Godot's `.dll` with a feature-off build. Symptom:
  `GDExtension entry point 'gdext_rust_init' not found`.
- `--profile godot` (M64.4): the engine optimized in the library the editor
  loads (`target/godot/godot/`); unoptimized, the stripped crude unit's column
  screen ran ~8 times slower. Same numbers to the bit.
- After cloning, open the editor once so it writes `.godot/extension_list.cfg`
  (else: a GDScript parse error naming nothing relevant). Its nonzero exit is a
  harmless shutdown crash.

```
godot --headless --path . --editor --quit    # once, after cloning
godot --path .                               # the menu: every screen and plant (Esc in a screen returns to it, F11 full screen; I on any screen: the plant's description, M87)
#   menu screenshot: --quit-after 3000 -- --shot=W:/temp/claude/<task>/menu.png [--select=<plant stem>]
#   the plant running waits behind the menu: its green rows (and the map's row) carry on with it, every other row and a screen's number keys start a plant over
#   menu round trip, scripted: <screen> -- --escape=<tick>,…  (Esc pressed at those ticks; the menu presses Enter on the green row for that screen, or with --shot= saves a picture)
godot --headless --path . res://demo/plant.tscn -- --auto   # the M6.2 demo; ends at t=350
godot --path . res://demo/map.tscn           # the plant map: any shipped plant drawn from its snapshot (the mouse inspects, M78; clicks and keys work it, M79; M takes a loop's valve by hand, M80; Ctrl+drag moves a node, Ctrl+S keeps it in demo/layout/<plant>.json, M81; Enter opens the screen that draws the plant running, on the same running plant, and Enter there comes back, M84)
#   screenshot: --quit-after 4000 -- --plant=<stem> --shot=W:/temp/claude/<task>/x.png [--hover=<node or pipe> --scroll=<lines> --pick=<valve/furnace/cooler> --zoom=<factor> --point=<x>,<y>]
#   M88: the field may outgrow the screen — wheel zooms (Shift+wheel scrolls the panel), right/middle-drag scrolls, Home fits; a load opens fitted (a plant inside the page: 1 : 1, as before)
godot --headless --path . res://demo/map.tscn -- --hands --plant=<stem> [--hands-at=<tick>] [--break-at=<tick>]   # M79: valve, pump, furnace, pipes, loops, trips worked; M92.4f: the compressor; M80: a loop-held valve taken by hand; every answer printed
godot --headless --path . res://demo/map.tscn -- --auto     # every plant loaded, laid out, run 200 ticks; nonzero if one stops or a layout file is stale
#   [--routes]: each plant's routed pipes fingerprinted (M88) — diff before/after a router or layout change to see which plants moved
#   M81 layout, scripted: -- --plant=<stem> --drag=<node>@<x>,<y> [--save-layout] [--layout-dir=W:/temp/claude/<task>]
#   M84 hand-over, scripted: --quit-after 1500 -- --plant=crude_unit_loops --enter=40,120,200   (Enter pressed at those ticks; each screen prints the tick it took the plant over at)
godot --path . res://demo/furnace.tscn       # the M39 furnace screen (keys on screen)
godot --headless --path . res://demo/furnace.tscn --quit-after 20000 -- --auto [--plant=burnout]
godot --path . res://demo/pump.tscn          # the M51 pump screen (keys on screen)
godot --headless --path . res://demo/pump.tscn --quit-after 20000 -- --auto [--plant=boiling|gaslock] [--break-at=230]   # M76: break the plant, see it recover
#   M77: [--save-at=120 --save-file=W:/temp/claude/<task>/pump.json], then [--continue --save-file=…] prints the same lines after 120 (F5/F9 save and load by hand)
godot --path . res://demo/reactor.tscn       # the M57.5 reactor screen (keys on screen; 4 = M58 wall; 5/6 = M59 hydrogen)
godot --headless --path . res://demo/reactor.tscn --quit-after 400000 -- --auto [--plant=trip|quench|wall|hydrogen|h2quench]
godot --path . res://demo/column.tscn        # the M60.4 column screen (keys on screen; 1 crude unit, 2 hot feed, 3 overheated, 4 M64 stripped, 5 M66 cold, 6 M72 loops, 7 M73 trays, 8 M74 holdup, 9 M75 overfill, 0 / - M86 holding plants with product pumps, F1–F5 the pumps, their other keys on but untested and saying so, §84.7; = M89 pressure plant: O/L U/J water, A/Z feed, M H the loops' modes, §86.3; \ M90 the drum plant, the same keys, §87.2)
godot --headless --path . res://demo/column.tscn --quit-after 40000 -- --auto [--plant=crude|hot|overheated|stripped|cold|loops|trays|holdup|overfill|pumps_grade|pumps_lifted|pressure|overhead]
```

## Testing

- **Invariant property tests (proptest) are the backbone.** For any random
  valid network: mass in = mass out + accumulation (per component); no negative
  inventories, pressures or temperatures; solver converges or returns Err —
  never NaN.
- **Reference cases:** each unit model gets ≥ 1 test against a hand calculation
  or published example (cite the source). Keep them in
  `crates/solvers/tests/reference/`.
- **Golden snapshots:** scenario + N ticks ⇒ stored snapshot, `approx`
  tolerances (exact for determinism checks).
- Fixing a solver bug: first add a failing test reproducing it.

## Conventions

- Rust 2021, `rustfmt` defaults. Descriptive names (`inlet_pressure`, not
  `p_in`) except in tight math kernels mirroring a paper — then cite it.
- Every physical equation gets a comment naming its law/source
  (e.g. `// Valve flow: Q = Cv * sqrt(dP / SG), ISA-75.01`).
- `thiserror` in libraries, `anyhow` only in `cli`.
- Public APIs get `///` docs with units of every quantity.
- PR-sized changes: one unit model, solver improvement or refactor at a time.
  Update `docs/DESIGN.md` when interfaces change.
- **Never add a loop or trip to an existing scenario file** — the existing
  files are the regression anchor (it would move their corpus fingerprint).
  Each slice ships a NEW file or an inline test fixture.

## Git & commits

- Conventional Commits (`feat:`, `fix:`, `chore:`, `docs:`, `refactor:`,
  `test:`), scope optional.
- Every commit builds and passes the FAST tier, `cargo clippy -D warnings`,
  `cargo fmt --check`; a commit touching `crates/*/src` passes the FULL tier and
  the corpus too ("Which tests run when"). `Cargo.lock` is committed.

## Current milestone

Work only on the current milestone unless asked. **Current: M92 — hydrogen mixed into the oil (plan `docs/plans/hydrogen-mixed-into-oil.md`, the user's pick 2026-12-08): gas and liquid in one stream as a part a plant selects, no working plant changed, then a new plant; slices M92.0 the study (done; the user: hydrogen dissolves by Guo 2022's pure-compound fits on paraffin stand-ins (likely high for a real gas oil, DESIGN §89.1), BOTH layouts — mix then heat, heat then mix — a plant's choice with a demonstration plant each, a feed drum on the joined plant), M92.1 the mixed stream in a line (landed, `line_flash = "equilibrium_with_gases"`, DESIGN §89.1), M92.2 a furnace and a trickle bed (M92.2a the furnace landed, DESIGN §89.2; M92.2b a hole in a mixed line modelled (landed, Leung's jet, DESIGN §89.3), M92.2c the bed (landed, DESIGN §89.4: both phases crack at the liquid's residence time, the hydrogen it consumes goes into the products; M92.2d: its reaction heat anchored at 390 °C, the user's "closer to reality", B70 closed, B71/B72 stated)), M92.3 the high-pressure separator (M92.3a the drum in its working range landed, `type = "separator"`, DESIGN §89.5; M92.3b full it carries liquid over, dry it blows gas through (landed, DESIGN §89.6; a drum with no gas left still refused, B76)), M92.4 standalone mixed hydrocrackers (one per layout; M92.4a a check valve on a mixed line landed, DESIGN §89.7; M92.4b the recycle compressor landed, DESIGN §89.8: it trips on liquid, or by a toggle runs on and takes damage; M92.4c coolers on a mixed line landed, DESIGN §89.9; M92.4d the closed mixed loop on the game solver landed, DESIGN §89.10, both plants drafted in `tools/steptime/prototypes/m92_4/`; M92.4e the first plant landed, `hydrocracker_mixed` (three beds with cold-gas quenches, methane in the makeup, 61 % cracked, the user's "deeper cracking first"), DESIGN §89.11–§89.12; M92.4f the second landed, "heat, then mix", `hydrocracker_mixed_hot_gas`, and the compressor's keys on the map, O L F, DESIGN §89.13), next M92.5 the joined plant mixed ("mix, then heat", the user's pick 2026-12-26; M92.5a `line_flash = "none_with_gases"` landed, DESIGN §89.14; the plant drafted and STOPPED by its stop rule, its bed no longer running away and the crude's upsets barely reaching it: `tools/steptime/prototypes/m92_5/FINDINGS.md`, the user to choose its stories).** **Paused after M91.5: M91 — the first joined-up plant, a crude unit's gas oil feeding a hydrocracker bed (plan `docs/plans/crude-unit-hydrocracker.md`): M91.0 the study done; the user chose (2026-12-08) a cracker over the crude's own cuts, a draw line through a furnace and the bed (no feed drum), the drum plant `crude_unit_overhead` as base, and hydrogen; slices: M91.1 the cracker over cuts (landed, `reactions = "hydrocracking_cuts"`, DESIGN §88.1), M91.2 the draw line (landed, furnaces and beds on a line, its holes leaking, DESIGN §88.2), M91.3 hydrogen beside the crude (landed, a line bed in its hydrogen loop, the joined slate at zero bit-identical, DESIGN §88.3), M91.4 the bed's size (probed; the user chose 8 m³ at M91.3's hydrogen, 2.15 kg/s, DESIGN §88.4), M91.5 the plant (landed, `crude_unit_hydrocracker`, its five stories, DESIGN §88.5; settled the hydrogen is 2.06 kg/s and the bed's room 9.8 K, not 11; the user kept 8 m³), M91.6 the screens and M91.7 the key range (both resume after M92); still open: plan Level 2.0 (the light-ends probe), DEFERRED C38 (a vacuum breaker or make-up gas)** (C30's base side is still open; C37, the six older crude units' product pumps; `docs/plans/` lists the review's plans; the user's aim, 2026-11-19: one complex plant that shows a fault spreading — next would be a screen finding its unit inside a bigger plant, and a plant joining the units).
**Latest closed: M90 (2026-12-07)**: the overhead's own pressure drops — the loop holds the reflux drum, the column's top 0.57 bar above it (`crude_unit_overhead`, the column screen's `\` key); the faster pressure search (C40); the key range measured: all 127 cases run on the fixed engine, the one refused walk freed by a fix to the drum's settle that touched no other case (C43). Every close-out report is at the top of `docs/MILESTONES.md`; read the relevant one
before touching that milestone's code. When a milestone closes, write its box at
the top of `docs/MILESTONES.md` and update only the line above.

`docs/ROADMAP.md` and `docs/DESIGN.md` are huge (~0.5 MB / ~1.1 MB): never read
them whole. `grep -n '^## M' docs/ROADMAP.md` and read only the section needed.
