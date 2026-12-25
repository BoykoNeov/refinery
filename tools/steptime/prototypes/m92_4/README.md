# M92.4 — the two closed mixed loops, drafted (2026-12-24)

Drafts, not shipped plants: `hydrocracker_mixed.toml` ("mix, then heat") and
`hydrocracker_mixed_hot_gas.toml` ("heat, then mix"). They run on both solvers since M92.4d (`--solver simple`
for the game solver); `crates/scenarios/tests/gas_liquid_loop.rs` reads them.

```
cargo run --release -p refinery-cli -- run tools/steptime/prototypes/m92_4/hydrocracker_mixed.toml --ticks 2400 --out x.json
```

**On Newton both have a calm day**: 50 kg/s of oil, 5.3 / 5.8 kg/s of recycled
hydrogen, the drum at 150.0 bar and 3.0 m, the bed settling at 392.9 / 392.3 °C
in 20 minutes, 24 ms a tick before the loop was narrowed (release, a loaded
4-core machine).

**On the game solver, before M92.4d.** Three runs, 12 ticks each:

| loop | first tick | later ticks |
|---|---|---|
| reactor circuit 0.3 m, gas 0.2 m (0.6 bar round the loop outside its valve) | no answer in 5 000 sweeps | |
| 0.2 m throughout, 4 / 2 coil cells | 188 / 224 sweeps | 118–188 / 25–94 |
| 0.2 m and 0.15 m (these files), 4 cells | 76 sweeps | 24–73, 6–14 re-solves a tick |

A tick took seconds, each sweep trying several pressures at every node and each
trial flashing the stream anew. **Since M92.4d** (DESIGN §89.10) 6 000 ticks take
2 min 56 s and 4 min 4 s, and the wide loop (first row) solves.

**The purge does nothing here.** The slate's lightest lump boils at −10 °C, and
the cold oil takes nearly all of it: the drum's gas stays 99.9 % hydrogen. The
"purge shut" story needs a lighter product (methane, ethane) to build up.

**Nor does it with methane** (M92.4e, DESIGN §89.11): `hydrocracker_mixed_methane.toml`,
4 mol% methane in the makeup, its solubility from `methane_fit.py`. The oil carries the
methane away, and an open purge makes the gas slightly dirtier.

**With deeper cracking it does** (M92.4e, DESIGN §89.12): the shipped
`scenarios/hydrocracker_mixed.toml` cracks 61 % in three beds; since M92.4f (§89.13) so does
`scenarios/hydrocracker_mixed_hot_gas.toml`, the second layout.
