"""M95.0 (plan Level 2.0): what a crude column's reflux drum would send off as gas.

stdlib only: python3 flash.py

The drum passes on, as liquid product and as off-gas, exactly the column's net
overhead; the reflux goes round and cancels at steady state. So the drum is an
isothermal Rachford-Rice flash of the net overhead at the drum's temperature
and pressure, whatever the reflux ratio. K-values are the engine's own:
Raoult over Trouton's vapour pressure, C = 88 J/(mol K) (solvers/thermo.rs).

Net overhead: crude_unit_hydrocracker_nitrogen at rest (its drum's composition
and distillate, 6000 ticks, Newton) plus the light gas the crude brings, all
of which goes overhead.
"""
import math

R, C, ATM = 8.314462618, 88.0, 101325.0
CRUDE = 103.57  # kg/s
P_DRUM = 1.23e5
# name: (tb K, kg/mol). Pure light gases: NIST WebBook normal boiling points.
CUTS = {
    "ethane": (184.6, 0.03007), "propane": (231.1, 0.04410),
    "isobutane": (261.4, 0.05812), "butane": (272.7, 0.05812),
    "light_ends": (263.15, 0.050),  # the joined plant's own cut
    "light_naphtha": (343.15, 0.095), "heavy_naphtha": (423.15, 0.130),
    "kerosene": (493.15, 0.170),
}
NAPHTHA = {"light_naphtha": 0.36087 * 22.785, "heavy_naphtha": 0.58853 * 22.785,
           "kerosene": 0.05058 * 22.785}
# wt% on crude: propane, isobutane, n-butane; ExxonMobil's published assays as
# quoted by a web search (the site refuses a scripted download, so NOT read
# at the source). Methane + ethane is 0.00-0.01 % in all of them.
ASSAYS = {"Azeri Light": (0.01, 0.29, 0.28, 0.76), "Upper Zakum": (0.01, 0.38, 0.37, 1.26),
          "WTI Light": (0.01, 0.50, 0.35, 1.37), "Bakken": (0.01, 0.51, 0.44, 1.97)}


def k(c, t, p):
    return ATM * math.exp(C / R * (1 - CUTS[c][0] / t)) / p


def flash(kg, t, p):
    """Vapour and liquid [kg/s per cut]; bisection on the vapour share."""
    n = {c: m / CUTS[c][1] for c, m in kg.items() if m > 0}
    total = sum(n.values())
    z = {c: v / total for c, v in n.items()}
    f = lambda v: sum(z[c] * (k(c, t, p) - 1) / (1 + v * (k(c, t, p) - 1)) for c in z)
    if f(0.0) <= 0:
        return {c: 0.0 for c in n}, {c: n[c] * CUTS[c][1] for c in n}
    if f(1.0) >= 0:
        return {c: n[c] * CUTS[c][1] for c in n}, {c: 0.0 for c in n}
    lo, hi = 0.0, 1.0
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        lo, hi = (mid, hi) if f(mid) > 0 else (lo, mid)
    v = 0.5 * (lo + hi)
    vap = {c: v * total * k(c, t, p) * z[c] / (1 + v * (k(c, t, p) - 1)) * CUTS[c][1] for c in n}
    return vap, {c: n[c] * CUTS[c][1] - vap[c] for c in n}


def bubble(kg, p):
    n = {c: m / CUTS[c][1] for c, m in kg.items() if m > 0}
    s = sum(n.values())
    lo, hi = 150.0, 600.0
    for _ in range(100):
        t = 0.5 * (lo + hi)
        lo, hi = (lo, t) if sum(n[c] / s * k(c, t, p) for c in n) > 1 else (t, hi)
    return t


def overhead(gas):
    return NAPHTHA | {c: w / 100 * CRUDE for c, w in gas.items()}


def report(name, gas):
    kg = overhead(gas)
    print(f"\n{name}: {sum(gas.values()):.2f} % light gas, {sum(gas.values())/100*CRUDE:.2f} kg/s; "
          f"all of it condenses at {P_DRUM/1e5:.2f} bar below {bubble(kg, P_DRUM)-273.15:.1f} C")
    print("  drum C | off-gas kg/s | light gas in it kg/s | share of the light gas | naphtha lost kg/s")
    for tc in (40, 50, 60, 70, 80, 90):
        vap, _ = flash(kg, tc + 273.15, P_DRUM)
        lg = sum(vap[c] for c in gas if c in vap)
        tot = sum(vap.values())
        print(f"  {tc:6} | {tot:12.3f} | {lg:20.3f} | {lg/(sum(gas.values())/100*CRUDE):22.1%} | {tot-lg:8.3f}")


if __name__ == "__main__":
    # check: the engine's own drum, 101.7 C with no light gas; 74.8/59.3/41.7 C with it
    print(f"check, no light gas: bubble {bubble(NAPHTHA, P_DRUM)-273.15:.1f} C (engine 101.7)")
    names = ("ethane", "propane", "isobutane", "butane")
    for a, w in ASSAYS.items():
        report(a, dict(zip(names, w)))
    for w in (0.5, 1.0, 2.0):
        report(f"the plant's own light_ends cut at {w} %", {"light_ends": w})
