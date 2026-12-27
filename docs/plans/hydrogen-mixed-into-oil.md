# Plan: hydrogen mixed into the oil (gas and liquid in one stream)

Asked by the user (2026-12-08), after M91.5. The joined plant's loop could
not vent to the crude unit's flare, because "a gas system cannot be joined
to a liquid one" (DESIGN §3a). Given three ways to lift that (a shared flare;
a shared flare header pipe; hydrogen really mixed into the oil), the user
chose **the third**: "work on 3, in different slices if too big. then
implement in a new plant." With it:

- **No working plant changes.** The new behaviour is a part a plant SELECTS
  (CLAUDE.md rule 2: a trait implementation picked in the file, never an
  `if`). Every shipped plant keeps what it selects today and stays
  byte-identical on both solvers.
- **The joined plant's bed stays at 8 m³** (the user, 2026-12-08: "keep
  it"). On the new plant its room before it runs away is measured again and
  its stories pinned again; it is not resized. **Stop rule**: that answer
  was given on the side-by-side model's numbers. If on the mixed model the
  8 m³ bed has no calm state, or its room moves by more than a few kelvin
  from M91.5's 9.8 K, stop and ask; do not quietly resize or re-pin.
- **A new plant** carries it, not `crude_unit_hydrocracker.toml`.
- The user is open to other ideas: offer them at the ASK FIRST points, with
  costs, never instead of asking.

Written to be carried out by a smaller model in a fresh session. Read
`CLAUDE.md` first; it overrides anything here. **Stop at every ASK FIRST and
put the question to the user in plain words; do not pick for them.**

## Decided by the user after the study (2026-12-08)

Findings: `tools/steptime/prototypes/m92_0/FINDINGS.md`.

- **(a) Hydrogen dissolves, by Guo 2022's pure-compound fits on paraffin
  stand-ins for the cuts** ("yes"; not the paper's own formula for a cut,
  which as printed fails, and likely on the high side for a gas oil with
  rings: DESIGN §89.1): Guo et al.,
  *Petroleum Science* 19 (2022) 363–374, doi:10.1016/j.petsci.2021.10.020,
  H = a + b·x + c·T. Its constants are in the paper's supporting
  information, NOT yet read: M92.1 starts by reading it. If it cannot be
  reached, stop and ask (do not fit the figure by eye and call it the
  paper's law). Study item 2: about 13–22 g/s dissolves at the separator
  against 61 g/s consumed.
  *Read 2026-12-08 (FINDINGS §2b)*: the per-compound fits reproduce the
  paper; its bulk-property correlation does not, so it is not used; the law
  breaks above about 310 °C. **The user (2026-12-08): above a compound's
  hottest measured temperature, hold the solubility at that temperature**
  (Fig. 2's hottest points: dodecane 137.75 °C, octadecane and eicosane
  150.05 °C, for the paraffins that stand in for our cuts: kerosene →
  dodecane, diesel → octadecane, gas oil and heavier → eicosane). Each
  cut's hold temperature is per-cut data in the plant file, one number to
  change.
- **(b) Both layouts, a plant's choice** ("since both variants appear in
  real life, do both, togglable in custom plants, separate plants for
  demonstration if needed"):
  - **mix, then heat**: the recycle hydrogen joins the oil before the feed
    furnace; one furnace (about 10 MW on the joined plant) heats both;
  - **heat, then mix**: the hydrogen heated alone in its gas heater, the oil
    in its own furnace, the two meeting just before the bed.
  In the engine neither is a switch: both are plant layouts, and a plant
  file picks one by where it puts the junction. So the engine must carry a
  furnace on a mixed line (the first) AND a junction just before a bed (the
  second); each layout gets its own demonstration plant.
- **(c) The feed drum** ("do what is closer to reality"): real hydrocrackers
  take their feed from a feed surge drum, so on the joined plant the gas
  oil draw fills a low-pressure feed drum and a high-pressure charge pump
  takes from it. This re-opens the user's M91 "no feed drum" choice, by
  their own decision; crude-unit upsets still reach the bed, minutes later
  and smoothed by the drum.
- **The selectable part** (left to me): a new value of the existing line
  flash setting (`[fidelity] line_flash`), e.g. `"equilibrium_with_gases"`,
  so every plant that names `"none"` or `"equilibrium"` keeps today's
  behaviour bit for bit. The phase guard (§3a) is lifted only on a plant
  selecting it.

## What this replaces, and what it closes

Today a hydrocracker bed's oil and hydrogen run as **two streams side by
side** (DESIGN §64.2, M59 decision 5, ledger D14): the oil in its line at the
oil's pressure, the hydrogen in its own loop through a "hydrogen pass" at
the loop's pressure, the two sharing only the bed's temperature. A real
hydrocracker mixes them: the recycle hydrogen joins the oil before the feed
furnace, the two flow through the furnace and the bed together at ONE
pressure (a trickle bed), and a high-pressure separator after the cooler
splits the gas, which the recycle compressor takes back, from the liquid
product. What that changes for a player:

- depressuring lowers the oil's pressure too (D14's stated compromise gone);
- the cracked light ends join the gas and ride round the recycle, so the
  hydrogen's purity falls unless a purge bleeds them (D16);
