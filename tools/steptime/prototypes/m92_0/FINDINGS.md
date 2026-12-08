# M92.0 — the study: hydrogen mixed into the oil (2026-12-08)

Plan: `docs/plans/hydrogen-mixed-into-oil.md`, M92.0. Probe: `flash.py`
(stdlib Python, `python flash.py`; a hand Rachford–Rice flash at the
engine's own K-values, not engine code). Inputs measured on
`scenarios/crude_unit_hydrocracker.toml` (Newton, 600 ticks, calm): the gas
oil draw 14.50 kg/s at 375.1 °C, by mass 0.0003 light naphtha, 0.0020 heavy
naphtha, 0.0084 kerosene, 0.1556 diesel, 0.7956 gas oil, 0.0380 residue;
the bed's oil outlet 395.4 °C with 1.8 % light naphtha, 2.8 % heavy naphtha,
5.2 % kerosene, 21.8 % diesel, 64.0 % gas oil, 3.8 % residue, 0.7 % light
ends; the loop 2.058 kg/s of hydrogen; the makeup (= the hydrogen consumed,
the vent shut) 0.0607 kg/s.

## 1. The oil evaporates into the hydrogen — a lot (the engine's own equilibrium)

`TroutonThermo::k_value` (Raoult over a Clausius–Clapeyron vapour pressure,
C = 88 J/(mol·K)), the hydrogen a non-condensing gas (K = ∞). By moles the
hydrogen is about 1 020 mol/s against 57 mol/s of oil.

| where | T | P | vapour by mass | by volume | oil evaporated | liquid left (volume) | latent heat taken |
|---|---|---|---|---|---|---|---|
| into the bed | 360 °C | 150 bar | 24.5 % | 96.3 % | 13.8 % | ×0.86 | 0.42 MW (7 K) |
| into the bed | 384 °C | 150 bar | 29.7 % | 96.7 % | 19.7 % | ×0.80 | 0.59 MW (10 K) |
| in the bed | 395 °C | 150 bar | 32.6 % | 96.9 % | 23.0 % | ×0.77 | 0.69 MW (12 K) |
| in the bed | 420 °C | 150 bar | 40.6 % | 97.3 % | 32.1 % | ×0.68 | 0.95 MW (16 K) |
| out of the bed | 395 °C | 150 bar | 40.8 % | 97.2 % | 32.5 % | ×0.66 | 1.09 MW (19 K) |
| the separator | 50 °C | 150 bar | 12.7 % | 91.7 % | 0.4 % | ×0.99 | 0.03 MW |

"Latent heat taken" is what an isothermal flash of the whole stream at
that state needs, not what any one unit supplies (see below).

**Depressuring**, corrected (the first draft held the hydrogen at
2.06 kg/s as the pressure fell, and read 92 % of the oil evaporated at
30 bar: an artifact; the loop's compressor moves a near-constant volume, so
its mass falls with the pressure, and the two effects nearly cancel). The
hydrogen flow as the joined plant's loop really depressures it (probe: the
gas heater +30 K, the bed's trip at 420 °C, the vent open; separator
pressure and hydrogen to the bed read minute by minute):

| minutes after the push | separator | hydrogen to the bed | oil evaporated at 395 °C | at the bed's own temperature |
|---|---|---|---|---|
| 8 (the trip) | 146 bar | 2.02 kg/s | 23 % | 33 % (420 °C) |
| 13 | 70 bar | 1.13 kg/s | 27 % | 45 % (434 °C) |
| 19 | 31 bar | 0.55 kg/s | 30 % | 58 % (443 °C) |
| 27 | 10 bar | 0.19 kg/s | 38 % | 73 % (437 °C) |
| 32 | 5 bar | 0.10 kg/s | 47 % | 78 % (422 °C) |
| 40 | 2 bar | 0.04 kg/s | 80 % | 90 % (402 °C) |

So at a fixed temperature depressuring evaporates only a little more oil
down to a few tens of bar; what evaporates much more is a HOT bed (the
runaway that tripped it), and below ~10 bar the oil boils on its own as the
hydrogen runs out. (These are the side-by-side loop's flows; on a mixed
plant the loop and the oil depressure together, so M92.4 measures them
again.)

