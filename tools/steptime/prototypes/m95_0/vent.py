"""M95.0: the off-gas that would hold the drum at 1.23 bar on the condenser as built.

python3 vent.py. By hand, steady: the overhead vapour is the net overhead (flash.py)
plus a reflux of 4 x 22.785 kg/s of the drum's liquid. It cools from its dew point
to the drum's temperature against counter-current water (35 C, 1000 kg/s), the
condensing curve in 60 zones, its heat scaled to the engine's at rest; the drum's temperature is where the zones ask for the
surface there is. Checked on the engine at rest: the surface it uses, 0.8698 of 682.5 kW/K.
Held fixed: the reflux, the naphtha going overhead. So an estimate, not a run.
"""
from flash import CUTS, C, P_DRUM, bubble, flash, overhead, NAPHTHA, ASSAYS

CP = {"light_naphtha": 2200, "heavy_naphtha": 2100, "kerosene": 2050}
UA, FREE, WATER, T_W = 682.5e3, 0.8698, 1000 * 4184.0, 308.15
REFLUX = 4 * 22.785
# The vapour comes in hotter than its dew point (163 C off the top stage) and the engine
# spreads its whole duty over the curve: at rest 48.73 MW against the curve's 45.01.
SUPERHEAT = 48.73 / 45.01


def enthalpy(vap, liq, t):
    """[W], liquid at 0 C the datum, latent by Trouton (88 Tb per mol)."""
    h = sum((vap[c] + liq[c]) * CP.get(c, 2300) * (t - 273.15) for c in vap)
    return h + sum(vap[c] / CUTS[c][1] * C * CUTS[c][0] for c in vap)


def dew(kg):
    lo, hi = bubble(kg, P_DRUM), 600.0
    for _ in range(80):
        t = 0.5 * (lo + hi)
        _, l = flash(kg, t, P_DRUM)
        lo, hi = (t, hi) if sum(l.values()) > 0 else (lo, t)
    return hi


def surface(kg, t_drum, zones=60):
    """Heat taken [W] and the UA it needs [W/K]."""
    top = dew(kg)
    ts = [top + (t_drum - top) * j / zones for j in range(zones + 1)]
    h = [SUPERHEAT * enthalpy(*flash(kg, t, P_DRUM), t) for t in ts]
    need, tw = 0.0, T_W  # the water enters at the drum's end
    for j in range(zones, 0, -1):
        q = h[j - 1] - h[j]
        t2 = tw + q / WATER
        gap = 0.5 * ((ts[j] - tw) + (ts[j - 1] - t2))
        if gap <= 0:
            return h[0] - h[-1], float("inf")
        need, tw = need + q / gap, t2
    return h[0] - h[-1], need


def split(net, t):
    """Off-gas and the drum's liquid; the condenser's feed = net + reflux."""
    vap, liq = flash(net, t, P_DRUM)
    s = sum(liq.values())
    return vap, {c: net[c] + REFLUX * liq[c] / s for c in net}


q, ua = surface(split(NAPHTHA, bubble(NAPHTHA, P_DRUM))[1], bubble(NAPHTHA, P_DRUM))
print(f"check: {q/1e6:.2f} MW (engine 48.73) on {ua/1e3:.0f} kW/K (engine {UA*FREE/1e3:.0f})")
names = ("ethane", "propane", "isobutane", "butane")
cases = {f"light_ends {w} %": {"light_ends": w} for w in (0.5, 1.0, 2.0)}
cases |= {a: dict(zip(names, w)) for a, w in ASSAYS.items()}
for name, gas in cases.items():
    net = overhead(gas)
    lo = bubble(net, P_DRUM)
    if surface(split(net, lo)[1], lo)[1] <= UA:
        print(f"{name}: condenses whole at {lo-273.15:.1f} C"); continue
    hi = 380.0
    for _ in range(50):
        t = 0.5 * (lo + hi)
        lo, hi = (t, hi) if surface(split(net, t)[1], t)[1] > UA else (lo, t)
    vap, _ = split(net, t)
    v, lg = sum(vap.values()), sum(vap[c] for c in gas)
    mol = sum(vap[c] / CUTS[c][1] for c in vap)
    vol = mol * 8.314 * t / P_DRUM
    print(f"{name}: drum {t-273.15:.1f} C, off-gas {v:.2f} kg/s ({vol:.2f} m3/s, M {v/mol*1e3:.0f} g/mol, "
          f"{lg/v:.0%} light gas, {v-lg:.2f} kg/s naphtha), {surface(split(net,t)[1],t)[0]/1e6:.1f} MW, "
          f"the drum's 9.35 m3 of gas turned over in {9.35/vol:.0f} s")
