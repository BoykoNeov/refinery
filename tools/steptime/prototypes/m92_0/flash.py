"""M92.0 study item 1: the oil evaporating into the hydrogen, by the engine's
own equilibrium (Trouton/Raoult, `TroutonThermo::k_value`, C = 88), the
hydrogen a non-condensing gas. A hand Rachford-Rice flash, not engine code.

Run: python flash.py   (stdlib only; prints the tables FINDINGS.md quotes)
"""
import math

R = 8.314462618
P_ATM = 101325.0
C_TROUTON = 88.0

# The joined plant's slate (scenarios/crude_unit_hydrocracker.toml).
# name, tb [C], M [kg/mol], liquid density [kg/m3], cp [J/kg/K]
SLATE = [
    ("light_naphtha", 70.0, 0.095, 680.0, 2200.0),
    ("heavy_naphtha", 150.0, 0.13, 750.0, 2100.0),
    ("kerosene", 220.0, 0.17, 800.0, 2050.0),
    ("diesel", 300.0, 0.22, 850.0, 2000.0),
    ("gas_oil", 380.0, 0.30, 900.0, 1950.0),
    ("residue", 560.0, 0.55, 980.0, 1850.0),
    ("light_ends", -10.0, 0.050, 550.0, 2300.0),
    ("hydrogen", -252.87, 0.002016, None, 14300.0),
]
H2 = 7

# Calm day, measured on crude_unit_hydrocracker.toml (Newton, 600 ticks):
# the gas oil draw (into the bed) and the bed's oil outlet.
DRAW = [0.0003, 0.00203, 0.00839, 0.1556, 0.79563, 0.03804, 0.0]
BED_OUT = [0.01777, 0.02822, 0.05171, 0.2175, 0.63979, 0.03804, 0.00697]
OIL_KG_S = 14.4997
H2_KG_S = 2.06


def k_value(i, t_k, p_pa):
    name, tb_c, *_ = SLATE[i]
    if i == H2:
        return math.inf
    tb = tb_c + 273.15
    psat = P_ATM * math.exp((C_TROUTON / R) * (1.0 - tb / t_k))
    return psat / p_pa


def flash(oil_mass_fractions, oil_kg_s, h2_kg_s, t_c, p_bar):
    """Isothermal flash; returns a dict of the split."""
    t = t_c + 273.15
    p = p_bar * 1e5
    mol = [oil_kg_s * w / SLATE[i][2] for i, w in enumerate(oil_mass_fractions)]
    mol.append(h2_kg_s / SLATE[H2][2])
    total = sum(mol)
    z = [m / total for m in mol]
    k = [k_value(i, t, p) for i in range(len(SLATE))]

    def rr(v):
        s = 0.0
        for zi, ki in zip(z, k):
            if math.isinf(ki):
                s += zi / v  # (K-1)/(1+V(K-1)) -> 1/V as K -> inf
            else:
                s += zi * (ki - 1.0) / (1.0 + v * (ki - 1.0))
        return s

    # V lies in (z_H2, 1]; rr is decreasing in V.
    lo, hi = z[H2] * (1 + 1e-15), 1.0
    if rr(hi) > 0:
        v = 1.0
    else:
        for _ in range(200):
            mid = 0.5 * (lo + hi)
            if rr(mid) > 0:
                lo = mid
            else:
                hi = mid
        v = 0.5 * (lo + hi)
    x, y = [], []
    for zi, ki in zip(z, k):
        if math.isinf(ki):
            x.append(0.0)
            y.append(zi / v)
        else:
            xi = zi / (1.0 + v * (ki - 1.0))
            x.append(xi)
            y.append(ki * xi)
    vap_mol = v * total
    liq_mol = (1 - v) * total
    vap_kg = [vap_mol * yi * SLATE[i][2] for i, yi in enumerate(y)]
    liq_kg = [liq_mol * xi * SLATE[i][2] for i, xi in enumerate(x)]
    mv = sum(vap_kg)
    ml = sum(liq_kg)
    # Ideal gas vapour; volume-additive liquid (the engine's mixture_density).
    m_bar_v = mv / vap_mol
    rho_v = p * m_bar_v / (R * t)
    vol_l = sum(liq_kg[i] / SLATE[i][3] for i in range(H2)) if ml > 0 else 0.0
    vol_v = mv / rho_v
    # Latent heat taken by the oil that went to vapour [W], Trouton dh = C*tb.
    latent_w = sum(
        vap_kg[i] / SLATE[i][2] * C_TROUTON * (SLATE[i][1] + 273.15) for i in range(H2)
    )
    cp_flow = sum(liq_kg[i] * SLATE[i][4] for i in range(len(SLATE))) + sum(
        vap_kg[i] * SLATE[i][4] for i in range(len(SLATE))
    )
    oil_vap = sum(vap_kg[:H2])
    return {
        "V_mol": v,
        "vap_mass_share": mv / (mv + ml),
        "vap_vol_share": vol_v / (vol_v + vol_l),
        "oil_evaporated_share": oil_vap / oil_kg_s,
        "liquid_kg_s": ml,
        "liquid_m3_s": vol_l,
        "h2_purity_mol": y[H2],
        "latent_mw": latent_w / 1e6,
        "cooling_k": latent_w / cp_flow,
        "per_cut_evaporated": [
            vap_kg[i] / (oil_kg_s * oil_mass_fractions[i]) if oil_mass_fractions[i] > 0 else 0.0
            for i in range(H2)
        ],
        "liq_h2_kg_s": liq_kg[H2],
    }


