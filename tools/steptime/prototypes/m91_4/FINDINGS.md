# M91.4 — the line bed's window at its new size (2026-12-08)

**The user's pick (2026-12-08): 8 m³ of catalyst at this hydrogen flow**
(2.15 kg/s; the loop valve Kv 20 wide open, the gas heater at 375 °C), over
6 m³ (comfortable) and 12 m³ at 1.5 times the hydrogen.

Probe: `m91_4_window.rs` (how to run it is in its header). Raw output of the
runs is not kept; the numbers below are copied from them.

## What was held fixed

- **The crude unit**: `crude_unit_overhead` with the joined slate (cuts, then
  `light_ends`, `hydrogen`, `water` at zero), its gas oil draw down M91.2's
  line (pump, a plain furnace at 0.3 MW, the bed) to its tank.
- **The hydrogen loop**: M91.3's fixture (`hydrocracker_hydrogen.toml`'s
  loop): loop valve Kv 20 wide open, gas heater held at 375 °C, separator at
  150 bar. (Corrected by M91.5, DESIGN §88.5: 2.15 kg/s was read before the
  separator had warmed; settled an hour the loop passes 2.06 kg/s, and the
  8 m³ bed's room is 9.8 K on the oil, 9.5 K on the gas heater.)
  On the calm day this passes **2.15 kg/s of hydrogen at 375.2 °C**,
  the hydrogen factor 0.992. This flow was NOT chosen for the plant. It is
  as large a coolant as the oil (31 against 28 kW/K), so the table is also
  given at half and at 1.5 times this flow.
- **The cracker**: M91.1's ranges and shares, as the fixture has them.
- **The heat capacity** follows the size at the shipped bed's 1.5 MJ/K per m³
  of catalyst (30 MJ/K on 20 m³). It moves no steady state, only the pace.

## The draws (the drum plant, settled 10 minutes, then each story)

| story | gas oil draw | temperature | make-up (gas oil / diesel / residue) |
|---|---|---|---|
| calm | 14.50 kg/s | 375.1 °C | 0.796 / 0.155 / 0.038 |
| furnace outlet +10 K (365 °C) | 14.50 | 377.5 (settled ~20 min) | 0.797 / 0.146 / 0.048 |
| furnace outlet +20 K (375 °C) | 14.50 | 379.9 (settled ~20 min) | 0.794 / 0.136 / 0.060 |
| crude feed halved | 7.25 | 423.9 (still creeping 0.1 K / 2.5 min at 70 min) | 0.410 / 0.022 / 0.566 |

**Halving the crude feed makes the gas oil draw hot and heavy**: 49 K hotter,
more than half of it residue (which does not crack). That is what was seen;
why the column does it was not looked into. It is the column's own
behaviour, not the bed's, that drives this whole story: the bed is handed
441 °C oil that is over half residue.

## The window, per size (hydrogen 2.15 kg/s)

The steady bed by the balance (both streams; checked against the engine
below). "Room" is how much hotter the bed's oil may come in before the calm
bed is lost; the gas heater's room is close to it.

| catalyst | residence | calm bed | rise | room on the oil | room on the gas heater | gas oil cracked | heat released |
|---|---|---|---|---|---|---|---|
| 2 m³ | 123 s | 381.6 °C | −1.8 K | +94 K | +87 K | 3 % | 0.16 MW |
| 3 m³ | 185 s | 383.0 | −0.4 | +69 | +64 | 5 % | 0.25 |
| 4 m³ | 246 s | 384.6 | +1.2 | +52 | +48 | 7 % | 0.36 |
| 5 m³ | 308 s | 386.4 | +3.0 | +38 | +35 | 9 % | 0.48 |
| 6 m³ | 370 s | 388.5 | +5.2 | +28 | +26 | 12 % | 0.62 |
| 8 m³ | 493 s | 394.5 | +11.1 | +11 | +10.5 | 19 % | 1.01 |
| 10 m³ | 616 s | runs away (to ~600 °C) | | −0.9 | −0.9 | | |
| 12–20 m³ | 739–1232 s | runs away | | −11 to −38 | | | |

(The rise is negative on small beds: the hydrogen comes in at 375 °C, 8 K
under the oil, and outweighs the little cracking heat.)

**The stories at each size**, fixed firing on the line furnace / an outlet
loop holding the bed's oil inlet (a furnace can only heat: a hotter draw
passes with it off):

