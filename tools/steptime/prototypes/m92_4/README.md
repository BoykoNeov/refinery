# M92.4 — the two closed mixed loops, drafted (2026-12-24)

Drafts, not shipped plants: `hydrocracker_mixed.toml` ("mix, then heat") and
`hydrocracker_mixed_hot_gas.toml` ("heat, then mix"). They run on Newton only.

```
cargo run --release -p refinery-cli -- run tools/steptime/prototypes/m92_4/hydrocracker_mixed.toml --ticks 2400 --out x.json
```

**On Newton both have a calm day**: 50 kg/s of oil, 5.3 / 5.8 kg/s of recycled
hydrogen, the drum at 150.0 bar and 3.0 m, the bed settling at 392.9 / 392.3 °C
in 20 minutes, 24 ms a tick before the loop was narrowed (release, a loaded
4-core machine).

**On the game solver they cannot ship yet.** Three runs, 12 ticks each:

| loop | first tick | later ticks |
|---|---|---|
| reactor circuit 0.3 m, gas 0.2 m (0.6 bar round the loop outside its valve) | no answer in 5 000 sweeps | |
| 0.2 m throughout, 4 / 2 coil cells | 188 / 224 sweeps | 118–188 / 25–94 |
| 0.2 m and 0.15 m (these files), 4 cells | 76 sweeps | 24–73, 6–14 re-solves a tick |

So a loop with a real plant's pressure drops converges, but a tick took about
10 s with four such runs at once: each sweep tries several pressures at every
node, and each trial flashes the stream anew. 6 000 ticks must come to minutes.
Warm starts alone would give some five times; a stream's density read from a
table of its pressure, filled by the flash as it is asked, is the lead.

**The purge does nothing here.** The slate's lightest lump boils at −10 °C, and
the cold oil takes nearly all of it: the drum's gas stays 99.9 % hydrogen. The
"purge shut" story needs a lighter product (methane, ethane) to build up.
