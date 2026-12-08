"""Guo et al. 2022's hydrogen solubility law, evaluated (M92.1 step 1; FINDINGS §2b).

R. Guo et al., "Hydrogen solubility prediction for diesel molecules based on a
modified Henry equation", Petroleum Science 19 (2022) 363-374,
doi:10.1016/j.petsci.2021.10.020. Eqs. (1)-(2):

    P* = H x,   H = a + b x + c T      (P*, H in MPa; T in degC; x mole fraction)

the total pressure taken as P* (the paper's choice). The constants are its
supporting information, mmc1.xlsx
(https://ars.els-cdn.com/content/image/1-s2.0-S1995822621001151-mmc1.xlsx).

Prints, at 15 MPa: x for the heavy paraffins as the law gives it, x with the
temperature held at the compound's hottest point in Fig. 2 (the user's rule,
2026-12-08), the zero-pressure limit that shows the law breaking above about
310 degC, and the printed bulk-property correlation (eqs. 3-5) failing to
reproduce the per-compound fits.  Standard library only.  Run: python guo.py
"""

# name: (a, b, c, hottest measured degC in Fig. 2)
FITS = {
    "heptane": (219.54781776413401, 103.313612903562, -1.05392651780048, 99.85),
    "octane": (163.87580064965599, 164.946293397392, -0.68009379461921005, 100.0),
    "decane": (144.462090490853, 145.06479369157299, -0.43570265933329999, 150.05),
    "dodecane": (142.251145455206, 102.22397317127501, -0.44789261337660702, 137.75),
    "octadecane": (97.851554892479598, 85.4328148338669, -0.31686060714807701, 150.05),
    "eicosane": (117.55717829642199, 97.048355832363995, -0.37114383527897199, 150.05),
}

# Eqs. (3)-(5)'s k's, as the spreadsheet gives them (k1..k8 per row).
BULK_K = {
    "a": [-26.914567787815901, 1279.1897953613, -5.0621121588148004, 4.5862509096264903,
          1.7561675297841001E-2, -8.0275988670712799, -1.21110508489866E-2, -173.807402470044],
    "b": [0.13437598186380001, 1161.2568424399601, 1.73484708561529, 8.6964493851964306,
          -8.5011847493336998E-2, -36.546041431522902, 5.5032001477059299E-2, -24.6042562807738],
    "c": [-1.92732589867722E-2, 5.7856166375148401, 0.77157027575493298, -2.0794579764378301E-2,
          -1.6333659184213401E-4, -2.92893848905919E-2, 1.8465559874013501E-4, -13.626667755116401],
}
# Tb degC, SG, M (handbook values) for the bulk check.
BULK_PROPS = {"dodecane": (216.3, 0.753, 170.3), "octadecane": (316.3, 0.781, 254.5),
              "eicosane": (343.0, 0.792, 282.6)}


def solubility(a, b, c, t_c, p_mpa):
    """x from P = (a + c T) x + b x^2, the positive root."""
    lin = a + c * t_c
    return (-lin + (lin * lin + 4.0 * b * p_mpa) ** 0.5) / (2.0 * b)


def bulk(name, tb, sg, m):
    out = []
    for row, exps in (("a", (0.6, 0.6, 0.6)), ("b", (1.5, 1.5, 1.6)), ("c", (0.6, 0.6, 0.6))):
        k = BULK_K[row]
        out.append(k[0] * tb ** exps[0] + k[1] * sg ** exps[1] + k[2] * m ** exps[2]
                   + k[3] * tb * m + k[4] * tb * sg + k[5] * sg * m + k[6] * tb * m * sg + k[7])
    return out


if __name__ == "__main__":
    temps = (50, 65, 100, 150, 200, 300, 395)
    print("x at 15 MPa, the law as fitted:")
    for n, (a, b, c, top) in FITS.items():
        print(f"  {n:11s}", " ".join(f"{t}C:{solubility(a, b, c, t, 15.0):.3f}" for t in temps))
    print("x at 15 MPa and at 0.2 MPa, the temperature held at the hottest measured point:")
    for n, (a, b, c, top) in FITS.items():
        row = " ".join(f"{t}C:{solubility(a, b, c, min(t, top), 15.0):.3f}" for t in temps)
        low = solubility(a, b, c, min(395, top), 0.2)
        print(f"  {n:11s} (held above {top} C) {row} | 395C at 2 bar: {low:.4f}")
    print("zero-pressure limit -(a + cT)/b at 395 C (the law broken where positive):")
    for n, (a, b, c, top) in FITS.items():
        print(f"  {n:11s} {-(a + c * 395.0) / b:+.3f}   a + cT = 0 at {-a / c:.0f} C")
    print("the printed bulk correlation against the per-compound fits (a, b, c):")
    for n, props in BULK_PROPS.items():
        a, b, c, _ = FITS[n]
        print(f"  {n:11s} fit ({a:.1f}, {b:.1f}, {c:.4f})  printed ({', '.join(f'{v:.4g}' for v in bulk(n, *props))})")
