"""M92.2c's hand reference: one tick of a catalyst bed on a line of hydrogen
and oil (DESIGN 89.4).

Independent of the engine's code. The bed's feed is flashed at the bed's own
temperature and pressure (an isothermal flash: plain bisection for
Rachford-Rice, plain substitution for hydrogen's K = H(x, T)/P, Guo et al.
2022's fits averaged by the law-carrying cuts' mole shares, as
../m92_1/hand_flash.py does). The residence time is the LIQUID's,
tau = V rho_l / (m (1 - q)), the hydrogen factor f = (p_H2 / p_ref)^n at the
hydrogen's partial pressure in the vapour. The four-lump hydrocracking network
(Song 2017's calibration, DESIGN 62.3) is solved as the exponential of its
triangular rate matrix by Parlett's recurrence over f tau. The hydrogen
consumed, D = m sum (y_out - y_in) u, leaves the gas and joins the lumps by
y_out u. The bed's first law is stepped exactly,
C dT/dt = Q + H_in - H_out(T_b) linearised by W = m cp, the outflow taken from
the stored change, and that outflow settled by an isenthalpic flash at the
bed's pressure (plain bisection). Heat capacities constant, latent heats
Trouton's (88 J/(mol K) x Tb), the gas carrying none; a dissolved gas takes
no volume. Standard library only.

The heat of reaction holds at the calibration's 390 C (M92.2d, DESIGN 89.4):
on the sensible datum h = cp (T - 273.15), D kilograms leave the hydrogen at
its cp and arrive in the lumps at theirs, so D (cp_H2 - cp_oil)(T - 273.15)
would show up as heat on top of formation enthalpies that already hold the
hydrogen's. The products' enthalpy change at 390 C is taken off, leaving
D (cp_H2 - cp_oil)(T_b - 663.15 K), Kirchhoff's slope. Printed: the bed's heat
per kilogram of hydrogen consumed, the datum heat the anchor removes, and the
slope's size over 390 +/- 30 C.

Run: python hand_bed.py
"""
import math

R = 8.314_462_618_153_24
P_ATM = 101_325.0
C = 88.0
T_REF = 273.15
HOUR = 3600.0
# name, Tb [K], M [kg/mol], gas?, law (a Pa, b Pa, c Pa/K, held K) or None,
# density kg/m3 or None, cp J/(kg K)
EICOSANE = (117.55717829642199e6, 97.048355832363995e6, -0.37114383527897199e6, 150.05 + 273.15)
OCTADECANE = (97.851554892479598e6, 85.4328148338669e6, -0.31686060714807701e6, 150.05 + 273.15)
SLATE = [
    ("vgo", 450.0 + 273.15, 0.40, False, EICOSANE, 900.0, 2400.0),
    ("distillate", 260.0 + 273.15, 0.20, False, OCTADECANE, 830.0, 2500.0),
    ("naphtha", 120.0 + 273.15, 0.11, False, None, 740.0, 2600.0),
    ("gas", -10.0 + 273.15, 0.05, False, None, 550.0, 2800.0),
    ("hydrogen", -252.87 + 273.15, 0.002016, True, None, None, 14300.0),
]
H2 = 4
# The bed (gas_liquid_bed.rs).
CAPACITY = 30.0e6
VOLUME = 20.0
ORDER = 0.5
P_REF = 100.0e5
UPTAKE = [0.0, 0.020, 0.035, 0.070, 0.0]
DT = 0.5
# Song 2017's calibration (hydrocracking.rs): k at 390 C [1/s], paths
# vgo->dist, vgo->naph, vgo->gas, dist->naph, dist->gas, naph->gas.
K_REF = [0.916986030 / HOUR, 0.334767219 / HOUR, 0.047529735 / HOUR,
         0.100 / HOUR, 0.030 / HOUR, 0.040 / HOUR]
E_ACT = 150.0e3
T_K_REF = 663.15
H_FORM = [0.0, -350.0e3, -600.0e3, -1200.0e3]


def moles(mass):
    n = [m / c[2] for m, c in zip(mass, SLATE)]
    s = sum(n)
    return [v / s for v in n]


def k_liquid(c, t, p):
    return P_ATM * math.exp((C / R) * (1.0 - c[1] / t)) / p


