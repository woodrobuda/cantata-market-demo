# Copyright 2026 Roy Woods
"""Backtest of the demo's signals on daily SPY/QQQ bars.  ANALYSIS ONLY.

Nothing here talks to a broker or places, routes or schedules an order: a
"fill" is a line in a simulated ledger.

Timing (no look-ahead): bar *t* is pushed through the Cantata signal workspace;
the signal uses only data up to and including bar *t*'s CLOSE.  The resulting
target weights are filled at bar *t+1*'s OPEN (plus slippage and costs).  The
signal from the final bar is never executed.

Costs: per-share commission with a per-order minimum, adverse slippage on every
fill (buys fill above the open, sells below), a small regulatory sell fee, and
a borrow charge on short notional.  Whole shares only.  Cash earns nothing by
default (conservative against the always-invested baseline).
"""
from __future__ import annotations

import math
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Callable

from .feeds import ReplayFeed
from .runtime import StreamPipeline
from .glyphs import SignalSink

BACKTEST_WORKSPACE = Path(__file__).resolve().parent / "data" / "backtest_stream.wk"
STRATEGIES = ("ma", "pairs", "combo")
STRATEGY_LABELS = {"ma": "MA crossover + vol-adjusted size", "pairs": "SPY/QQQ pairs (z-score)",
                   "combo": "50/50 MA + pairs"}
PERIODS_PER_YEAR = 252

DISCLAIMER = ("Past performance does not predict future results. This backtest is a historical simulation "
              "for analysis only: it is not investment advice and it places no trades. Simulated results "
              "ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, "
              "the parameters and the cost assumptions chosen.")
SYNTHETIC_NOTE = ("DATA: SYNTHETIC SAMPLE. These are generated prices, not SPY or QQQ history, so the numbers "
                  "illustrate the method only and say nothing about how the signals would have done on the real funds.")
LOOKAHEAD_NOTE = ("TIMING: the signal is computed on a bar's close and filled at the NEXT bar's open. "
                  "The final bar's signal is never traded.")


@dataclass(frozen=True)
class CostModel:
    commission_per_share: float = 0.005   # USD per share
    min_commission: float = 1.00          # USD per order
    slippage_bps: float = 2.0             # adverse, on every fill (liquid ETFs: half-spread plus impact)
    sell_fee_bps: float = 0.2             # approx. regulatory fees on sells (configurable)
    borrow_bps_annual: float = 25.0       # on short notional, accrued per bar
    cash_rate_annual: float = 0.0         # interest on positive cash

    def __post_init__(self):
        for k, v in asdict(self).items():
            if not isinstance(v, (int, float)) or not math.isfinite(v) or v < 0:
                raise ValueError(f"cost {k} must be a non-negative number")
        if self.slippage_bps > 500:
            raise ValueError("slippage_bps is unreasonably large")

    def fill_price(self, open_px: float, signed_qty: int) -> float:
        s = self.slippage_bps / 1e4
        return open_px * (1 + s) if signed_qty > 0 else open_px * (1 - s)

    def fees(self, signed_qty: int, price: float) -> float:
        q = abs(signed_qty)
        f = max(self.min_commission, self.commission_per_share * q) if q else 0.0
        if signed_qty < 0:
            f += self.sell_fee_bps / 1e4 * price * q
        return f


@dataclass(frozen=True)
class BacktestConfig:
    capital: float = 100_000.0
    band: float = 0.05                 # skip rebalances smaller than this fraction of equity (exits always trade)
    costs: CostModel = CostModel()
    strategy: str = "combo"

    def __post_init__(self):
        if not (isinstance(self.capital, (int, float)) and math.isfinite(self.capital) and 1_000 <= self.capital <= 1e9):
            raise ValueError("capital must be between 1,000 and 1e9")
        if not 0 <= self.band < 1:
            raise ValueError("band must be in [0, 1)")
        if self.strategy not in STRATEGIES:
            raise ValueError(f"strategy must be one of {STRATEGIES}")


