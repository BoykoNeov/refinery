"""Methane's solubility law for the M92.4e plant (docs/DESIGN.md §89.11).

The engine reads P* = H.x, H = a + b.x + c.T (MPa, degC), the form Guo et al.
2022 fit for hydrogen. This fits methane's constants to measurements printed in
the IUPAC Solubility Data Series 27/28, "Methane" (H. L. Clever, C. L. Young
eds., 1987), read at
  https://srdata.nist.gov/solubility/IUPAC/SDS-27-28/SDS-27-28-pages_202.pdf
  https://srdata.nist.gov/solubility/IUPAC/SDS-27-28/SDS-27-28-pages_370.pdf
P* is methane's own partial pressure, y.P, as the engine reads the law.
"""
import numpy as np

ATM = 0.101325
# Clever's evaluated mole fractions at 1 atm in n-hexadecane (table 6, p. 209).
C16_ATM = [(298.15, 5.80e-3), (323.15, 5.28e-3), (348.15, 4.92e-3), (373.15, 4.68e-3),
           (398.15, 4.52e-3), (423.15, 4.41e-3), (448.15, 4.34e-3), (473.15, 4.31e-3)]
# Glaser et al. 1985 (pp. 373-375), bubble points: T, P, x; the vapour is methane
# alone at these temperatures.
C16_HIGH = [(303.25, 2.184, .111), (323.27, 2.360, .111), (343.26, 2.522, .111),
            (363.23, 2.659, .111), (303.52, 4.205, .184), (323.12, 4.533, .184),
            (342.77, 4.805, .184), (356.33, 4.994, .184), (303.24, 6.94, .296),
            (322.78, 7.48, .296), (342.52, 7.94, .296), (352.47, 8.13, .296),
            (303.26, 8.65, .342), (322.76, 9.27, .342), (342.53, 9.80, .342),
            (357.38, 10.14, .342), (303.03, 16.18, .497), (322.77, 17.08, .497),
            (342.36, 17.79, .497)]
# Lin, Sebastian & Chao 1980 (p. 372): T, P, x, y. Hotter than the fit: checked.
C16_LIN = [(462.45, 2.029, .0801, .99544), (462.45, 3.112, .1187, .99658),
           (462.45, 5.046, .1824, .99722), (462.45, 10.13, .3207, .99718),
           (462.45, 15.19, .4326, .99636),
           (623.15, 5.07, .2032, .8865), (623.15, 10.10, .3716, .9132)]
# Chappelow & Prausnitz 1974, Henry's constants in n-eicosane [atm] (p. 245).
C20 = [(325, 170), (350, 184), (375, 196), (400, 205), (425, 210), (450, 214), (475, 216)]
# Fitted up to, and held above, 150 degC. Methane's coefficient rises with
# temperature to about 200 degC and then falls again, which a straight line cannot
# follow; the cold drum is where it decides how much methane the oil carries away.
HELD_C = 150.05

rows = [(T, x, ATM / x) for T, x in C16_ATM if T - 273.15 < HELD_C]
rows += [(T, x, P / x) for T, P, x in C16_HIGH]
T, x, H = np.array(rows).T
A = np.stack([np.ones_like(x), x, T - 273.15], axis=1)
# Relative residuals.
a, b, c = np.linalg.lstsq(A / H[:, None], np.ones_like(H), rcond=None)[0]
err = A @ [a, b, c] / H - 1
print(f"n-hexadecane: a_mpa = {a:.6f}  b_mpa = {b:.6f}  c_mpa_per_k = {c:.8f}")
print(f"  {len(H)} points, rms {100*np.sqrt(np.mean(err**2)):.1f} %, worst {100*abs(err).max():.1f} %")
for T_, P, x_, y in C16_LIN:
    h = a + b * x_ + c * HELD_C
    print(f"  {T_} K, {P} MPa, held at {HELD_C} C: {h:.2f} MPa, measured {y*P/x_:.2f}")

T, H = np.array([r for r in C20 if r[0] - 273.15 < 153], float).T
H = H * ATM
A = np.stack([np.ones_like(T), T - 273.15], axis=1)
a2, c2 = np.linalg.lstsq(A / H[:, None], np.ones_like(H), rcond=None)[0]
err = A @ [a2, c2] / H - 1
# b is hexadecane's: the only high-pressure eicosane data in the volume (Puri &
# Kohn 1970) is 15 % off Chappelow's at low pressure, "regarded with caution".
print(f"n-eicosane:   a_mpa = {a2:.6f}  b_mpa = {b:.6f}  c_mpa_per_k = {c2:.8f}")
print(f"  {len(H)} points at no dissolved gas, worst {100*abs(err).max():.1f} %")
