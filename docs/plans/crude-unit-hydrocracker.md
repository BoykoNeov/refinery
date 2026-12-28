# Plan: a crude unit feeding a hydrocracker (the first joined-up plant)

Asked by the user (2026-12-08), as the next milestone after M90: "the
joined-up plant", and of three starts, **the crude unit's gas oil feeding a
hydrocracker bed**, so that an upset in the crude unit can be followed into
the reactor. It is the first plant built for the aim in `docs/GAME.md` and
`docs/plans/plant-map-screen.md` slice 4: one plant in which a fault spreads
from unit to unit, each unit still explorable alone.

Written to be carried out by a smaller model in a fresh session. Read
`CLAUDE.md` first; it overrides anything here. **Stop at every ASK FIRST and
put the question to the user in plain words; do not pick for them.**

## What to read first

- `scenarios/crude_unit.toml` (the crude unit, M60.3, DESIGN §65.9) and
  `scenarios/hydrocracker_bed.toml` (the bed, M57.2, DESIGN §62): the two
  plants being joined.
- DESIGN §62.2 (a bed's residence time follows its flow), §62.3 (the four
  lumps: vgo → distillate → naphtha → gas, Song 2017), §62.9 (the bed's two
  steady states and its calm window).
- DESIGN §67.13 and §84.3 (what a column's draw line may hold).
- `crates/scenarios/src/validate.rs`, `require_bed_reactor_plant`; and
  `crates/scenarios/src/build.rs`, the `reactions` match and the draw-line
  check ("a draw line holds only pumps, coolers and check valves").

## What the study found (M91.0, 2026-12-08)

Scratch plants under `W:\temp\claude\m91-study\` (not kept), each the crude
unit with the bed's four lumps added to its components and `reactions =
"hydrocracking"`, run with `refinery run … --ticks 300`/`3000`:

1. **One chemistry model is enough.** The crude unit runs `reactions =
   "none"`; the joined plant runs `"hydrocracking"`, which the bed needs and
   the column never calls. The crude unit's heat model, `thermo = "trouton"`,
   loads and runs the bed (its liquid-service check passed). No engine change
   for either.
2. **A draw line cannot reach the bed.** The gas oil draw through a pump to a
   furnace is refused at load: "a draw line holds only pumps, coolers and
   check valves between the column and its product store". A draw must end at
   a tank, sink or atmosphere. So today the bed is fed from a **feed drum** (a
   tank) that the draw fills; a pump takes the oil from it.
3. **The crude's cuts do not crack** unless one of them IS the cracker's feed
   lump: the model finds its lumps by name and passes every other component
   through unchanged. With the crude's `gas_oil` cut renamed `vgo` (its own
   boiling point, molar mass, density and heat capacity kept), the bed cracked
   it: 1.45 MW of reaction heat at the start, distillate, naphtha and gas in
   its product. No engine change.
4. **The draw is a mixture.** At the crude unit's settings the gas oil draw is
   72 % gas oil, 22.5 % diesel, 3.6 % residue by mass: the diesel and residue
   pass through the bed uncracked.
5. **The flows do not match.** The draw is 14.5 kg/s (0.14 of the crude's
   104 kg/s). The bed as shipped is sized for about 50 kg/s, and the scratch
   pump drew 160 kg/s from the drum, emptying it (135 t → 91 t in five
   minutes). The joined plant needs the bed's feed on a flow loop and the
   drum's level held, and a **bed resized for ~15 kg/s**: at a third of the
   flow the residence time triples, and §62.9's window (about 40 % less feed
   runs it away) says the bed as shipped would run away.
6. **The heat capacity moves the window.** The crude's gas oil carries 1 950
   J/(kg·K), the bed's lumps 3 200: full conversion then heats the oil some
   615 K, not 375. The bed's calm window must be measured again at the new
   size and heat capacity before any story is written.
7. **The preheat is small.** The draw leaves the column at 356 °C; the bed's
   design feed is 365 °C.

## The choices, ANSWERED by the user (2026-12-08)

The four were put with their costs and a recommendation each (the small
option every time); the user chose the larger, more realistic one each time:

1. **A cracker over the crude's own cuts** (not the gas oil cut renamed as
   the cracker's feed). Every cut heavy enough cracks, into the crude's
   lighter cuts: one component list end to end. A new model through
   `ReactionModel`, never an `if`, with its reference test.
2. **No feed drum: the engine changed** so a column's draw line can run
   through a furnace and the bed (DESIGN §67.13's draw lines), an upset in
   the column reaching the bed at once. *Kept for this plant; the mixed
   joined plant of M92.5 takes a feed drum instead (the user, 2026-12-08:
   "do what is closer to reality"; plan `hydrogen-mixed-into-oil.md`).*
3. **On the newest crude unit, the drum plant** (`crude_unit_overhead.toml`,
   M90: its pressure from physics, measured at its reflux drum). Its column
   screen runs 22–47 ms a tick while its pressure moves (§87.3).
4. **With hydrogen**: the bed in its hydrogen loop as M59's plants have it
   (`hydrocracker_hydrogen.toml`, DESIGN §64: a gas pass beside the oil,
   sharing the bed's temperature), so `hydrogen` (and the loop's `water`)
   join the plant's component list, which the crude column carries too.

## Slices (each its own sub-milestone; FULL tier and both corpora wherever
`crates/*/src` changes, CLAUDE.md "Which tests run when")

Engine first, each slice proven on a small fixture or a new test plant
before the joined plant exists; no shipped plant's fingerprint may move.

- **M91.1 the cracker over cuts — DONE 2026-12-08 (DESIGN §88.1).** A new reaction model (a name such as
  `reactions = "hydrocracking_cuts"`): Song 2017's four lumps (§62.3) become
  boiling RANGES; each cut of the slate belongs to the range its boiling
  point falls in; a range's cracking is Song's first-order network, its
  products spread over the cuts of the lighter ranges. Study first, then
  **ASK FIRST**: the range boundaries (from Song's lump definitions) and the
  rule spreading a product range over its cuts (by the feed's own
  proportions, by mass equally, or by a declared table), with what each
  does to the products. Reference test: on a slate of exactly the four lumps
  the new model reproduces `Hydrocracking::song_2017` to the bit; mass and
  energy closed on a crude slate; a cut lighter than every range inert.
  The crude slates have no gas cut lighter than light naphtha (70 °C): the
  joined plant's file declares one.
  *Answered by the user (2026-12-08)*: the ranges 30 / 180 / 370 °C (gas,
  naphtha, distillate, the feed; chosen at common refinery cut points, not
  from Song, whose lumps are named but not bounded; none on a shipped cut's
  boiling point); a cut boiling above 540 °C (the residue) is not fed to the
  cracker (a gas-oil hydrocracker is not built for residue); what forms in a
  range is shared over its cuts by shares declared in the plant file. The
  plant file lists the cuts that take part, each under its range (checked
  against the range's bounds), every other member inert (hydrogen, water,
  the residue). Checked first: the drum plant with a gas cut and hydrogen at
  zero runs as shipped to the printed digit.
- **M91.2 a draw line through a furnace and a bed — DONE 2026-12-08 (DESIGN §88.2).** Today a draw line is
  marched from the column through pumps, coolers and check valves to its
  store (§67.13, §84.3). Study the march and the load-time check first;
  extend them to a furnace (the coil heating the line) and a bed reactor
  (its residence time from the draw's prescribed flow, its heat and
  reaction). **ASK FIRST** if the study finds the change reaches past the
  draw lines (e.g. into the column's own solve). Proven on a small test
  plant; every shipped plant byte-identical.
  *Study (2026-12-08)*: the pressure march compiles a furnace's and a bed's
  outlet pipe as any pipe, and the sweep hands the line's furnace and bed
  the draw (written when the column separates), so their residence time and
  duty need no change. The blocker: every furnace and bed carries a dormant
  hole on its outlet pipe (tube burst, wall failure; always built, the
  failure keys required), and a draw line's flow is prescribed, with no
  way off it. A plain furnace is enough for the ~9 K preheat (no coil
  cells); the bed's hydrogen pass is M91.3's. *Answered by the user
  (2026-12-08)*: **holes leak** on a draw line (over building the line's
  units without one): the march takes the hole's flow at the pressure it
  reaches there, the pipes after it carry the draw less the leak, nothing
  if the hole takes it all (the line's end valve then shut); the column's
  own solve untouched.
- **M91.3 hydrogen beside the crude — DONE 2026-12-08 (DESIGN §88.3).** The hydrogen loop (§64) on a bed whose
  oil comes down a draw line, and `hydrogen`/`water` in a crude slate under
  the column's heat model (`trouton`, `heat_balance`): probe that the column
  runs unchanged with them at zero (Trouton's rule on a component boiling at
  −253 °C), and what reaches the column if any does.
  *Found (2026-12-08)*: one refusal lifted, nothing else; the slate fixed
  for M91.5 as the cuts, then `light_ends`, `hydrogen`, `water` (at zero,
  the drum plant bit-identical); nothing reaches the column, by
  construction. The drum plant already has a node `flare`: M91.5 decides
  whether the loop's depressuring vents to it.
- **M91.4 the bed's window at its new size — DONE 2026-12-08 (DESIGN §88.4).** A probe (not a test, under
  `tools/steptime/prototypes/m91_4/`): the bed on the new model fed the
  drum plant's gas oil as it leaves the column, at its ~15 kg/s, with its
  hydrogen, swept over catalyst volume and heat capacity; the calm window
  per size, as §62.9. **ASK FIRST** with the table: which size.
  *Answered by the user (2026-12-08)*: **8 m³ of catalyst (12 MJ/K, the
  shipped 1.5 MJ/K per m³), at M91.3's hydrogen** — the loop valve Kv 20
  wide open, the gas heater at 375 °C, 2.15 kg/s at 150 bar: the calm bed
  at 394.5 °C, 19 % of the gas oil cracked, 11 K of the oil's preheat
  (10.5 K on the gas heater) before it runs away. For M91.5's stories:
  the crude furnace +20 K leaves it 7 K; the crude feed halved settles
  (the draw 49 K hotter and over half residue, the hydrogen outweighing the
  oil); half the hydrogen runs it away on the calm day. Findings:
  `tools/steptime/prototypes/m91_4/FINDINGS.md`.
- **M91.5 the plant — DONE 2026-12-08 (DESIGN §88.5).** A NEW file, `scenarios/crude_unit_hydrocracker.toml`
  (the drum plant's crude unit; its gas oil down a draw line through the
  preheat furnace and the bed in its hydrogen loop; the product to a sink or
  a tank). Stories, one test per solver: the calm day; the crude unit's
  furnace fired harder (the draw heavier and hotter, the bed warming); the
  crude's feed halved (the draw and the bed's flow with it, its residence
  time growing); the cooling water lost (the column's pressure up); the
  bed's trip and depressuring. Each pins what spreads and how far.
  *Found (2026-12-08)*: no engine change. Settled, the loop passes 2.06 kg/s
  (M91.4 read 2.15 before the separator warmed), so the bed rests at
  395.4 °C with **9.8 K of room on its oil, 9.5 K on the gas heater** (M91.4:
  11 and 10.5); the size kept as chosen, the smaller room reported. The
  shipped trip (depressure at 420 °C) turns the bed at 431–444 °C; the loop
  keeps its own flare (joined to the drum plant's, the plant is refused,
  §3a). Spread: furnace +20 K → bed +5 K, 5.4 K of room left; feed halved →
  bed +18 K, settling; water lost 2 min → bed −4 K, then +4.7 K ten minutes
  later; the bed's trip → the crude unit as its calm twin, within the flow solve's tolerance.
  *Answered by the user (2026-12-08)*: **8 m³ kept** (over re-probing a
  smaller bed or more hydrogen for the old 11 K of room). Asked then about
  the flare refusal, the user chose to lift it the large way: hydrogen
  mixed into the oil, M92 (`docs/plans/hydrogen-mixed-into-oil.md`), first;
  M91.6 and M91.7 resume after it.
- **M91.6 the screens** — landed 2026-12-28 (DESIGN §88.6) on
  `crude_unit_hydrocracker_mixed`, the user's choice. The column screen and the reactor screen each find
  their unit inside the joined plant, Enter on the map handing the running
  plant between them (M84); the map's layout file. Unmeasured keys marked,
  not locked (the user's rule).
- **M91.7 the key range** — landed 2026-12-28 (DESIGN §88.7) — on `crude_unit_hydrocracker_mixed` (probes printing each case as
  it ends, under the hour; DESIGN section, the screens' marks).
  *Known from M91.5 (§88.5)*: the line's pump stopped with its furnace still
  firing bursts the furnace's tubes 24 minutes later (no trip on that
  furnace) and sends the gas oil into the residue draw; a pump key needs
  that case measured and marked.

## Checks at the end

The four gates; the corpus on both solvers; `godot --headless --path .
res://demo/map.tscn -- --auto`; the two screens' `--auto` runs on the new
plant; the close-out box in `docs/MILESTONES.md`.
