"""M95 plan: the off-gas on a condenser sized for a crude that already carries light gas.

python3 sized.py. vent.py's hand calculation, its assumptions with it (reflux and naphtha
held fixed), with the condenser's surface derived for each design crude at 1.23 bar, its
spare the joined plant's own (0.8698 free at rest). A few seconds; an estimate, not a run.
"""
import contextlib, io
import flash
with contextlib.redirect_stdout(io.StringIO()):
    import vent


def drum(light, ua, pressure):
    """The drum [K], the off-gas and the naphtha in it [kg/s], the surface used [W/K]."""
    flash.P_DRUM = vent.P_DRUM = pressure
    net = flash.overhead({"light_ends": light})
    need = lambda t: vent.surface(vent.split(net, t)[1], t)[1]
    lo, hi = flash.bubble(net, pressure), 380.0
    if need(lo) <= ua:
        return lo, 0.0, 0.0, need(lo)
    for _ in range(50):
        t = 0.5 * (lo + hi)
        lo, hi = (t, hi) if need(t) > ua else (lo, t)
    gas, _ = vent.split(net, t)
    total = sum(gas.values())
    return t, total, total - gas["light_ends"], ua


for design in (0.5, 1.0, 1.5):
    rest = drum(design, 1e12, 1.23e5)
    ua = rest[3] / vent.FREE
    print(f"condenser for {design} %: drum {rest[0] - 273.15:.1f} C at rest, built {ua / 1e3:.0f} kW/K")
    for light in (1.0, 2.0, 3.0):
        t, gas, naphtha, _ = drum(light, ua, 1.30e5)
        print(f"  crude at {light} %, drum at 1.30 bar: {t - 273.15:.1f} C, off-gas {gas:.2f} kg/s, naphtha {naphtha:.2f}")
