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
| depressured | 395 °C | 50 bar | 67.1 % | 99.5 % | 62.5 % | ×0.37 | 1.82 MW (31 K) |
| depressured | 395 °C | 30 bar | 92.6 % | 99.9 % | 91.6 % | ×0.08 | 2.62 MW (45 K) |
| depressured | 395 °C | 10 bar | 100 % | 100 % | 100 % | 0 | 2.84 MW (49 K) |

Per cut in the bed at 395 °C, 150 bar: light naphtha 97 % evaporated,
heavy naphtha 90 %, kerosene 75 %, diesel 45 %, gas oil 19 %, residue 1.3 %.
Half the hydrogen (1.03 kg/s) evaporates 12 % of the oil; twice (4.12)
43 %. The vapour stays 98–99 mol % hydrogen through the bed; at the
separator (50 °C) the light ends go 46 % to the gas, every heavier cut
stays liquid.

**What it means:**
- **The bed changes.** About a quarter of its oil is vapour: the liquid
  through it (and so its residence time, by §62.2's liquid-volume rule)
  falls to about three quarters, and evaporating it takes about 0.7 MW,
  roughly 12 K, against the bed's 1.0 MW of reaction heat. The 8 m³ bed's
  calm state and its 9.8 K of room WILL move, probably by more than a few
  kelvin: the plan's stop rule is likely to fire at M92.5. Whether the
  evaporated oil cracks moves it further (M92.2's question).
- **Depressuring dries the bed.** At 30 bar nine tenths of the oil is
  vapour and the evaporation cools the stream by some 45 K: on this model,
  depressuring a mixed bed is a strong cooler, unlike the side-by-side
  plant, where it only slows the reaction (§64.0). A new story, and a big
  one.
- **The furnace and the bed carry ~97 % vapour by volume.** The homogeneous
  density (M53) puts the line's flow at a gas-like density: pressure drops
  through the hot section follow the gas, not the oil.
- **Caveat: the engine's rule is ideal (Raoult, no pressure correction).**
  At 150 bar in hydrogen, real heavy hydrocarbons are somewhat more volatile
  than Raoult says (the compressed gas's non-ideality). The industry's
  method for these separators is Grayson–Streed (from the literature, not
  read here); not built, and it would be its own selectable heat model.
  These numbers are the engine's, not a plant's.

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

## 3. The engine paths a mixed stream reaches

**The root of it**: a stream's phase today is a property of its
COMPOSITION (`Composition::phase`): each member is declared gas or liquid,
and a composition with both is an `Err`. On a mixed plant the phase has to
come from the EQUILIBRIUM instead: the recycle gas is hydrogen plus
light ends and naphtha vapour (members declared liquid); the separator's
liquid carries dissolved hydrogen if it dissolves. So on a plant that
selects the new part, "is this a gas?" is the flash's answer, everywhere.

Readers of `Composition::phase` (grep `\.phase(` in `crates/*/src`), and
what each does with a mixed composition today:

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
7.8 ms a tick (46 550 ms). Adding hydrogen as an inert changes the
Rachford–Rice bracket's low end (from 0 to the hydrogen's share), not the
search's cost. A mixed loop of about a dozen two-phase nodes should cost
well under a millisecond a tick: small next to the column. **To measure in
M92.1** on its test plant (iterations and wall time per tick, both
solvers), and again on M92.4's.

Machine time: under five minutes (one 600-tick run of the joined plant; the
Python flash).