- the separator is a drum holding gas and liquid at one pressure: its level
  and its pressure are both states (ledger B11, never built);
- the furnace and the bed carry a two-phase stream (B3's stream paths: the
  engine's first mixture of a gas member with liquid cuts).

Ledger rows this works on: **B3** (two phases in one stream: here a gas
member with liquids), **B11** (a pressurised two-phase holdup), **D14** (one
pressure through the bed), **D16** (light ends in the recycle, the purge).
Say in each slice's DESIGN section which part of which row it closes, and
which part stays open (§14's rule: "a milestone that closes part of a row
must say which part").

## What exists to build on (read these first)

- DESIGN §3a (the single-phase rule and why), §14 (the two-phase holdup,
  M12: a vented tank's boil-off), §58 (M53: a liquid line that partly boils;
  `[fidelity] line_flash = "none" | "equilibrium"`, `LineFlashModel` in
  `core/src/traits.rs`, `EquilibriumLineFlash` in `solvers`;
  `Stream::vapour_fraction` and `latent`; the homogeneous density
  `1/ρ = q/ρ_v + (1 − q)/ρ_l` re-flashed at every trial pressure; what a
  flashing plant may hold, `require_line_flash_plant` in
  `crates/scenarios/src/validate.rs`).
- DESIGN §62 (the bed: residence time from the feed's liquid volume, §62.2;
  the exact cracking solution, §62.3/§62.9), §64 (the hydrogen loop, the
  pass, the factor `f = (p_H2/p_ref)^½`, consumption, the quench, the trip),
  §88.1–§88.5 (M91: the cracker over cuts, draw lines through a furnace and
  a bed, the joined plant).
- `crates/scenarios/src/validate.rs`: `plant_phases` (the connected-
  component guard), `require_bed_reactor_plant`, `require_gas_machines`.
- `Composition::phase` (`crates/core/src/components.rs`) and its about
  twelve readers in `core`, `solvers` and `scenarios` (grep `\.phase(`):
  each is a place a mixed stream must be answered or refused.
- `scenarios/hydrocracker_hydrogen.toml` (the side-by-side loop) and
  `scenarios/crude_unit_hydrocracker.toml` (the joined plant, M91.5).

## Checked before writing this (2026-12-08)

- "A sink joins nothing" (each line ending at a shared flare) changes no
  shipped plant's phase map: all 79 plants loaded with that rule, no node's
  phase moved. Kept for reference; option 1 was not chosen.
- A sink is a plain pinned pressure and pushes its declared contents back up
  a line when the plant side falls below it (D21: about 0.02 kg/s of
  hydrogen back into a vented loop). Only a leak's back-flow is refused
  (`network::finalize`).
- A pipe's starting phase is taken from the node it flows out of
  (`build.rs` step 3a, `seed_component_index`).

## Slices (each its own sub-milestone; FULL tier and both corpora wherever
`crates/*/src` changes, CLAUDE.md "Which tests run when")

Engine first, each slice proven on a small test plant; no shipped plant's
fingerprint may move. The order may change if the study says so: say so,
and why, before changing it.

- [x] **M92.0 the study** (done 2026-12-08: findings in
  `tools/steptime/prototypes/m92_0/FINDINGS.md`; the answers above) (probes, not tests; under
  `tools/steptime/prototypes/m92_0/`, findings in a `FINDINGS.md` there).
  1. **The oil evaporating into the hydrogen, by the engine's own
     equilibrium — first.** By moles the hydrogen dominates (about
     1 000 mol/s against some 50 mol/s of oil), so at 150 bar and the bed's
     ~395 °C the draw's lighter cuts (about 22 % diesel) partly evaporate
     into it. That moves the bed's liquid flow, its residence time and its
     heat balance, and so the stop rule above. A hand Rachford–Rice flash
     with the K-values the engine's heat model (`trouton`) already gives,
     the hydrogen as a non-condensing gas: the vapour's share by mass and
     volume, and what stays liquid, at the furnace inlet and outlet, in the
     bed, and at the separator's ~50–65 °C.
  2. **How much hydrogen dissolves in the oil**, from a published source:
     hydrogen solubility in gas oils or heavy-oil fractions at 100–200 bar,
     40–400 °C (Cai, Shaw et al. measured heavy-oil cuts; the API Technical
     Data Book's procedure for petroleum fractions; Grayson–Streed, the usual
     K-value method for high-pressure hydrocracker separators; hydrogen in
     n-hexadecane as a pure-compound check). Against what Trouton's rule on a
     −253 °C boiler gives (effectively none). Cite only what was read; say
     what was not reachable.
  3. **The engine paths a mixed stream reaches**: every reader of
     `Composition::phase`, `mixture_density`, the flow solve's gas and
     two-phase branches, the furnace's and the bed's sweep, the draw lines
     (§88.2). For each: what it does with a mixed stream today (refuse,
     misread, fine), and what the change is. Sized, so the slices below can
     be re-cut. Two in particular:
     - **The heat books of a gas member.** M53's settle starts from a
       liquid-equivalent temperature, which assumes every member has a
       liquid state on the saturated-liquid datum (`T_REF`,
       `Stream::latent`). Hydrogen has none at these temperatures; through
       M53's flash, Trouton's rule would book it a latent heat that every
       gas-only part of the plant (the compressor, the loop) never carries,
       and the books would break on any pipe from the mixed part into a
       gas-only one.
     - **`VapourShare` carries no phase compositions** (only the mass
       share, the latent heat and the liquid-equivalent temperature). The
       separator's two outlets, the bed's hydrogen pressure and the
       compressor's gas all need the vapour's and the liquid's
       compositions. One owner: carried on the stream, or re-flashed at
       each unit (the type's own comment warns that re-deriving the split
       downstream does not close the books).
  4. **How the oil reaches the loop's pressure on the joined plant**: the
     draw leaves the column near 2 bar; the loop runs at 150. A charge pump
     on the draw line, or a feed drum the draw fills with a pump in the
     network taking from it. **A feed drum re-opens the user's M91 choice**
     ("no feed drum", 2026-12-08): present it as that, not as neutral. And a
     draw line's pressure march reads a liquid's density (C34), so hydrogen
     joining a prescribed-flow line cannot be marched as it stands.
  5. **The cost of a flash in the flow solve**: M53 re-flashes at every
     trial pressure with a central difference; a Rachford–Rice per mixed
     edge per iterate is new cost, and the joined plant already runs
     22–47 ms a tick. Measured on a scratch plant. The whole study inside
     the one-hour machine budget.
  **ASK FIRST** with the findings:
  (a) **the hydrogen's heat books** — a gas that never condenses (always
  vapour, no latent heat, entering the flash as an inert member) or
  dissolving by the published law (some hydrogen leaves with the liquid;
  one more cited constant and a heat of solution);
  (b) the name and shape of the selectable part (likely a new flash, not
  M53's with a third value: say what the study found);
  (c) whether the study re-cuts the slices.

- [x] **M92.1 the mixed stream in a line.** *(Landed 2026-12-08, DESIGN §89.1: `line_flash = "equilibrium_with_gases"`, the test plant `crates/scenarios/tests/gas_liquid_line_reference.rs`, every shipped plant byte-identical.)* First read Guo 2022's
  supporting information for the solubility constants (decision (a)); the
  hydrogen's equilibrium ratio from that law (K = y/x, with x from H at the
  stream's pressure and temperature), its heat of solution named or its
  neglect said and sized. A gas member flowing in one
  stream with liquid cuts, its share of vapour from the chosen equilibrium;
  where two lines meet (hydrogen into oil) the mixture settles; valves and
  pipes pass it at its homogeneous density (M53's, its slope carried). The
  phase guard lifted ONLY on a plant that selects the new part; every
  reader of `Composition::phase` answered or refusing by name. Test plant:
  hydrogen and oil from two supplies meeting at a junction, through a pipe
  and a valve to a destination; books closed to rounding (mass per
  component, energy); both solvers agree; a hand calculation of the split.
  Every shipped plant byte-identical.

- [x] **M92.2 a furnace and a bed on a mixed line.** *(M92.2a, the furnace, landed 2026-12-08, DESIGN §89.2: a coil in cells wherever liquid reaches it, a lumped hydrogen heater allowed, an open hole in a mixed line halting by name pending the user; M92.2b, the mixed leak, landed 2026-12-08, DESIGN §89.3: Leung's jet from two flashes of the mixture, the hydrogen isothermal in it, 9.3 % under the isentropic case on the test hole (DEFERRED B68); M92.2c, the bed, landed 2026-12-08, DESIGN §89.4: the hydrogen read from the bed's own stream at its partial pressure, the liquid's residence time, the consumed hydrogen into the products spread by each lump's `y·uptake`, the outlet settled at the bed's pressure; the datum's heat from consumed hydrogen measured, 4.76 MJ/kg, adding 43–67 % to a settled bed's rise and moving the runaway edge from above 375 °C inlet to below 370 (DESIGN §89.4's table); M92.2d, the user's "closer to reality" (2026-12-08): the reaction heat anchored at 390 °C, Kirchhoff's slope from there (B70 closed; B71 the heat per kg of hydrogen about half the published figure, B72 the slope an upper bound); a feed with no liquid and a demand above the hydrogen present refused (B69).)*
  *Asked 2026-12-08 after M92.2a, the user's answers:* **(5) the hydrogen
  the bed consumes goes INTO the products the same tick** (taken from the
  stream's hydrogen, total mass kept; over §64.11's pressure-driven sink,
  which lags a tick and would need the flow solve to take hydrogen alone
  from a mixed node; the product then weighs about 0.4 % more than the oil
  fed, so M92.4's comparison with the side-by-side plant differs by that);
  **(6) a hole in a mixed line is MODELLED NOW** (over halting by name), a
  sub-slice before the bed. Re-cut: **M92.2b the mixed leak**, **M92.2c the
  trickle bed**. The furnace heats both
  phases (the vapour share moving with the temperature): decision (b)'s
  "mix, then heat". A junction just before the bed, a heated gas meeting a
  heated oil: "heat, then mix" (M92.1's junction, its settle at bed
  temperatures). Both on test plants. The bed as a
  trickle bed: its residence time from the LIQUID's volume (§62.2's rule,
  kept); its hydrogen pressure read from its own stream (the hydrogen's
  share of the vapour × the pressure), so `f = (p_H2/p_ref)^½` keeps its
  meaning; the hydrogen it consumes taken from its own stream; the light
  ends it forms joining the vapour. A bed on a mixed line has no hydrogen
  pass (the side-by-side pass stays as it is for the plants that use it).
  **ASK FIRST**: does the oil that evaporated into the hydrogen crack (both
  phases at the liquid's residence time, or the liquid only; study item 1
  says how much it moves the conversion), and whatever new parameter the
  study finds the bed's heat or residence rule needs.
  *Asked 2026-12-08 with the hand split at the bed (395 °C, 150 bar, the
  joined plant's feed: 14.7 % of the gas oil and 37.9 % of the diesel
  vapour, about 19.5 % of the oil):* **the user: both phases crack, at the
  liquid's residence time.** The same day the user confirmed the hold rule
  as built: each cut held at its own paraffin's hottest measured point
  (137.75 °C, 150.05 °C), not one 200 °C for all. Test plant: a supply of oil and hydrogen, a furnace, the
  bed, a destination; the bed's steady state against a hand calculation;
  the shipped hydrogen plants byte-identical.

- [x] **M92.3 the high-pressure separator.** *(M92.3a, the drum in its working
  range, landed 2026-12-23, DESIGN §89.5. The user, asked 2026-12-23: at its two
  ends the drum does **the real thing**, liquid carried over into the gas line
  when full, gas blown through the liquid valve when dry. That is **M92.3b,
  landed 2026-12-23, DESIGN §89.6**; only a drum with no gas at all is refused
  (B76). M92.4 must then say what the
  recycle compressor does when liquid reaches it, and admit a check valve on
  a mixed line: an overfilled drum pushes oil back into a weaker hydrogen
  supply, B75.)* A closed drum holding gas and
  liquid at one pressure (B11): its liquid level and its gas inventory are
  both states; its pressure comes from the gas in the space the liquid
  leaves; what arrives is flashed at the drum; the gas leaves at the top,
  the liquid at the bottom (a level loop on its outlet valve). Likely the
  largest slice: split it if the study says so. **ASK FIRST**: what the
  drum does when it fills with liquid or runs dry of it (refuse, carry
  liquid over, blow gas through), with a recommendation. Test plant: a
  mixed supply into the drum, a gas outlet to a destination, a liquid
  outlet on a level loop; the drum's pressure against a hand calculation
  (ideal gas in the free space); books closed.

- [x] **M92.4 the loop closed, standalone plants, one per layout.** *(Re-cut
  2026-12-24: **M92.4a** a check valve on a mixed line, landed, DESIGN §89.7;
  **M92.4b** the recycle compressor on the separator's gas, landed, DESIGN §89.8
  (the user, 2026-12-24: it trips on liquid by default, as a real machine is
  protected; running on and taking damage is an option, toggled while the plant
  runs); **M92.4c** coolers on a mixed line, landed,
  DESIGN §89.9; **M92.4d** the closed mixed loop on the game solver, landed,
  DESIGN §89.10: both plants, drafted in `tools/steptime/prototypes/m92_4/`,
  now run on both solvers;
  **M92.4e** "mix, then heat"; **M92.4f** "heat, then mix". **ASK** with
  M92.4e: the purge story needs a product lighter than the slate's (its gas
  dissolves in the cold oil, the recycle staying 99.9 % hydrogen). *The user: one
  light gas. Methane added 2026-12-24, DESIGN §89.11: the engine carries it, but the
  oil carries it away and an open purge makes the gas slightly dirtier. The user:
  deeper cracking first. **M92.4e landed** 2026-12-24, DESIGN §89.12:
  `scenarios/hydrocracker_mixed.toml`, three beds with cold-gas quenches, 61 % cracked,
  where a purge does clean the gas.* ***M92.4f landed*** 2026-12-24, DESIGN §89.13:
  `scenarios/hydrocracker_mixed_hot_gas.toml`, the same three beds, its own story the
  compressor stopped (the gas heater's tubes saved by a trip), and the compressor's
  three commands on the map (O, L, F). The makeup lost AND the level
  loop lost together still end in a drum with no gas, refused (B76): keep that
  double failure out of the first stories.)* The
  recycle compressor on the separator's gas; "mix, then heat": the gas
  heater gone, the feed furnace heating both; "heat, then mix": the gas
  heater kept, the junction just before the bed. The makeup holding
  the pressure, a purge for the light ends (D16), the depressuring trip now
  lowering the oil's pressure too. Two NEW files (names such as
  `scenarios/hydrocracker_mixed.toml` and
  `scenarios/hydrocracker_mixed_hot_gas.toml`) beside
  `hydrocracker_hydrogen.toml`; each with its stories: the calm day, the purge shut (the hydrogen's purity falling,
  the bed slowing), the bed's trip and depressuring, the makeup lost.
  Compared with the side-by-side plant where the two should agree.

