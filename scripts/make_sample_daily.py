# Copyright 2026 Roy Woods
"""Generate the committed SYNTHETIC daily sample used by the backtest (NOT real prices).

Regime-switching (bull / bear / chop, sticky Markov chain) correlated geometric
Brownian motion for SPY and QQQ, ~8 years of weekday bars, with overnight gaps
(so next-open execution matters) and a mean-reverting SPY/QQQ log-ratio (an
Ornstein-Uhlenbeck term, so the pairs idea has something to find BY
CONSTRUCTION; that is not evidence of a real edge).  Fixed seed, stdlib only.
Run: python scripts/make_sample_daily.py
"""
import csv, math, random
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "market_demo" / "data" / "sample_spy_qqq_1d.csv"
SEED = 8   # first seed whose buy-and-hold shape looks market-like (SPY +60..130%, max DD -20..-40%, QQQ > SPY);
           # chosen on the baseline only, before looking at any strategy result
rng = random.Random(SEED)
N = 2000
REGIMES = {"bull": (0.14, 0.11), "bear": (-0.25, 0.28), "chop": (0.03, 0.16)}
STAY = {"bull": 0.992, "bear": 0.975, "chop": 0.985}
NEXT = {"bull": [("chop", 0.8), ("bear", 0.2)], "bear": [("chop", 0.7), ("bull", 0.3)], "chop": [("bull", 0.65), ("bear", 0.35)]}
rho, beta_q, kappa, ou_sig = 0.9, 1.2, 0.04, 0.0035

def pick(opts):
    r, acc = rng.random(), 0.0
    for name, p in opts:
        acc += p
        if r <= acc:
            return name
    return opts[-1][0]

days, d = [], date(2018, 1, 2)
while len(days) < N:
    if d.weekday() < 5:
        days.append(d)
    d += timedelta(days=1)
px = {"SPY": 270.0, "QQQ": 155.0}; regime = "bull"; ou = 0.0; rows = []
for day in days:
    if rng.random() > STAY[regime]:
        regime = pick(NEXT[regime])
    mu, vol = REGIMES[regime]
    sd = vol / math.sqrt(252); m = mu / 252
    z1 = rng.gauss(0, 1); z2 = rho * z1 + math.sqrt(1 - rho * rho) * rng.gauss(0, 1)
    d_ou = -kappa * ou + ou_sig * rng.gauss(0, 1); ou += d_ou   # log(QQQ/SPY) follows an OU process
    ts = int(datetime(day.year, day.month, day.day, 14, 30, tzinfo=timezone.utc).timestamp())
    for sym, z, beta, ou_leg in (("SPY", z1, 1.0, -0.5 * d_ou), ("QQQ", z2, beta_q, 0.5 * d_ou)):
        prev = px[sym]
        o = prev * math.exp(rng.gauss(0, 0.35 * sd))            # overnight gap
        c = o * math.exp(beta * (m - 0.5 * sd * sd) + beta * sd * z * 0.9 + ou_leg)
        px[sym] = c
        h = max(o, c) * (1 + abs(rng.gauss(0, sd / 3))); l = min(o, c) * (1 - abs(rng.gauss(0, sd / 3)))
        v = int(rng.uniform(0.7, 1.3) * (70_000_000 if sym == "SPY" else 40_000_000))
        rows.append([ts, sym, f"{o:.4f}", f"{h:.4f}", f"{l:.4f}", f"{c:.4f}", v])
with OUT.open("w", newline="") as fh:
    w = csv.writer(fh); w.writerow(["timestamp", "symbol", "open", "high", "low", "close", "volume"]); w.writerows(rows)
print(f"wrote {len(rows)} rows ({N} days x 2 symbols) to {OUT}")