def all_liquid_m3_s(oil_mass_fractions, oil_kg_s):
    return sum(oil_kg_s * w / SLATE[i][3] for i, w in enumerate(oil_mass_fractions))


def row(label, f, ref_vol):
    names = [s[0] for s in SLATE[:H2]]
    evap = ", ".join(
        f"{n} {100*e:.1f}%" for n, e in zip(names, f["per_cut_evaporated"]) if e > 0.005
    )
    print(
        f"{label:34s} vapour {100*f['vap_mass_share']:5.1f}% mass {100*f['vap_vol_share']:5.1f}% vol | "
        f"oil evaporated {100*f['oil_evaporated_share']:5.1f}% | liquid {f['liquid_kg_s']:6.2f} kg/s, "
        f"volume x{f['liquid_m3_s']/ref_vol:5.3f} | H2 {100*f['h2_purity_mol']:5.1f} mol% of vapour | "
        f"latent {f['latent_mw']:5.2f} MW = {f['cooling_k']:5.1f} K"
    )
    print(f"{'':34s} evaporated per cut: {evap}")


if __name__ == "__main__":
    ref_in = all_liquid_m3_s(DRAW, OIL_KG_S)
    ref_out = all_liquid_m3_s(BED_OUT, OIL_KG_S)
    print("Into the bed (the draw + 2.06 kg/s H2), 150 bar:")
    for t in (360, 375, 384, 395, 405, 420):
        row(f"  {t} C", flash(DRAW, OIL_KG_S, H2_KG_S, t, 150), ref_in)
    print("Out of the bed (the calm bed's oil + 2.04 kg/s H2), 150 bar:")
    for t in (395, 400):
        row(f"  {t} C", flash(BED_OUT, OIL_KG_S, 2.04, t, 150), ref_out)
    print("The separator (bed outlet cooled), 150 bar:")
    for t in (40, 50, 66):
        row(f"  {t} C", flash(BED_OUT, OIL_KG_S, 2.04, t, 150), ref_out)
    print("Depressured, the hydrogen held at 2.06 kg/s (an ARTIFACT: the loop's")
    print("compressor moves a near-constant volume, so its mass falls with P):")
    for p in (100, 50, 30, 10):
        row(f"  {p} bar", flash(DRAW, OIL_KG_S, H2_KG_S, 395, p), ref_in)
    # Measured on the joined plant (M92.0 probe: the gas heater +30 K, the
    # bed's trip at 420 C, the loop venting): separator pressure, hydrogen to
    # the bed, the bed's temperature, minute by minute.
    DEPRESSURE = [
        (8, 146.13, 2.0163, 420.48), (10, 107.18, 1.5995, 426.23),
        (13, 70.05, 1.1315, 433.52), (16, 46.63, 0.7945, 439.19),
        (19, 30.90, 0.5496, 442.96), (22, 20.13, 0.3732, 443.96),
        (27, 9.61, 0.1899, 437.06), (32, 4.84, 0.0979, 422.32),
        (40, 2.16, 0.0411, 402.09),
    ]
    print("Depressured as the joined plant's loop does it (measured P, H2 flow, bed T):")
    for minute, p, h2, t in DEPRESSURE:
        row(f"  min {minute} {p:.0f} bar {h2:.2f} kg/s {t:.0f} C", flash(DRAW, OIL_KG_S, h2, t, p), ref_in)
    print("  ... and the same at a fixed 395 C:")
    for minute, p, h2, t in DEPRESSURE:
        row(f"  min {minute} {p:.0f} bar {h2:.2f} kg/s", flash(DRAW, OIL_KG_S, h2, 395, p), ref_in)
    print("Hydrogen halved / doubled, into the bed at 395 C, 150 bar:")
    for h in (1.03, 4.12):
        row(f"  H2 {h} kg/s", flash(DRAW, OIL_KG_S, h, 395, 150), ref_in)