def henry(liquid_x, x_gas, t):
    weight = total = 0.0
    for c, x in zip(SLATE, liquid_x):
        if c[4] is not None and x > 0:
            a, b, cc, held = c[4]
            weight += x
            total += x * (a + b * x_gas + cc * (min(t, held) - 273.15))
    return total / weight


def rr(z, k):
    f = lambda beta: sum(zc * (kc - 1) / (1 + beta * (kc - 1)) for zc, kc in zip(z, k))
    if f(0.0) <= 0:
        return 0.0
    if f(1.0) >= 0:
        return 1.0
    lo, hi = 0.0, 1.0
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        if f(mid) > 0:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)


def flash(mass, t, p):
    """(beta, mass vapour share, x, y, latent J/kg of stream, rho_l)."""
    z = moles(mass)
    feed_liquid = [zc if not c[3] else 0.0 for zc, c in zip(z, SLATE)]
    kh = henry([v / sum(feed_liquid) for v in feed_liquid], 0.0, t) / p
    for _ in range(500):
        k = [kh if c[3] else k_liquid(c, t, p) for c in SLATE]
        beta = rr(z, k)
        x = [zc / (1 + beta * (kc - 1)) for zc, kc in zip(z, k)]
        sx = sum(x)
        x = [v / sx for v in x]
        new = henry(x, x[H2], t) / p
        if abs(new - kh) <= 1e-15 * kh:
            break
        kh = new
    y = [kc * xc for kc, xc in zip(k, x)]
    sy = sum(y)
    y = [v / sy for v in y]
    mv = sum(yc * c[2] for yc, c in zip(y, SLATE))
    ml = sum(xc * c[2] for xc, c in zip(x, SLATE))
    q = beta * mv / (beta * mv + (1 - beta) * ml)
    # Latent: beta moles of vapour per mole of feed, Trouton's C Tb per mole of
    # each condensing cut in it; per kg of stream over the feed's molar mass.
    mz = sum(zc * c[2] for zc, c in zip(z, SLATE))
    latent = beta * sum(yc * C * c[1] for yc, c in zip(y, SLATE) if not c[3]) / mz
    xm = [xc * c[2] for xc, c in zip(x, SLATE)]
    s = sum(xm)
    xm = [v / s for v in xm]
    rho_l = 1.0 / sum(f / c[5] for f, c in zip(xm, SLATE) if c[5] is not None)
    return beta, q, x, y, latent, rho_l


def h(w, t):
    return sum(wc * c[6] for wc, c in zip(w, SLATE)) * (t - T_REF)


def cp(w):
    return sum(wc * c[6] for wc, c in zip(w, SLATE))


def crack(w, t, space_time):
    """The four lumps after `space_time` s at t: exp(K^T tau) y0, Parlett."""
    shift = math.exp(-E_ACT / R * (1.0 / t - 1.0 / T_K_REF))
    k = [v * shift for v in K_REF]
    # Upper-triangular generator A, dy/dtau = A^T y written with A[i][j] the
    # rate from lump i to lump j (i < j) and A[i][i] = -its exit rate.
    a = [[0.0] * 4 for _ in range(4)]
    a[0][1], a[0][2], a[0][3] = k[0], k[1], k[2]
    a[1][2], a[1][3] = k[3], k[4]
    a[2][3] = k[5]
    for i in range(4):
        a[i][i] = -sum(a[i][j] for j in range(4) if j != i)
    # F = exp(A tau) by Parlett's recurrence (Golub & Van Loan, Matrix
    # Computations, 3rd ed., algorithm 9.1.1).
    lam = [a[i][i] * space_time for i in range(4)]
    tt = [[a[i][j] * space_time for j in range(4)] for i in range(4)]
    f = [[0.0] * 4 for _ in range(4)]
    for i in range(4):
        f[i][i] = math.exp(lam[i])
    for p in range(1, 4):
        for i in range(4 - p):
            j = i + p
            s = tt[i][j] * (f[j][j] - f[i][i])
            for kk in range(i + 1, j):
                s += tt[i][kk] * f[kk][j] - f[i][kk] * tt[kk][j]
            f[i][j] = s / (tt[j][j] - tt[i][i])
    y0 = w[:4]
    # Mass in lump j: sum_i y0_i F[i][j] (row i: where lump i's mass goes).
    out = [sum(y0[i] * f[i][j] for i in range(4)) for j in range(4)]
    return out + w[4:]


