# Copyright 2026 Roy Woods
"""Generate the committed synthetic sample (NOT real market prices).

Correlated geometric Brownian motion, one regular session of 1-minute bars for
SPY and QQQ, fixed seed, with a volatility burst mid-session so the vol-spike
alert fires.  Run: python scripts/make_sample.py
"""
import csv, math, random
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "market_demo" / "data" / "sample_spy_qqq_1m.csv"
rng = random.Random(20261204)
start = 1796394600  # a 9:30 ET session open, epoch seconds (synthetic)
px = {"SPY": 600.0, "QQQ": 520.0}; rho = 0.9; sig = 0.12 / math.sqrt(252 * 390)
rows = []
for m in range(390):
    s = sig * (3.0 if 180 <= m < 230 else 1.0)
    z1 = rng.gauss(0, 1); z2 = rho * z1 + math.sqrt(1 - rho * rho) * rng.gauss(0, 1)
    drift = 0.00004 * math.sin(m / 45.0)
    for sym, z, beta in (("SPY", z1, 1.0), ("QQQ", z2, 1.25)):
        o = px[sym]; c = o * math.exp(beta * (drift + s * z))
        h = max(o, c) * (1 + abs(rng.gauss(0, s / 2))); l = min(o, c) * (1 - abs(rng.gauss(0, s / 2)))
        v = int(rng.uniform(0.6, 1.4) * (400_000 if sym == "SPY" else 250_000))
        rows.append([start + 60 * m, sym, f"{o:.4f}", f"{h:.4f}", f"{l:.4f}", f"{c:.4f}", v]); px[sym] = c
with OUT.open("w", newline="") as fh:
    w = csv.writer(fh); w.writerow(["timestamp", "symbol", "open", "high", "low", "close", "volume"]); w.writerows(rows)
print(f"wrote {len(rows)} rows to {OUT}")
