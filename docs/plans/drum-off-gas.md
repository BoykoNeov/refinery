# A reflux drum that lets vapour go (M95.1–M95.4)

Written 2027-01-02, after the study M95.0 (DESIGN §93,
`tools/steptime/prototypes/m95_0/FINDINGS.md`). The user picked this over the light crude
as a fault on today's engine ("go with your recommendations"). It is Level 2 of
`column-pressure-from-physics.md`, whose fork C falls the other way than it leaned.
M95.1 is built.

**What a player gets.** The crude turns lighter. The condenser runs out, the drum's pressure
climbs, and a vent opens to the flare: the pressure holds, and the cost is light gas and
naphtha burnt. Today the same fault takes the drum from 1.23 to 2.99 bar at 2 % light gas,
with nothing to do about it but the water and the feed.

## 1. Read first

`CLAUDE.md`; DESIGN §93, §92 (the vent and the nitrogen), §86.2 (the condensing curve),
§87.1 (the drum settled in the tick), §80.5–§80.6 (the relief, whose pattern this follows).
Code, all in `crates/`:

| what | where |
|---|---|
| the trial pressures, the relief's vent at each | `solvers/src/heat_balance.rs`: `ColumnTrials::trial`, `settle_drum`, `relief_vent` |
| the condenser's balance and its curve | same file: `condenser_balance`, `DrumSide::curve`, `OverheadGas` |
| the drum's row and the condenser's duty | `solvers/src/column_step.rs`: `residual_with`, `evaluate` |
| what the vent's pipes carry | `core/src/energy.rs`: `column_draw_at`, `line_writes`; `core/src/graph.rs`: `gas_line_flows` |
| the declaration | `scenarios/src/build.rs`: `resolve_make_up_gas` |

## 2. The model

**The drum needs no new temperature.** Liquid in equilibrium with a gas above it stands at its
bubble point, and that is where the step already puts the drum. What is missing is only the
gas leaving.

- **The off-gas's make-up**: the equilibrium vapour of the drum's liquid, `y = K·x` normalised
  at the drum's temperature and pressure, read off the start-of-tick drum. Its amount leaves
  the drum's row as a known rate, so mass closes exactly. Never more than the drum can give of
  any component in a tick.
- **How much**: the vent's own law at each trial's drum pressure (the spring's opening, the ISA
  gas valve), as the relief's is. Inside the pressure search, not a tick behind: M90.1's drum
  rang when it was held a tick behind.
- **Its heat**: the liquid's enthalpy plus the latent heat of `y`, taken off the condenser's duty.
- **The condenser's curve stops early**: it starts at the dew point of what really arrives (the
  condensate and the off-gas together) and ends at the drum's temperature with the off-gas
  still vapour. With no off-gas it is today's curve, bit for bit.
- **With nitrogen in the drum** (§92) the vent passes a mixture: nitrogen by the share of the
  space it fills, vapour for the rest. This closes C46.

**Left out, to be written in DESIGN**: the nitrogen's effect on the drum's boiling point, and
gas the furnace cracks from the oil.

## 3. Decisions, taken on the recommendation

| | decision | why |
|---|---|---|
| A | A new key, `condenser_limit.off_gas = { valve = "drum_vent" }`, a `relief_valve` on the map. With `make_up_gas` also declared, both name the same valve | the vent the joined plant already has; plants without the key do not move |
| B | The vent works on its own spring, just above the loop's set. No new controller | the loop floods tubes below, the vent opens above |
| C | The plant's condenser is sized for a crude with 1 % light gas, so on a calm day everything condenses and the vent is shut | no off-gas in the first tick's settling solve, and the flare means something went wrong |
| D | `[fidelity] off_gas = "none" \| "equilibrium"`, with a CLI override | the user's choice for every level of the column's pressure (fork A, 2026-11-23) |
| E | The fault is a command that exists: the crude source's composition | nothing new in the engine |

What C gives, by hand (`sized.py`; the reflux held fixed, so an estimate):

| the crude turns to | drum | off-gas | of it naphtha |
|---|---|---|---|
| 1 % (design) | 62.5 °C at 1.30 bar | 0, the vent shut at the set | 0 |
| 2 % | 54 °C | 0.9 kg/s | 0.3 |
| 3 % | 54 °C | 2.5 kg/s | 0.8 |

Today's vent (Kv 100) is too small for that: about 0.7 kg/s. The plant slice sizes it.

## 4. The slices

Each is one commit, tests first, both solvers, every shipped plant byte-identical.

- [x] *(2027-01-02, DESIGN §94)* **M95.1 the drum lets vapour go.** The step, the heat, the curve stopped early, the vent in
  the pressure search; the key, its refusals by name, the faceplate's reading and the vent's two
  pipes. On a column without nitrogen; the two together are refused until M95.2.
  *First failing test*: the drum plant with a light cut and the key inline; the crude turned
  lighter; the drum stays within the vent's band, where without the key it climbs past it.
  *By hand every tick*: the vent's flow, `y`, and mass and heat closed counting the flare's pipe.
  *At steady state*: light gas in with the crude equals light gas out, and the drum is an
  isothermal flash of what reaches it.
- [ ] **M95.2 nitrogen and vapour in one vent**, and the `[fidelity]` switch. Closes C46.
  *By hand*: each gas's own balance; the nitrogen gone at last with the vent still open.
  `crude_unit_hydrocracker_nitrogen` does not declare the key, so it does not move.
- [ ] **M95.3 the plant.** A new file: the joined nitrogen plant with a 1 % crude, its condenser
  sized for it, the vent sized. Stories: the crude to 2 % and back; the same with half the
  cooling water; the cold story of §92 still survived. Its key range, as M93 and M94 had.
- [ ] **M95.4 the screens.** A key on the column screen for the lighter crude; the off-gas and
  its naphtha shown; the map's flare line carrying it. Needs Godot.

## 5. Where it may go wrong

- **The drum is steep**: it moves some 60–150 times the top within a tick (§87.1), and the vent
  adds a slope of its own. If the search takes more than §87.3's trials, measure before tuning.
- **Tray 1 was at 0.91 of flood at 1 % and 0.95 at 2 %** (FINDINGS §3). If 2 % floods the plant,
  M95.3 reports it and asks; it does not quietly change the trays.
- **An emptying drum** must stop giving vapour before any component goes negative.

**Stop and ask** if: a shipped plant moves; the vent cannot hold the pressure at 2 % at any
sensible size; or the crude's figures have to be cited in the plant file before someone has read
ExxonMobil's assays at the source (the study took them from a search).