- **2–6 m³**: every story settles. Furnace +20 K at 6 m³: the bed at
  392.3 °C, 23 K of room left. Crude feed halved: the bed settles warmer
  (407 °C at 6 m³), cracking much deeper (43 % of the gas oil); it never
  runs away, because the hydrogen keeps its flow while the oil halves, and
  half the oil is residue.
- **8 m³**: every story settles. Furnace +20 K: 400.4 °C, only 6.7 K of
  room left. Feed halved: settles at 412–414 °C, 59 % cracked.
- **10 m³ and up**: runs away on the calm day already.

**At other hydrogen flows** (the same stories):

| catalyst | H2 × 0.5 (1.07 kg/s) | H2 × 1.5 (3.22 kg/s) |
|---|---|---|
| 2–5 m³ | calm, room +50 to +10 K, 3–12 % cracked; all stories settle | no edge in reach, 3–8 % cracked; all settle |
| 6 m³ | calm bed 400 °C, room **+3 K**, 18 % cracked; furnace +20 K (fixed firing) RUNS AWAY | no edge in reach, 10 % cracked; all settle |
| 8 m³ | runs away on the calm day | room +82 K, 15 % cracked; all settle |
| 10 m³ | runs away on the calm day | room +61 K, 21 % cracked; all settle |
| 12 m³ | runs away on the calm day | room +45 K, 31 % cracked; all settle |
| 15 m³ | runs away on the calm day | room +25 K, bed 443 °C, 92 % cracked; all settle |
| 20 m³ | runs away | runs away on the calm day |

The hydrogen flow moves the window as much as the size does: a size is a
choice of size AND hydrogen.

## Checked against the engine (the joined plant, both runs on Newton)

- **Calm, light bed (0.5 MJ/K), 6 minutes in**: 6 m³ the engine's bed
  388.657 °C, the balance 388.69; 8 m³ 394.727 against 394.81.
- **Near the edge, light bed, the line furnace stepped**: 8 m³ with the oil
  3.6 K under the balance's edge settled at 403.92 °C, the balance's root to
  the hundredth; 3.9 K over it ran away (623 °C). 6 m³ with the oil 0.9 K
  over the edge ran away (622 °C). (The furnace steering overshot the
  intended ±1.5 K: the coil's lag; the runs still fall on the predicted side.)
- **12 m³, calm**: the engine ran away (600 °C in a minute), as the balance
  says (no cool bed at the calm inlet).
- **Crude feed halved, 8 m³, the real bed (12 MJ/K), fixed firing, 70
  minutes**: the oil into the bed climbs 384 → 441 °C, the bed 391 → 413.5 °C
  and settles, never running away (hottest 413.54 °C). While the draw climbs
  the heavy bed lags the balance at the same tick (13 K at +10 min, 3 K at
  +20), then closes on it: within 1 K at +30, 413.54 against 413.55 at +70.

## The pace

- `C/W` on the calm day: 0.8 min (2 m³) … 2.5 min (6 m³), 3.4 min (8 m³),
  8.5 min (20 m³): how fast a bed follows a change well inside its window.
- **Just past the edge the bed creeps.** The real bed, its oil steered past
  the edge (the offset is the one reached, against the balance's edge at the
  inputs then; the steering lands within about 1 K of its aim):

  | catalyst | oil past the edge | 450 °C after | at 40 min |
  |---|---|---|---|
  | 6 m³ (9 MJ/K) | +3.0 K | 37.8 min | 454 °C |
  | 6 m³ | +6.1 K | 19.2 min | 500 °C |
  | 8 m³ (12 MJ/K) | +2.8 K | not in 40 min | 427 °C |
  | 8 m³ | +5.6 K | 32.5 min | 468 °C |

  None reached 550 °C in 40 minutes. The warning a trip or an operator has
  is this creep, not `C/W`; it shortens fast the further past the edge.

Machine time: about 6–8 minutes a run, 16 threads, 6 runs.