Per cut in the bed at 395 °C, 150 bar: light naphtha 97 % evaporated,
heavy naphtha 90 %, kerosene 75 %, diesel 45 %, gas oil 19 %, residue 1.3 %.
Half the hydrogen (1.03 kg/s) evaporates 12 % of the oil; twice (4.12)
43 %. The vapour stays 98–99 mol % hydrogen through the bed; at the
separator (50 °C) the light ends go 46 % to the gas, every heavier cut
stays liquid.

**What it means:**
- **The bed changes.** About a quarter of its oil is vapour: the liquid
  through it (and so its residence time, by §62.2's liquid-volume rule)
  falls to about three quarters. **The heat**: the stream arrives at the bed
  already partly vapour; that evaporation is paid where the hydrogen meets
  the oil and by whatever heats the mixture. The bed's own first law sees
  only the extra evaporation across it, about 1.09 − 0.59 ≈ 0.5 MW (the
  cracking makes lighter cuts, which evaporate), against its 1.0 MW of
  reaction heat. That is still large: the 8 m³ bed's calm state and its
  9.8 K of room will move, very likely by more than a few kelvin, and the
  plan's stop rule is likely to fire at M92.5. Whether the evaporated oil
  cracks moves it further (M92.2's question).
- **Where the hydrogen meets the oil decides the furnace.** The
  compressor's hydrogen leaves at about 66 °C; the oil at 375 °C. Their
  heat-capacity rates are nearly equal (2.06 × 14.3 ≈ 29 kW/K against
  14.5 × 2.0 ≈ 29 kW/K), so mixed before the line furnace they land near
  220 °C, and that furnace must lift the whole mixture to the bed's ~384 °C
  and pay the evaporation: about 58 kW/K × 165 K + 0.6 MW ≈ 10 MW, against
  its 0.3 MW today (about the gas heater's 10.9 MW, which the layout would
  replace). See item 6 for the other layout.
- **Depressuring evaporates more only when the bed is hot or the pressure
  is low** (the corrected table): a new behaviour against the side-by-side
  plant, where depressuring only slows the reaction (§64.0), but not the
  instant drying the first draft claimed.
- **The furnace and the bed carry ~97 % vapour by volume.** The homogeneous
  density (M53) puts the line's flow at a gas-like density: pressure drops
  through the hot section follow the gas, not the oil.
- **Caveat: the engine's rule is ideal (Raoult, no pressure correction,
  no correction for the compressed hydrogen).** How far, and in which
  direction, real heavy cuts depart from it at 150 bar in hydrogen was not
  read here. The industry's method for these separators is Grayson–Streed
  (named in the literature, not read); not built, and it would be its own
  selectable heat model. These numbers are the engine's, not a plant's.

## 2. Hydrogen dissolving in the oil: small by mass, not negligible

**Read**: R. Guo, X. Bai, Y. Lu, L.-Z. Zhang, X.-Y. Lan, Z.-T. Chen, Q. Shi,
S.-Q. Zhao, "Hydrogen solubility prediction for diesel molecules based on a
modified Henry equation", *Petroleum Science* 19 (2022) 363–374,
doi:10.1016/j.petsci.2021.10.020 (open access; pages 1–6 read). About 300
literature points for 15 model compounds C7–C28: `P* = H·x` (Henry's law,
the total pressure taken as the hydrogen's), `H = a + b·x + c·T` (MPa, T in
°C), **c negative for every compound: hydrogen dissolves MORE as the oil
gets hotter**. The constants a, b, c are in the paper's supporting
information, **not read**. Read off its Fig. 2 (so to a figure's
accuracy): hydrogen in n-octadecane at 15 MPa about 0.16 mole fraction at
75 °C and 0.21 at 150 °C; in n-eicosane about 0.13–0.15 at 12–15 MPa,
50–150 °C; in aromatics less (toluene, naphthalene 0.04–0.06 at 10–15 MPa).
Paraffins dissolve the most, aromatics the least.

**Not reachable or not read**: Cai, Shaw & Chung, "Hydrogen solubility
measurements in heavy oil and bitumen cuts", *Fuel* 80 (2001) 1055–1063
(gas oils, 80–380 °C, 0.5–12 MPa; abstract seen only through a search
listing); the API Technical Data Book procedure; Grayson–Streed. One paper
fetched turned out to be methane, ethane and CO2 in heavy fractions
(Schwarz & Prausnitz, LBL-22383, 1986): not hydrogen, not used.

**What it means here**: at the separator (150 bar, ~50 °C) a mole fraction
of 0.10–0.16 in an oil of mean molar mass 248 g/mol is 0.09–0.16 % by mass:
**13–22 g/s of hydrogen leaves dissolved in the product**, against the
61 g/s the bed consumes. So dissolving raises the makeup by about a fifth
to a third, and the hydrogen leaves the loop through the separator's
liquid (in a real plant it flashes out in a low-pressure separator
downstream). It does not move a temperature noticeably.

The engine's own rule (Trouton on a −253 °C boiler) gives hydrogen a
vapour pressure of thousands of bar at these temperatures: effectively no
dissolving. A published law would be a second K-value path for a gas
member, with its constants (from the supporting information, once read)
and a heat of solution (small; none found yet).

### 2b. The supporting information, read (M92.1's first step, 2026-12-08)

The user chose "hydrogen dissolves, by the published law". Its two
spreadsheets (open access):
[mmc1.xlsx](https://ars.els-cdn.com/content/image/1-s2.0-S1995822621001151-mmc1.xlsx)
(the constants) and
[mmc2.xlsx](https://ars.els-cdn.com/content/image/1-s2.0-S1995822621001151-mmc2.xlsx)
(the diesel's 320-odd molecules and their shares, not needed here).

- **The 15 per-compound fits (a, b, c) reproduce the paper's own Fig. 2.**
  Octadecane: a = 97.852, b = 85.433, c = −0.31686; at 15 MPa
  x = 0.169 at 75 °C and 0.218 at 150 °C, against the figure's 0.16 and
  0.21. The heavy alkanes: dodecane (142.25, 102.22, −0.4479), eicosane
  (117.56, 97.048, −0.3711). So **the separator estimate above stands, now
  from the constants**: at 65 °C and 15 MPa, x = 0.12 (dodecane), 0.164
  (octadecane), 0.14 (eicosane).
- **The printed bulk-property correlation (eqs. 3–5: a, b, c from the boiling
  point, specific gravity and molar mass, the form that would suit our
  boiling cuts) does not reproduce the paper's own per-compound fits.** As
  printed, with the spreadsheet's k's, it gives a ≈ 10⁵ (the fits:
  100–600). Swapping two columns makes a and c come out within 10–20 %, but
  b never comes closer than about 25 % rms, whatever the exponents. A
  guessed repair would be my fit, not the paper's: **not used**. The
  structural correlation (eqs. 6–8) needs aromatic/naphthenic/paraffinic
  carbon shares our cuts do not carry.
- **The law breaks above about 310 °C.** The data behind it runs
  22–198 °C (Fig. 2; the alkanes only to 100–150 °C), 2–28 MPa. With c
  negative, `a + c·T` crosses zero at 309 °C (octadecane), 317 °C
  (eicosane), 318 °C (dodecane); above that, as the pressure goes to zero
  the solubility tends to `−(a + c·T)/b`, not to zero: **octadecane at the
  bed's 395 °C would keep 32 % hydrogen dissolved at zero pressure**. At
  15 MPa it gives 0.57–0.61. So at the furnace outlet and the bed the law
  is not stretched but broken, and a depressuring story would show it.
- **One rule the paper does not give, sized**: hold the temperature at the
  top of the compound's data above it (Fig. 2's hottest points: heptane
  99.85 °C, octane 100, decane 150.05, dodecane 137.75, octadecane and
  eicosane 150.05). Then at 395 °C and 15 MPa x = 0.16–0.22, and at 2 bar
  0.003–0.004, going to zero
  with the pressure as it should. Real solubility keeps rising with
  temperature (the paper's own trend; Cai, Shaw & Chung's gas oils to
  380 °C, unread), so the held rule likely underestimates in the bed.
- **The cuts have no model compound of their own**: the nearest by boiling
  point would stand in (kerosene → dodecane, diesel → octadecane, gas oil →
  eicosane); the naphthas lighter than the paper's C7–C10 fits are fine,
  the residue (560 °C) has none (eicosane, 343 °C, is the heaviest).
- **For the flash, later**: the law gives x from a pressure (`P* = H(x, T)·x`),
  not a ratio. Taking P* as the hydrogen's partial pressure y·P, it enters
  the flash as `K = H(x, T)/P`, which depends on x, so the flash needs an
  inner solve. The paper uses the total pressure; at the separator, where
  the vapour is nearly all hydrogen, the two agree.

The numbers above are `guo.py`'s (beside this file; the constants copied
from mmc1.xlsx).

## 3. The engine paths a mixed stream reaches

**The root of it**: a stream's phase today is a property of its
COMPOSITION (`Composition::phase`): each member is declared gas or liquid,
and a composition with both is an `Err`. On a mixed plant the phase has to
come from the EQUILIBRIUM instead: the recycle gas is hydrogen plus
light ends and naphtha vapour (members declared liquid); the separator's
liquid carries dissolved hydrogen if it dissolves. So on a plant that
selects the new part, "is this a gas?" is the flash's answer, everywhere.

Readers of `Composition::phase` (grep `\.phase(` in `crates/*/src`), and
what each does with a mixed composition today (widened, grep
`\.phase\b|Phase::(Gas|Liquid)`: 91 hits, nearly all test fixtures
building a slate; the other field reads of a member's declared phase are
`seed_component_index` and `plant_phases` in `validate.rs`, the cracker's
"a member it cracks is liquid" in `hydrocracking.rs`, and a tray's liquid
in `trays.rs`, each fine on a mixed plant or the column's own):

| where | what it asks | today on a mixed stream | the change on a mixed plant |
|---|---|---|---|
| `Composition::density_at` (`core/components.rs`) | liquid rule or ideal gas | `Err` | the flash's homogeneous density (M53's, H2 added) |
| `energy.rs` bed residence | the feed is liquid | `Err` | the liquid's volume from the bed's own flash (M92.2) |
| `engine.rs` supply command | a supply keeps its phase | refuses | a mixed supply's own flash |
| `engine.rs` cavitation; `supply_boiling` | a liquid can cavitate | `Err` | the flash's liquid (or skip on vapour) |
| `build.rs` tank / vessel | a tank holds liquid, a vessel gas | refuses | the separator, a new holdup (M92.3) |
| `boiloff.rs` | a tank's liquid boils | `Err` | not on the separator (it flashes itself) |
| `network.rs` hole | gas nozzle or liquid orifice | `Err` | by the flash (a two-phase jet: refuse, as M53 did) |
| `network.rs` compressor | fed a gas | refuses | all-vapour by the flash |
| `network.rs` valve without `x_t` | gas needs `x_t` | `Err` | by the flash (gas or two-phase service needs `x_t`) |
| `validate.rs` `plant_phases` | each connected part one phase | refuses | skipped on a mixed plant; per-unit checks instead |

**The heat books of hydrogen**: the engine's enthalpy datum is saturated
liquid at `T_REF`; a vapour carries `latent` on top (`Stream::latent`).
Through M53's flash unchanged, Trouton would give hydrogen a latent heat
(88 × 20.3 K ≈ 1.8 kJ/mol, about 0.9 MJ/kg) that every gas-only part never
books, and the books would break on the first pipe from the mixed part into
the loop. **The fix is structural, not a parameter**: a gas member enters
the flash as an inert that is always vapour, with no latent heat (its
enthalpy its sensible `cp·(T − T_REF)`, as the hydrogen loop books it
today); `latent` stays the condensable vapour's alone. M53's
liquid-equivalent temperature then still works (it is just the stream's
enthalpy in temperature form). If hydrogen dissolves, the dissolved part
would carry a heat of solution, or zero by a stated choice.

**`VapourShare` carries no phase compositions** (only the mass share, the
latent heat and the liquid-equivalent temperature). A line carries the
TOTAL composition and its vapour share, as M53 does; the units that split a
stream re-flash it themselves, and each is the one owner of its split:
the separator (its gas and liquid outlets are its own flash of its
contents), the bed (its hydrogen pressure is `y_H2·P` from its own flash of
its contents; its residence time the liquid's volume from the same flash).
Nothing downstream re-derives a split from a line's numbers, so the books
close (the type's own warning respected).

**The draw lines**: a draw line is a prescribed flow marched from the
column at a LIQUID's density (§67.13, C34). Hydrogen joining it, or the line
running into a two-phase drum, is neither: it would need a two-phase march
with a solved gas inflow. Not this milestone's (see item 4).

## 4. How the oil reaches 150 bar on the joined plant

The draw leaves the column at about 1–2 bar; the loop runs at 150.

- **A charge pump on the draw line, the hydrogen joining it**: the line
  would carry a two-phase stream with an inflow the network solves (the
  hydrogen) inside a march that prescribes the flow, and end at the
  separator, not a store. A rebuild of the draw lines: large, and new
  numerical ground (a march coupled to a solve).
- **A feed drum**: the draw runs down its line, as today, to a small surge
  drum (a tank, which a line may end at); a charge pump in the ordinary
  flow solve takes from it, on a flow loop, to the mixing point. Real
  hydrocrackers have one. Cost: the bed then sees the crude unit's upsets
  through the drum's few minutes of holdup (delayed and smoothed, still
  arriving), and the drum's level is one more thing to hold. **This
  re-opens the user's M91 choice** ("no feed drum, the engine changed so a
  draw line runs through a furnace and the bed", 2026-12-08), and is put to
  them as that.

## 5. The cost of the flash in the flow solve

Not measured on a new plant: no engine code exists for it yet. Estimated
from what is measured. The line flash today (M56's search, M69.1's
per-tick memo) costs `flashing_rundown`, six boiling nodes, 0.21 ms a tick
on Newton in the corpus (1 256 ms over 6 000 ticks; the corpus ran 16
plants at once, so that is an upper bound), against the joined plant's
7.8 ms a tick (46 550 ms). Adding hydrogen as an inert needs a new
Rachford–Rice bracket (the line flash refuses a K that is not finite, so the
hydrogen enters as a `z/β` term, the bracket's low end at its share, as
`flash.py` does); a safeguarded search on that bracket should cost about
what the present one does. A mixed loop of about a dozen two-phase nodes should cost
well under a millisecond a tick: small next to the column. **To measure in
M92.1** on its test plant (iterations and wall time per tick, both
solvers), and again on M92.4's.

**Measured in M92.1** (2026-12-08; release, corpus `--jobs 1`, 6 000
ticks): the test plant (two supplies, a junction, a valve, a destination;
the junction's stream and those after it mixed) **0.39 ms a tick on Newton**
(2 367 ms; 8 solve iterations in all, the flows steady) and **0.42 ms on the
game solver** (2 524 ms), against `flashing_rundown` run alone beside it at
0.13 and 0.14 ms (752 and 842 ms). So a mixed node costs some 0.1–0.2 ms a
tick, dearer than the estimate above: the hydrogen's dissolving is a loop of
flashes inside every flash. A dozen mixed nodes would then be some 1–2 ms a
tick, still well under the joined plant's 7.8 ms, but not "well under a
millisecond". Measured again on M92.4's plant.

## 6. Where the hydrogen meets the oil (an option the plan did not have)

Two real layouts (from search summaries, not read in full: US patent
5 976 354, "Integrated lube oil hydrorefining process", says many
hydrotreaters and hydrocrackers with large hydrogen circulation, above
about 2 500 standard cubic feet per barrel, heat the hydrogen alone, so the
tubes do not coke and the passes need no flow control; an AFPM question and
answer, `afpm.org/print/pdf/node/42755`, describes the common other one,
the recycle gas joining the oil before the feed/effluent exchangers and a
mixed-phase feed heater). The joined plant circulates about 8 000 of those
units (2.06 kg/s of hydrogen, about 23 Nm³/s, for 0.016 m³/s of oil), well
inside the first's range.

- **Mixed before the furnace** (the plan as written): the line furnace
  becomes a ~10 MW two-phase furnace (item 1), the gas heater goes; the
  furnace's tubes carry oil and hydrogen together (M92.2 builds a furnace
  on a mixed line).
- **Hydrogen heated alone, mixed just before the bed**: the gas heater
  stays as it is (gas only), the line furnace stays small (oil only), and
  the two meet at a junction at the bed's inlet. Kept: one pressure through
  the bed, the cooler, the separator and the recycle with its light ends,
  depressuring the oil with the hydrogen. Dropped: the two-phase furnace
  (M92.2 shrinks to the bed). The mixing point then is where the
  evaporation is paid (the mixture cools on mixing, as a junction flash
  does on a boiling line today).

Machine time: under five minutes (one 600-tick run of the joined plant; one
41-minute depressuring run, 82 s; the Python flash).