- [x] **M92.5 the joined plant, mixed.** *The user (2026-12-26): "mix, then heat".*
  ***M92.5a landed*** *2026-12-26 (DESIGN §89.14): `line_flash = "none_with_gases"`, a crude
  unit and a mixed reactor in one plant.* ***M92.5b drafted and STOPPED by its stop rule***
  *(`tools/steptime/prototypes/m92_5/FINDINGS.md`): the bed no longer runs away, up to 30 K on
  its inlet, and the crude unit's upsets barely reach it. ASK the user which stories the
  plant should tell before shipping it.* ***Shipped*** *2026-12-27 as drafted, telling its
  own stories (the user's pick), `crude_unit_hydrocracker_mixed`, DESIGN §89.15.* A NEW file (a name such as
  `scenarios/crude_unit_hydrocracker_mixed.toml`): the drum plant's crude
  unit, its gas oil draw filling a low-pressure feed drum, a charge pump
  taking from it up to the loop's pressure (decision (c)), mixed with the
  recycle hydrogen, through the furnace, the 8 m³ bed, the cooler and the
  separator. **ASK FIRST**: which layout the joined plant takes (one, or a
  file for each). The loop's depressuring vents to
  the crude unit's flare if the engine then allows it (say whether it does).
  The bed's room measured again (M91.4's balance method,
  `W:\temp\claude\m91_5\margin.rs`, adapted); M91.5's five stories pinned
  again on the new plant, both solvers. `crude_unit_hydrocracker.toml`
  untouched. **Comparing its bed with M91.5's**: the paired pass heats all its
  hydrogen through the bed and takes the consumed share off at the outlet
  temperature; the mixed bed (anchored at 390 °C, M92.2d) puts it into the
  products. Their heat books agree at 390 °C and differ by
  `D·(cp_H2 − cp_lumps)·(T − 390 °C)` (0.36 MJ per kg of hydrogen per 30 K;
  DESIGN §89.4) — say that share of any move apart from the mixing's own
  (the latent heat, the partial pressure, the liquid's residence time).

**After M92**: M91.6 (the screens) and M91.7 (the key range) resume. ASK
FIRST then: on which joined plant (the side-by-side one, the mixed one, or
both).

## Checks at the end of each slice

The four gates; the corpus on both solvers against the rolling baseline
(every shipped plant byte-identical; a NEW plant reads "new"); the targeted
mutation pass; `godot --headless --path . res://demo/map.tscn -- --auto`
once a new plant ships; the slice's DESIGN section; its tick here and in
`docs/ROADMAP.md`; the close-out box in `docs/MILESTONES.md` when M92 ends.
