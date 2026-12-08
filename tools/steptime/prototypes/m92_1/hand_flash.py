"""M92.1's hand reference: a gas-and-liquid isothermal flash, hydrogen dissolving.

Independent of the engine's code: plain bisection for Rachford-Rice (Rachford &
Rice, Trans. AIME 195 (1952)) and plain successive substitution for hydrogen's
K = H(x, T)/P, H from Guo et al. 2022 (Petroleum Science 19, 363; eqs. 1-2;
per-compound fits from its mmc1.xlsx), the temperature held at the compound's
hottest measured point (the user, 2026-12-08), the per-cut constants averaged by
the liquid cuts' mole shares (the engine's rule, DESIGN 89.1). Liquid cuts: Trouton
K = exp((C/R)(1 - Tb/T)) * P_atm / P, C = 88 J/(mol K). Standard library only.
Run: python hand_flash.py
"""
import math

R = 8.314_462_618_153_24
P_ATM = 101_325.0
C = 88.0
# name, Tb [K], M [kg/mol], gas?, law (a Pa, b Pa, c Pa/K, held K) or None
DIESEL = ("diesel", 300.0 + 273.15, 0.22, False,
          (97.851554892479598e6, 85.4328148338669e6, -0.31686060714807701e6, 150.05 + 273.15))
GAS_OIL = ("gas_oil", 380.0 + 273.15, 0.30, False,
           (117.55717829642199e6, 97.048355832363995e6, -0.37114383527897199e6, 150.05 + 273.15))
H2 = ("hydrogen", -252.87 + 273.15, 0.002016, True, None)
SLATE = [DIESEL, GAS_OIL, H2]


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
    z = moles(mass)
    feed_liquid = [zc if not c[3] else 0.0 for zc, c in zip(z, SLATE)]
    kh = henry([v / sum(feed_liquid) for v in feed_liquid], 0.0, t) / p
    for _ in range(500):
        k = [kh if c[3] else k_liquid(c, t, p) for c in SLATE]
        beta = rr(z, k)
        x = [zc / (1 + beta * (kc - 1)) for zc, kc in zip(z, k)]
        sx = sum(x)
        x = [v / sx for v in x]
        new = henry(x, x[2], t) / p
        if abs(new - kh) <= 1e-15 * kh:
            break
        kh = new
    y = [kc * xc for kc, xc in zip(k, x)]
    sy = sum(y)
    y = [v / sy for v in y]
    mv = sum(yc * c[2] for yc, c in zip(y, SLATE))
    ml = sum(xc * c[2] for xc, c in zip(x, SLATE))
    q = beta * mv / (beta * mv + (1 - beta) * ml)
    return beta, q, x, y, kh


if __name__ == "__main__":
    feed = [3.0, 11.5, 2.06]  # kg/s: diesel, gas oil, hydrogen
    for label, t, p in (("bed 395 C, 150 bar", 668.15, 150e5),
                        ("separator 65 C, 150 bar", 338.15, 150e5),
                        ("depressured 395 C, 2 bar", 668.15, 2e5)):
        beta, q, x, y, kh = flash(feed, t, p)
        print(f"{label}: beta = {beta:.15f}, vapour mass share = {q:.15f}, "
              f"x_H2 = {x[2]:.15f}, K_H2 = {kh:.15f}")
        print(f"    liquid x = {[round(v, 12) for v in x]}, vapour y = {[round(v, 12) for v in y]}")

    # The M92.1 test plant's junction (gas_liquid_line_reference.rs), its
    # settled state as the engine gives it: is the vapour share the flash's?
    junction = [0.19102994065520165, 0.7641197626208066, 0.04485029672399181]
    beta, q, x, y, kh = flash(junction, 645.68363260537910264, 15840754.22987876273691654)
    print(f"test plant junction: vapour mass share = {q:.15f}, x_H2 = {x[2]:.15f}")
