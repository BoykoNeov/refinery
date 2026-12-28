# M95.0: the study, light gas in the crude (2026-12-28)

Plan: `docs/plans/column-pressure-from-physics.md`, Level 2.0. No engine change.
`flash.py`, `vent.py` (stdlib Python, by hand); `probe.rs` (the plant itself,
`crude_unit_hydrocracker_nitrogen`, Newton; its output `results.txt`).

## 1. How much light gas a crude carries

Percent of the crude's mass, ExxonMobil's published assays. **As a web search quoted
them: the site refuses a scripted download, so they are not read at the source. Read
them there before a scenario file cites them.**

| crude | methane + ethane | propane | isobutane | butane | together |
|---|---|---|---|---|---|
| Azeri Light | 0.00 | 0.29 | 0.28 | 0.76 | 1.3 |
| Qua Iboe | 0.01 | 0.25 | 0.27 | 0.78 | 1.3 |
| Upper Zakum | 0.00 | 0.38 | 0.37 | 1.26 | 2.0 |
| WTI Light | 0.01 | 0.50 | 0.35 | 1.37 | 2.2 |
| Bakken | 0.00 | 0.51 | 0.44 | 1.97 | 2.9 |

So 1 to 3 %, and nearly all of it propane and butane. Gas cracked in the furnace,
hydrogen sulphide and dissolved nitrogen are not in these figures.

## 2. Can it be carried as a gas that never condenses? No

That was the plan's leaning (fork C, "vent only that gas"). It fits methane and ethane,
a hundredth of a percent. Propane and butane mostly dissolve in the naphtha, and how much
does not depends on the drum's temperature (flash of the net overhead at 1.23 bar; the
reflux goes round and cancels):

| off-gas [kg/s], of it naphtha | 40 °C | 50 °C | 60 °C | 80 °C |
|---|---|---|---|---|
| Azeri Light, 1.39 kg/s of light gas | 0 | 0.25, 0.08 | 0.77, 0.31 | 2.65, 1.68 |
| Upper Zakum, 2.09 | 0.23, 0.05 | 0.85, 0.25 | 1.67, 0.65 | 4.17, 2.53 |
| WTI Light, 2.31 | 0.51, 0.11 | 1.21, 0.35 | 2.08, 0.81 | 4.71, 2.84 |
| Bakken, 3.03 | 0.92, 0.18 | 1.88, 0.52 | 3.00, 1.12 | 6.08, 3.51 |

A never-condensing gas would send all of it to the vent at every temperature, and no
naphtha with it.

## 3. What the engine does with it today: runs, and condenses every bit

The joined slate already has a `light_ends` cut (−10 °C), a liquid like the rest, and the
column takes it. Nothing leaves as gas, so the drum stands at its liquid's bubble point.
At rest, each plant's condenser derived for its own crude (6000 ticks):

| light gas in the crude | drum | condenser surface | tray 1 of jet flood |
|---|---|---|---|
| 0 | 101.7 °C | 683 kW/K | 0.79 |
| 0.5 % | 74.8 °C | 910 | 0.86 |
| 1 % | 59.3 °C | 1 159 | 0.91 |
| 2 % | 41.7 °C | 1 965 | 0.95 |

`flash.py`'s bubble point is the engine's to 0.1 °C with no light gas.

**The crude turned lighter while the plant runs** (over 5 min, the condenser as built):

| light gas | drum's pressure, 35 min later | the pressure loop |
|---|---|---|
| 0 | 1.230 bar | holds |
| 0.5 % | 1.461 bar, 80 °C | at its end after 8 min |
| 1 % | 1.962 bar, 74 °C | at its end after 6 min |
| 2 % | 2.990 bar, 68 °C (top 3.23; the relief lifts at 3.52) | at its end after 4 min |
| 1 %, then half the cooling water | 2.131 bar | |
| 2 %, then water 35 → 25 °C | 2.446 bar | |

All six cases ran. The way it goes is right for a total condenser with its vent shut.
With no vent for vapour an operator has only the water and the feed.

## 4. What a vent would have to pass (`vent.py`, an estimate)

The drum held at 1.23 bar on the condenser as built: the drum's temperature is where the
condensing curve, stopped there, asks for the surface there is. Against the engine at
rest: 588 kW/K for 594. The reflux and the naphtha going overhead are held fixed.

| light gas | drum | off-gas | of it naphtha |
|---|---|---|---|
| 0.5 % | 86 °C | 1.1 kg/s | 0.8 |
| 1 % | 85 °C | 2.6 | 1.9 |
| 2 % | 84 °C | 5.1 | 3.4 |

It works, but wastes naphtha: up to 15 % of it at 2 %. The condenser is sized for a crude
with no light gas, so its drum is hot. A plant for such a crude has a bigger one and a drum
near 50 °C, where 2 % sends off about 0.7 kg/s. The drum's 9 m³ of gas is renewed every
few seconds at these flows, so the gas's composition can be the drum's own equilibrium
with no memory of its own.

## 5. What is already there

- **A vapour outlet from the column, its heat booked**: the relief (§80.5–§80.6).
- **The curve a partial condenser needs**: `heat_balance.rs::curve` flashes the overhead at
  every temperature from dew to bubble. A partial condenser is that curve stopped early.
- **A vent on the drum, to a flare, on the map**: M94's, which passes one gas (C46).

Missing: a drum at a temperature of its own above which its vapour leaves; the vent's
flow and composition inside the tick's pressure solve; the split's latent heat left out of
the condenser's duty; a condenser derived for a stated drum temperature.

## 6. What to put to the user

- **A. A drum that lets vapour go** (recommended): a flash in the drum, the vent holding the
  pressure and carrying the mixture. Closes C46. `core` and `solvers`, a new plant; about
  the size of M89 and M90 (several sub-milestones). The plan's fork C the other way than it leaned.
- **B. The light crude as a fault on today's engine**: a key that brings in lighter crude on
  the column screen; the pressure climbs as in §3. Small, no engine change.
- **C. A gas that never condenses**, the plan's own leaning: smaller than A, and §2 is why not.
