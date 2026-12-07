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

## The choices (ASK FIRST, all four before M91.1)

Each with what it changes and the recommendation.

1. **How the crude's cuts reach the cracker.**
   - (a) *The gas oil cut is the cracker's feed* (finding 3). No engine
     change. The diesel and residue in the draw pass uncracked; the products
     are the cracker's own distillate, naphtha and gas, which a column
     downstream could still separate (they are ordinary components).
   - (b) *A cracker over the crude's own cuts*: every cut above a boiling
     point cracks, into the crude's lighter cuts. More realistic, one
     component list end to end. Model work through `ReactionModel` (a new
     model, never an `if`), with its own reference test.
   - Recommended: (a) now, (b) as its own later slice if wanted.
2. **The feed drum.** Required by today's engine (finding 2). A real
   hydrocracker has a feed surge drum, so it is realistic, but a drum delays
   an upset: a change in the gas oil reaches the bed only as the drum turns
   over. Kept small (minutes of hold-up), the upset still arrives. The
   alternative, letting a draw line run through a furnace and a bed, is an
   engine change to the column's draw lines (DESIGN §67.13) and much larger.
   Recommended: a small drum with its level held by a loop.
3. **Which crude unit.** The plain `crude_unit.toml` (fast, simplest), or a
   later one (holdup, product pumps, the pressure plants: more to follow, but
   slower, the overhead plant 22–47 ms a tick while its pressure moves).
   Recommended: the plain crude unit, its column screen fast.
4. **Hydrogen.** The bed as shipped is liquid-full and has no hydrogen
   (§62.7); the hydrogen plants (M59) exist, but hydrogen would then be a
   component the crude unit's column carries too. Recommended: no hydrogen
   in the first plant.

## Slices (each its own sub-milestone; FULL tier and both corpora wherever
`crates/*/src` changes, CLAUDE.md "Which tests run when")

- **M91.1 the bed's window at its new size.** A probe (not a test, under
  `tools/steptime/prototypes/m91_1/`): the bed alone, fed the crude's gas oil
  draw as it leaves the column (its mixture, 356 °C, its heat capacities), at
  ~15 kg/s, swept over catalyst volume and bed heat capacity. Report the calm
  window (feed temperature and flow either side) per size, as §62.9 did.
  **ASK FIRST** with the table: which size (the window's width decides how
  easily the crude unit's upsets run it away).
- **M91.2 the plant.** A NEW file, `scenarios/crude_unit_hydrocracker.toml`
  (never edit the shipped plants): the crude unit, its gas oil to a feed drum,
  a pump, a flow loop on the bed's feed, a level loop on the drum, the small
  preheat furnace, the bed at the chosen size, its product to a sink (or a
  tank). Stories, one test per solver: the calm day; the crude unit's furnace
  fired harder (the column's draws heavier and hotter, the bed warming); the
  crude's feed halved (the drum's level loop cuts the bed's feed, the bed's
  residence time grows); the bed's own trip. Each story pins what spreads and
  how far. Corpus: the new plant runs on both solvers, every other plant
  byte-identical.
- **M91.3 the screens.** The column screen and the reactor screen each find
  their unit inside the joined plant (a screen's `PLANTS` entry naming the
  new file, its nodes by name), and Enter on the map hands the running plant
  between them (M84). The map lays the plant out (a layout file). Unmeasured
  keys marked, not locked (the user's rule).
- **M91.4 the key range** on the joined plant (probes printing each case as
  it ends, under the hour; DESIGN section, the screens' marks).

## Checks at the end

The four gates; the corpus on both solvers; `godot --headless --path .
res://demo/map.tscn -- --auto`; the two screens' `--auto` runs on the new
plant; the close-out box in `docs/MILESTONES.md`.