# ------------------------------------------------------------------ simulation
def simulate(ticks: list[dict], symbols: tuple[str, ...], weight_fn: Callable[[int, dict], dict | None],
             costs: CostModel = CostModel(), capital: float = 100_000.0, band: float = 0.05,
             hold: bool = False, initial_pending: dict | None = None,
             pending_signal_ts: int | None = None) -> dict:
    """Event loop over daily ticks (each ``{symbol: bar}``).

    ``weight_fn(i, bars)`` is called once per bar, after that bar's own fills,
    with the bar that just closed; it returns target weights that are filled at
    the next bar's open.  ``hold=True`` buys once and never rebalances.
    ``initial_pending`` is a signal computed on a prior (warm-up) bar's close;
    it is filled at the first tick's open, the same next-open rule as every other bar.
    """
    cash = float(capital)
    pos = {s: 0 for s in symbols}; avg = {s: 0.0 for s in symbols}
    rt_pnl = {s: 0.0 for s in symbols}; rt_entry = {s: 0 for s in symbols}
    trades: list[dict] = []; roundtrips: list[dict] = []; equity: list[dict] = []
    totals = {"notional": 0.0, "commission": 0.0, "slippage": 0.0, "sell_fees": 0.0, "borrow": 0.0, "interest": 0.0}
    pending: dict | None = None if initial_pending is None else dict(initial_pending)
    pending_ts = pending_signal_ts
    for i, bars in enumerate(ticks):
        ts = max(b["ts"] for b in bars.values())
        if pending is not None:                                    # fills at THIS bar's open, from LAST bar's signal
            opens = {s: bars[s]["open"] for s in symbols}
            eq_open = cash + sum(pos[s] * opens[s] for s in symbols)
            orders = []
            for s in symbols:
                target = int(pending.get(s, 0.0) * eq_open / opens[s])    # whole shares, toward zero
                delta = target - pos[s]
                if delta == 0 or (hold and pos[s] != 0):
                    continue
                if target != 0 and abs(delta) * opens[s] < band * eq_open:
                    continue
                orders.append((s, delta))
            orders.sort(key=lambda o: (o[1] > 0, o[0]))                 # sells first, so buys can use the cash
            for s, delta in orders:
                px = costs.fill_price(opens[s], delta)
                if delta > 0:                                           # never spend cash we do not have
                    afford = int((cash - costs.min_commission) // (px + costs.commission_per_share))
                    delta = min(delta, max(afford, 0))
                    if delta <= 0:
                        continue
                fee = costs.fees(delta, px)
                comm = max(costs.min_commission, costs.commission_per_share * abs(delta))
                cash -= delta * px + fee
                notional = abs(delta) * px
                totals["notional"] += notional; totals["commission"] += comm
                totals["sell_fees"] += fee - comm; totals["slippage"] += abs(px - opens[s]) * abs(delta)
                p = pos[s]; realised = 0.0
                if p == 0 or (p > 0) == (delta > 0):                    # open or add
                    new = p + delta
                    avg[s] = (avg[s] * abs(p) + px * abs(delta)) / abs(new)
                    if p == 0:
                        rt_entry[s] = ts; rt_pnl[s] = 0.0
                    pos[s] = new; rt_pnl[s] -= fee; row_pnl = -fee
                else:                                                   # reduce, close or flip
                    closed = min(abs(delta), abs(p)); sign = 1 if p > 0 else -1
                    realised = (px - avg[s]) * closed * sign
                    pos[s] = p + delta; row_pnl = realised - fee; rt_pnl[s] += row_pnl
                    remainder = abs(delta) - closed
                    if pos[s] == 0 or remainder > 0:
                        roundtrips.append({"symbol": s, "side": "long" if p > 0 else "short",
                                           "entry_ts": rt_entry[s], "exit_ts": ts, "pnl": rt_pnl[s]})
                        rt_pnl[s] = 0.0
                        if remainder > 0:
                            avg[s] = px; rt_entry[s] = ts
                trades.append({"ts": ts, "symbol": s, "side": "buy" if delta > 0 else "sell", "shares": abs(delta),
                               "price": px, "open": opens[s], "notional": notional, "costs": fee,
                               "pnl": row_pnl, "position_after": pos[s], "signal_ts": pending_ts if pending_ts is not None else (max(b["ts"] for b in ticks[i - 1].values()) if i else None)})
        # accruals, then mark to this bar's close
        short_val = sum(-pos[s] * bars[s]["close"] for s in symbols if pos[s] < 0)
        borrow = costs.borrow_bps_annual / 1e4 / PERIODS_PER_YEAR * short_val
        interest = costs.cash_rate_annual / PERIODS_PER_YEAR * cash if cash > 0 else 0.0
        cash += interest - borrow; totals["borrow"] += borrow; totals["interest"] += interest
        gross = sum(abs(pos[s]) * bars[s]["close"] for s in symbols)
        equity.append({"ts": ts, "equity": cash + sum(pos[s] * bars[s]["close"] for s in symbols), "gross": gross})
        pending = weight_fn(i, bars) or {}                          # computed from this close; used NEXT open
        pending_ts = ts
    return {"equity": equity, "trades": trades, "roundtrips": roundtrips, "totals": totals,
            "final_positions": dict(pos), "last_signal_unexecuted": pending}


# ------------------------------------------------------------------ statistics
def _stdev(xs: list[float]) -> float:
    n = len(xs)
    if n < 2:
        return 0.0
    m = sum(xs) / n
    return math.sqrt(sum((x - m) ** 2 for x in xs) / (n - 1))


def compute_stats(sim: dict) -> dict:
    eq = [e["equity"] for e in sim["equity"]]; ts = [e["ts"] for e in sim["equity"]]
    start = eq[0]; total = eq[-1] / start - 1
    years = max((ts[-1] - ts[0]) / 86400 / 365.25, 1e-9)
    ann = (eq[-1] / start) ** (1 / years) - 1 if eq[-1] > 0 else -1.0
    peak, mdd = eq[0], 0.0
    for v in eq:
        peak = max(peak, v); mdd = min(mdd, v / peak - 1)
    rets = [eq[i] / eq[i - 1] - 1 for i in range(1, len(eq))]
    sd = _stdev(rets)
    sharpe = (sum(rets) / len(rets)) / sd * math.sqrt(PERIODS_PER_YEAR) if sd > 0 else 0.0
    rts = sim["roundtrips"]; wins = sum(1 for r in rts if r["pnl"] > 0)
    avg_eq = sum(eq) / len(eq)
    return {
        "start_equity": start, "end_equity": eq[-1], "total_return": total, "annualized_return": ann,
        "max_drawdown": mdd, "sharpe": sharpe, "win_rate": (wins / len(rts)) if rts else None,
        "round_trips": len(rts), "trades": len(sim["trades"]),
        "turnover_total": sim["totals"]["notional"] / avg_eq,
        "turnover_annual": sim["totals"]["notional"] / avg_eq / years,
        "avg_exposure": sum(e["gross"] for e in sim["equity"]) / sum(eq),
        "time_in_market": sum(1 for e in sim["equity"] if e["gross"] > 0) / len(eq),
        "costs_total": sim["totals"]["commission"] + sim["totals"]["sell_fees"] + sim["totals"]["slippage"] + sim["totals"]["borrow"],
        "commission": sim["totals"]["commission"], "sell_fees": sim["totals"]["sell_fees"],
        "slippage": sim["totals"]["slippage"], "borrow": sim["totals"]["borrow"], "years": years,
        "bars": len(eq),
    }


# ------------------------------------------------------------------ driver
def load_daily_ticks(source, symbols=("SPY", "QQQ")) -> list[dict]:
    """Daily ticks that carry a bar for every symbol (validated by ReplayFeed)."""
    ticks = [t for t in ReplayFeed(source, symbols) if all(s in t for s in symbols)]
    if len(ticks) < 120:
        raise ValueError("need at least 120 daily bars covering both SPY and QQQ")
    stamps = [max(b["ts"] for b in t.values()) for t in ticks]
    gaps = sorted(b - a for a, b in zip(stamps, stamps[1:]))
    if gaps[len(gaps) // 2] < 18 * 3600:
        raise ValueError("the backtest needs DAILY bars (this data is intraday)")
    return ticks


def _signals(ticks: list[dict], workspace: Path = BACKTEST_WORKSPACE) -> list[dict]:
    """Run the saved Cantata workspace over every bar and return one signal per bar."""
    pipe = StreamPipeline(workspace)
    sinks = [g for g in pipe.glyphs.values() if isinstance(g, SignalSink)]
    if len(sinks) != 1:
        raise ValueError("backtest workspace needs exactly one mbtsink glyph")
    sig: list[dict] = []
    for bars in ticks:
        pipe.push(bars)
        sig.append(sinks[0].signals[-1] if sinks[0].signals else {})
    return sig


def run_backtest(ticks: list[dict], config: BacktestConfig = BacktestConfig(), data_label: str = "custom data",
                 synthetic: bool = False, workspace: Path = BACKTEST_WORKSPACE) -> dict:
    symbols = ("SPY", "QQQ")
    sigs = _signals(ticks, workspace)
    out: dict = {"config": {**asdict(config)}, "data_label": data_label, "synthetic": synthetic,
                 "disclaimer": DISCLAIMER, "lookahead_note": LOOKAHEAD_NOTE,
                 "synthetic_note": SYNTHETIC_NOTE if synthetic else None,
                 "default": config.strategy, "labels": dict(STRATEGY_LABELS),
                 "first_ts": max(b["ts"] for b in ticks[0].values()), "last_ts": max(b["ts"] for b in ticks[-1].values())}
    kw = dict(costs=config.costs, capital=config.capital, band=config.band)
    sims = {}
    for name in STRATEGIES:
        sims[name] = simulate(ticks, symbols, lambda i, _b, name=name: (sigs[i].get(name) if sigs[i] else None), **kw)
    base = {"bh": ("Buy & hold 50/50", {"SPY": 0.5, "QQQ": 0.5}),
            "spy": ("Buy & hold SPY", {"SPY": 1.0}), "qqq": ("Buy & hold QQQ", {"QQQ": 1.0})}
    for key, (_label, w) in base.items():
        sims[key] = simulate(ticks, symbols, lambda i, _b, w=w: w if i == 0 else None, hold=True, **kw)
    out["stats"] = {k: compute_stats(v) for k, v in sims.items()}
    out["baselines"] = {k: v[0] for k, v in base.items()}
    n = len(ticks)
    out["equity"] = [{"ts": sims["bh"]["equity"][i]["ts"], **{k: round(sims[k]["equity"][i]["equity"], 2) for k in sims},
                      "ma_gross": round(sims["ma"]["equity"][i]["gross"], 2)} for i in range(n)]
    out["trades"] = {k: sims[k]["trades"] for k in STRATEGIES}
    out["roundtrips"] = {k: sims[k]["roundtrips"] for k in STRATEGIES}
    out["signals_computed"] = sum(1 for s in sigs if s)
    return out


# ------------------------------------------------------------------ text report
def _pct(v): return "n/a" if v is None else f"{v * 100:+.2f}%"


def format_report(result: dict, strategy: str | None = None) -> str:
    strategy = strategy or result["default"]
    import datetime as _dt
    d = lambda t: _dt.datetime.fromtimestamp(t, _dt.timezone.utc).strftime("%Y-%m-%d")
    cols = [(strategy, result["labels"][strategy]), ("bh", "Buy & hold 50/50"), ("spy", "B&H SPY"), ("qqq", "B&H QQQ")]
    st = result["stats"]
    rows = [("Total return", lambda s: _pct(s["total_return"])), ("Annualized return", lambda s: _pct(s["annualized_return"])),
            ("Max drawdown", lambda s: _pct(s["max_drawdown"])), ("Sharpe (rf=0, daily)", lambda s: f"{s['sharpe']:.2f}"),
            ("Win rate (round trips)", lambda s: "n/a" if s["win_rate"] is None else f"{s['win_rate'] * 100:.1f}%"),
            ("Round trips", lambda s: str(s["round_trips"])), ("Trades (fills)", lambda s: str(s["trades"])),
            ("Turnover / yr (x equity)", lambda s: f"{s['turnover_annual']:.2f}x"),
            ("Avg exposure", lambda s: f"{s['avg_exposure'] * 100:.0f}%"),
            ("Time in market", lambda s: f"{s['time_in_market'] * 100:.0f}%"),
            ("Costs paid (USD)", lambda s: f"{s['costs_total']:,.0f}"),
            ("End equity (USD)", lambda s: f"{s['end_equity']:,.0f}")]
    w0 = max(len(r[0]) for r in rows) + 2
    lines = [f"Backtest {d(result['first_ts'])} to {d(result['last_ts'])}  ({st[strategy]['bars']} daily bars, {st[strategy]['years']:.1f} yrs)",
             f"Data: {result['data_label']}", "",
             result["synthetic_note"] or "", result["lookahead_note"], "",
             " " * w0 + "".join(f"{c[1][:30]:>32}" for c in cols)]
    for name, fn in rows:
        lines.append(f"{name:<{w0}}" + "".join(f"{fn(st[k]):>32}" for k, _ in cols))
    c = result["config"]["costs"]
    lines += ["", f"Costs: ${c['commission_per_share']}/share (min ${c['min_commission']}/order), {c['slippage_bps']} bp adverse slippage per fill, "
              f"{c['sell_fee_bps']} bp sell fees, {c['borrow_bps_annual']} bp/yr borrow on shorts, cash earns {c['cash_rate_annual']}%. Whole shares; "
              f"rebalances under {result['config']['band'] * 100:.0f}% of equity are skipped.",
              "Turnover = total traded notional (buys + sells) / average equity / years.",
              "Analysis only. This tool never places orders.", "", result["disclaimer"]]
    return "\n".join(l for i, l in enumerate(lines) if l or i == 0 or lines[i - 1] != "")