def settle(w, t_le, p):
    """(T, q, latent): the isenthalpic flash of w from T_le at p."""
    target = h(w, t_le)
    all_boiled = sum(wc * C * c[1] / c[2] for wc, c in zip(w, SLATE) if not c[3])
    lo, hi = t_le - all_boiled / cp(w), t_le
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        if h(w, mid) + flash(w, mid, p)[4] - target > 0:
            hi = mid
        else:
            lo = mid
    t = 0.5 * (lo + hi)
    return t, flash(w, t, p)[1], target - h(w, t)


def bed_tick(t_start, mass, w_in, t_in, lat_in, friction, p_bed):
    _, q, _, y, _, rho_l = flash(w_in, t_start, p_bed)
    p_h2 = y[H2] * p_bed
    factor = (p_h2 / P_REF) ** ORDER
    tau = VOLUME * rho_l / (mass * (1.0 - q))
    w_r = crack(w_in, t_start, factor * tau)
    dh = sum((a - b) * hf for a, b, hf in zip(w_r[:4], w_in[:4], H_FORM))
    demand = mass * sum((a - b) * u for a, b, u in zip(w_r, w_in, UPTAKE))
    held = sum(a * u for a, u in zip(w_r, UPTAKE))
    share = demand / mass
    w_out = [a + share * a * u / held for a, u in zip(w_r, UPTAKE)]
    w_out[H2] = w_r[H2] - share
    # The heat at 390 C is the calibrated one: the datum's move of D between
    # heat capacities taken off there (Kirchhoff from T_K_REF, not from 0 C).
    released = -mass * dh + mass * (h(w_out, T_K_REF) - h(w_r, T_K_REF))
    cp_lumps = sum(wc * c[6] for wc, c in zip(w_out[:4], SLATE[:4])) / sum(w_out[:4])
    inflow = mass * (h(w_in, t_in) + lat_in) + friction
    lat_bed = flash(w_out, t_start, p_bed)[4]
    out_at_bed = mass * (h(w_out, t_start) + lat_bed)
    x = mass * cp(w_out) * DT / CAPACITY
    phi = -math.expm1(-x) / x
    end = t_start + (released + inflow - out_at_bed) * DT / CAPACITY * phi
    outflow = inflow + released - CAPACITY * (end - t_start) / DT
    t_le = T_REF + outflow / (mass * cp(w_out))
    t_out, q_out, lat_out = settle(w_out, t_le, p_bed)
    return dict(p_h2=p_h2, factor=factor, tau=tau, released=released, demand=demand,
                end=end, t_out=t_out, q_out=q_out, lat_out=lat_out, w_out=w_out,
                removed=mass * (h(w_r, T_K_REF) - h(w_out, T_K_REF)),
                slope=(SLATE[H2][6] - cp_lumps))


if __name__ == "__main__":
    # The M92.2c test plant's bed (gas_liquid_bed.rs, mix then heat, Newton),
    # its tick 11, the inputs as the engine leaves them (pinned in the test).
    # The bed is fed by the downstream half of the furnace's outlet pipe (split
    # at its dormant hole), whose temperature is its outlet's, its friction
    # heat already in it: no friction term on top.
    r = bed_tick(
        t_start=673.9398723008118,
        mass=37.66247302184807,
        w_in=[1.0 - 0.04443700035479815, 0.0, 0.0, 0.0, 0.04443700035479815],
        t_in=690.631972230399,
        lat_in=4659.955570658669,
        friction=0.0,
        p_bed=14765827.433863476,
    )
    for key in ("p_h2", "factor", "tau", "released", "demand", "end", "t_out", "q_out",
                "lat_out"):
        print(f"{key} = {r[key]!r}")
    print(f"w_out = {r['w_out']!r}")
    d = r["demand"]
    print(f"bed heat per kg of hydrogen consumed: {r['released'] / d / 1e6:.4f} MJ/kg, "
          f"{r['released'] / d * 2.016e-3 / 1e3:.2f} kJ per mol of H2")
    print(f"datum heat the 390 C anchor removes: {r['removed']:.6e} W, "
          f"{r['removed'] / d / 1e6:.4f} MJ per kg of hydrogen")
    print(f"Kirchhoff slope left: {r['slope'] * 30.0 / 1e6:.4f} MJ per kg of hydrogen "
          f"at 390 +/- 30 C ({r['slope']:.0f} J/(kg K) of hydrogen consumed)")
