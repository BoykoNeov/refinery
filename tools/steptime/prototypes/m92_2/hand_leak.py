"""M92.2b's hand reference: a hole in a line of hydrogen and oil (DESIGN 89.3).

Independent of the engine's code. The stream's state at a pressure is an
ISENTHALPIC flash from its liquid-equivalent temperature T_le (the energy it
carries, in temperature form): the temperature T where the sensible heat and
the latent heat of the oil it boiled equal h(T_le), found by plain bisection,
each trial an isothermal flash from ../m92_1/hand_flash.py (hydrogen dissolving
by Guo 2022's fits). Heat capacities constant, latent heats Trouton's
(88 J/(mol K) x Tb), the gas carrying none; a dissolved gas takes no volume.

The jet is Leung's omega method (AIChE J. 32 (1986) 1743), omega by the
two-point recipe from the mixture's own flashes at P and 0.9 P,
omega = (v9/v0 - 1)/(1/0.9 - 1), the stream releasing vapour at P (eta_s = 1);
the flux G = g(eta_t) sqrt(P/v0), the throat at max(downstream ratio, the
choke), the hole Cd A G with Cd = 0.61. That recipe applied to a mixture with
a gas that does not condense is the engine's extension, stated as such.

Run: python hand_leak.py
"""
import math
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "m92_1"))
from hand_flash import C, R, SLATE, flash  # noqa: E402

CP = [2500.0, 2400.0, 14300.0]       # J/(kg K)
DENSITY = [850.0, 900.0, None]       # kg/m3, the gas none
CD = 0.61


def settle(w, t_le, p):
    """(T, q, v): an isenthalpic flash of mass fractions w from T_le at p."""
    cp = sum(a * b for a, b in zip(w, CP))
    lam = [None if c[3] else C * c[1] / c[2] for c in SLATE]  # J/kg

    def state(t):
        beta, q, x, y, _ = flash(w, t, p)
        mv = sum(yc * c[2] for yc, c in zip(y, SLATE))
        # Vapour mass per kg of stream by member, from the mole split.
        z_moles = sum(wc / c[2] for wc, c in zip(w, SLATE))  # mol per kg
        vap_mass = [beta * z_moles * yc * c[2] for yc, c in zip(y, SLATE)]
        latent = sum(m * l for m, l in zip(vap_mass, lam) if l is not None)
        return q, x, y, mv, latent

    def excess(t):
        return cp * (t - t_le) + state(t)[4]

    all_boiled = sum(wc * l for wc, l in zip(w, lam) if l is not None)
    lo, hi = t_le - all_boiled / cp, t_le
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        if excess(mid) > 0:
            hi = mid
        else:
            lo = mid
    t = 0.5 * (lo + hi)
    q, x, y, mv, _ = state(t)
    rho_v = p * mv / (R * t)
    # The liquid's mass fractions; its density the cuts' volume alone.
    xm = [xc * c[2] for xc, c in zip(x, SLATE)]
    s = sum(xm)
    xm = [v / s for v in xm]
    rho_l = 1.0 / sum(f / d for f, d in zip(xm, DENSITY) if d is not None)
    v = q / rho_v + (1.0 - q) / rho_l
    return t, q, v, rho_v, rho_l


def g(eta, omega):
    """Leung's normalised flux, eta_s = 1."""
    if eta <= 0:
        return 0.0
    work = omega * math.log(1.0 / eta) - (omega - 1.0) * (1.0 - eta)
    vol = omega * (1.0 / eta - 1.0) + 1.0
    return math.sqrt(2.0 * work) / vol if work > 0 and vol > 0 else 0.0


def critical(omega):
    lo, hi = 1e-12, 1.0
    for _ in range(300):
        m1, m2 = lo + (hi - lo) / 3, hi - (hi - lo) / 3
        if g(m1, omega) < g(m2, omega):
            lo = m1
        else:
            hi = m2
    return 0.5 * (lo + hi)


def leak(w, t_le, p_up, p_down, area, omega_shift=0.0):
    _, _, v0, _, _ = settle(w, t_le, p_up)
    _, _, v9, _, _ = settle(w, t_le, 0.9 * p_up)
    omega = max((v9 / v0 - 1.0) / (1.0 / 0.9 - 1.0) + omega_shift, 0.0)
    throat = max(p_down / p_up, critical(omega))
    return CD * area * g(throat, omega) * math.sqrt(p_up / v0), omega, throat, v0


if __name__ == "__main__":
    # The M92.2b test plant's hole (gas_liquid_furnace.rs), the state the
    # engine leaves its junction in the tick before (pinned in the test).
    import json
    state = json.loads(sys.argv[1]) if len(sys.argv) > 1 else None
    if state:
        w, t, latent, p_up, p_down, area = (state[k] for k in ("w", "t", "latent", "p_up", "p_down", "area"))
        t_le = t + latent / sum(a * b for a, b in zip(w, CP))
        m, omega, throat, v0 = leak(w, t_le, p_up, p_down, area)
        print(f"leak {m!r} kg/s, omega {omega!r}, throat {throat!r}, v0 {v0!r}")
        # Item 3: the hydrogen expanding isentropically instead of at the
        # stream's temperature: Leung's omega for a gas that does not boil is
        # alpha0/k, so the isentropic jet's omega is less by alpha0 (1 - 1/k).
        _, q, v0, rho_v, _ = settle(w, t_le, p_up)
        alpha0 = (q / rho_v) / v0
        gamma = CP[2] / (CP[2] - R / SLATE[2][2])
        m_s, omega_s, _, _ = leak(w, t_le, p_up, p_down, area, -alpha0 * (1.0 - 1.0 / gamma))
        print(f"vapour volume share {alpha0:.4f}, hydrogen gamma {gamma:.4f}: isentropic leak "
              f"{m_s:.6f} kg/s, omega {omega_s:.4f}: {100 * (m_s / m - 1):+.2f} %")
