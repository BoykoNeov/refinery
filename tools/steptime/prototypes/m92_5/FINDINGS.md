# M92.5b: the joined plant with its hydrogen in its oil, measured before it ships

**Shipped 2026-12-27** as drafted, with its own stories (the user's pick):
`scenarios/crude_unit_hydrocracker_mixed.toml`, loaded at rest and at dt = 0.5 s, DESIGN
§89.15. The numbers below are the draft's, from its loaded state; §89.15's are the plant's.

2026-12-26. The stop rule of M92.5 fired: the bed's room and the stories both
moved, so the plant is a draft here, not a scenario, until the user chooses.

`crude_unit_hydrocracker_mixed.toml` beside this file: "mix, then heat" (the
user's pick, 2026-12-26), the 8 m³ bed kept, on `line_flash = "none_with_gases"`
(M92.5a, DESIGN §89.14). `probe.rs` ran every number below (its own small
program over `refinery-core` and `refinery-scenarios`; usage on its first line).
The runs took dt = 0.5 s, Newton, where the draft says 0.1 s; the +18 K run,
repeated at 0.1 s, stood 0.01 K apart after ten minutes.

## At rest

The furnace's outlet at 384.8 °C puts the bed at M91.5's 395.4 °C with 2.04 kg/s
of hydrogen (M91.5's 2.06). 23 % of the gas oil is cracked (M91.5: 19.6 %), 12.2 MW
fired, 0.09 kg/s of makeup. Settled in about 20 minutes. The loop's vent goes to
the crude unit's own flare, which the side-by-side plant could not do (§88.5).

## The bed's room

The side-by-side bed ran away with its oil 9.8 K hotter, or its hydrogen 9.5 K
hotter. Here the furnace heats both, with the trip taken out:

| the furnace's outlet | the bed settles at | cracked |
|---|---|---|
| 384.8 °C (calm) | 395.4 °C | 23 % |
| 394.6 °C (+9.8 K) | 413.7 °C | 44 % |
| 398.6 °C (+13.8 K) | 422.7 °C | 57 % |
| 402.6 °C (+17.8 K) | 431.5 °C | 70 % |
| 408.8 °C (+24 K) | 443.2 °C | 86 % |
| 414.8 °C (+30 K) | 456.2 °C | 96 % |
| 424.8 °C (+40 K) | not settled: past 500 °C after 25 minutes, all cracked, then neither the tick nor the run went on (the densities did not settle in 60 re-solves) | |

So it is steady up to at least +30 K, under its wall's 550 °C. The trip at 420 °C
is reached near +13 K. Half the hydrogen (the loop valve at 0.45) settles at
about 408 °C; it ran the side-by-side bed away.

**Why: the oil evaporates into the hydrogen and takes the heat with it.** From
the bed's inlet and outlet streams:

| | calm | +18 K |
|---|---|---|
| the stream warms by | 10.7 K | 29.1 K |
| vapour in, out (mass) | 25.5 %, 36.2 % | 30.2 %, 69.9 % |
| heat into evaporating | 0.52 MW | 1.96 MW |
| heat into warming (by hand, cp 3.4 kJ/(kg·K)) | about 0.6 MW | about 1.6 MW |

The side-by-side bed's oil never boiled. The other differences (one pressure,
the products' heat, the hydrogen's falling partial pressure) were not separated.

## M91.5's stories

| story | side by side (M91.5) | mixed |
|---|---|---|
| the crude furnace +20 K | bed +5.0 K in 20 min | +0.5 K at most |
| the crude feed halved | bed +15.9 K in 20 min | within 3.3 K; cracked 23 → 58 %, the charge down to 5.8 kg/s |
| the cooling water lost 2 min | −4.0, then +4.7 K | within 0.5 K |
| the bed's trip (its heat +30 K) | peaks at 444 °C, back under 430 in 30 min; untripped the wall fails | trips 3.8 min after the push and turns at once, nothing cracking within minutes; untripped it settles at 456 °C |

**Why: the feed furnace's own outlet loop stands between the crude unit and the
bed.** The side-by-side plant's line furnace fired a fixed 0.3 MW, so a hotter
draw reached the bed whole. With this loop in manual the crude furnace's +20 K
warms the bed 4.8 K in 33 minutes, still rising; the halved feed cools it 15 K
(the hydrogen, unchanged, is most of what the furnace heats).

**What does spread, new here**: the bed's trip shuts the charge, the feed drum
fills from 2.5 m to 4.7 m in about 11 minutes and its divert valve then sends the
crude unit's 14.5 kg/s of gas oil to its tank. The compressor stopped, the bed
stops cracking and cools; the furnace, on its loop, cuts back by itself.

## Cost

About 10 ms a tick on Newton, about 150 on the game solver with three other runs
beside it.
