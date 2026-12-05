# Copyright 2026 Roy Woods
"""Stateful analysis glyphs for the market demo.

Each glyph instance keeps its own bounded state and implements
``step(inputs) -> outputs`` where inputs/outputs are dicts keyed by port name.
Bars arrive as ``{symbol: {"ts", "open", "high", "low", "close", "volume"}}``;
only symbols with a new bar on this tick are present.

Analysis and alerts only: nothing here places, routes or simulates orders.
"""
from __future__ import annotations

import math
from collections import deque
from typing import Any

from .symbols import validate_symbol

MAX_WINDOW = 5000          # hard cap for any rolling window
MINUTES_PER_YEAR = 252 * 390  # default annualisation for 1-minute bars


def _int_param(params: dict, key: str, default: int, lo: int = 1, hi: int = MAX_WINDOW) -> int:
    v = params.get(key, default)
    if isinstance(v, bool) or not isinstance(v, (int, float)) or int(v) != v:
        raise ValueError(f"-{key} must be an integer")
    v = int(v)
    if not lo <= v <= hi:
        raise ValueError(f"-{key} must be between {lo} and {hi}")
    return v


def _float_param(params: dict, key: str, default: float, lo: float = 0.0, hi: float = 1e9) -> float:
    v = params.get(key, default)
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        raise ValueError(f"-{key} must be a number")
    v = float(v)
    if not lo <= v <= hi:
        raise ValueError(f"-{key} must be between {lo} and {hi}")
    return v


def _closes(bars: dict | None) -> dict[str, float]:
    out = {}
    for sym, bar in (bars or {}).items():
        c = float(bar["close"])
        if not math.isfinite(c) or c <= 0:
            raise ValueError(f"invalid close for {sym}")
        out[validate_symbol(sym)] = c
    return out


class Glyph:
    inputs: tuple[str, ...] = ("i",)
    outputs: tuple[str, ...] = ("o",)

    def __init__(self, params: dict[str, Any] | None = None):
        self.params = dict(params or {})

    def step(self, inputs: dict[str, Any]) -> dict[str, Any]:  # pragma: no cover
        raise NotImplementedError


class SMA(Glyph):
    """Rolling simple moving average of close, per symbol (``-n``)."""
    def __init__(self, params=None):
        super().__init__(params)
        self.n = _int_param(self.params, "n", 20)
        self.buf: dict[str, deque] = {}
        self.last: dict[str, float | None] = {}

    def step(self, inputs):
        for sym, c in _closes(inputs.get("i")).items():
            b = self.buf.setdefault(sym, deque(maxlen=self.n))
            b.append(c)
            self.last[sym] = sum(b) / self.n if len(b) == self.n else None
        return {"o": dict(self.last)}


class EMA(Glyph):
    """Exponential moving average of close, alpha = 2/(n+1), seeded with first close."""
    def __init__(self, params=None):
        super().__init__(params)
        self.n = _int_param(self.params, "n", 50)
        self.alpha = 2.0 / (self.n + 1)
        self.last: dict[str, float] = {}

    def step(self, inputs):
        for sym, c in _closes(inputs.get("i")).items():
            prev = self.last.get(sym)
            self.last[sym] = c if prev is None else prev + self.alpha * (c - prev)
        return {"o": dict(self.last)}


class LogReturn(Glyph):
    """Bar-to-bar log return ln(c_t / c_{t-1}); only symbols with a new bar are emitted."""
    def __init__(self, params=None):
        super().__init__(params)
        self.prev: dict[str, float] = {}

    def step(self, inputs):
        out: dict[str, float] = {}
        for sym, c in _closes(inputs.get("i")).items():
            p = self.prev.get(sym)
            if p is not None:
                out[sym] = math.log(c / p)
            self.prev[sym] = c
        return {"o": out}


def _stdev(xs) -> float:
    n = len(xs)
    m = sum(xs) / n
    return math.sqrt(sum((x - m) ** 2 for x in xs) / (n - 1))


class RollingVol(Glyph):
    """Annualised rolling volatility: sample stdev of the last ``-window`` log
    returns times sqrt(``-ppy`` periods per year)."""
    def __init__(self, params=None):
        super().__init__(params)
        self.window = _int_param(self.params, "window", 30, lo=2)
        self.ppy = _float_param(self.params, "ppy", MINUTES_PER_YEAR, lo=1.0)
        self.buf: dict[str, deque] = {}
        self.last: dict[str, float | None] = {}

    def step(self, inputs):
        for sym, r in (inputs.get("i") or {}).items():
            b = self.buf.setdefault(validate_symbol(sym), deque(maxlen=self.window))
            b.append(float(r))
            self.last[sym] = _stdev(b) * math.sqrt(self.ppy) if len(b) == self.window else None
        return {"o": dict(self.last)}


class RollingCorr(Glyph):
    """Rolling Pearson correlation of log returns of ``-a`` and ``-b`` over
    ``-window`` ticks where both symbols produced a return."""
    def __init__(self, params=None):
        super().__init__(params)
        self.window = _int_param(self.params, "window", 30, lo=3)
        self.a = validate_symbol(self.params.get("a", "SPY"))
        self.b = validate_symbol(self.params.get("b", "QQQ"))
        if self.a == self.b:
            raise ValueError("-a and -b must differ")
        self.xa: deque = deque(maxlen=self.window)
        self.xb: deque = deque(maxlen=self.window)
        self.last: float | None = None

    def step(self, inputs):
        r = inputs.get("i") or {}
        if self.a in r and self.b in r:
            self.xa.append(float(r[self.a])); self.xb.append(float(r[self.b]))
            if len(self.xa) == self.window:
                ma = sum(self.xa) / self.window; mb = sum(self.xb) / self.window
                cov = sum((x - ma) * (y - mb) for x, y in zip(self.xa, self.xb))
                va = sum((x - ma) ** 2 for x in self.xa); vb = sum((y - mb) ** 2 for y in self.xb)
                self.last = cov / math.sqrt(va * vb) if va > 0 and vb > 0 else None
        return {"o": self.last}


class Alerts(Glyph):
    """Emit informational alerts only (never orders):

    * ``ma_cross_up`` / ``ma_cross_down`` when fast MA crosses slow MA;
    * ``vol_spike`` when annualised vol first rises above ``-volthresh``.
    """
    inputs = ("bars", "fast", "slow", "vol")

    def __init__(self, params=None):
        super().__init__(params)
        self.volthresh = _float_param(self.params, "volthresh", 0.25, lo=0.0, hi=100.0)
        self.prev_diff: dict[str, float] = {}
        self.vol_high: dict[str, bool] = {}

    def step(self, inputs):
        alerts = []
        bars = inputs.get("bars") or {}
        fast = inputs.get("fast") or {}; slow = inputs.get("slow") or {}; vol = inputs.get("vol") or {}
        for sym in sorted(bars):
            ts = int(bars[sym]["ts"])
            f, s = fast.get(sym), slow.get(sym)
            if f is not None and s is not None:
                d = f - s; p = self.prev_diff.get(sym)
                if p is not None and p <= 0 < d:
                    alerts.append({"ts": ts, "symbol": sym, "kind": "ma_cross_up", "detail": f"fast {f:.2f} > slow {s:.2f}"})
                elif p is not None and p >= 0 > d:
                    alerts.append({"ts": ts, "symbol": sym, "kind": "ma_cross_down", "detail": f"fast {f:.2f} < slow {s:.2f}"})
                self.prev_diff[sym] = d
            v = vol.get(sym)
            if v is not None:
                high = v > self.volthresh
                if high and not self.vol_high.get(sym, False):
                    alerts.append({"ts": ts, "symbol": sym, "kind": "vol_spike", "detail": f"ann. vol {v:.1%} > {self.volthresh:.0%}"})
                self.vol_high[sym] = high
        return {"o": alerts}


class ChartSink(Glyph):
    """Collect series for the chart view into bounded buffers (``-maxlen``)."""
    inputs = ("bars", "fast", "slow", "vol", "corr", "alerts")
    outputs = ()

    def __init__(self, params=None):
        super().__init__(params)
        self.maxlen = _int_param(self.params, "maxlen", 500, lo=10, hi=MAX_WINDOW)
        self.points: deque = deque(maxlen=self.maxlen)
        self.alerts: deque = deque(maxlen=200)

    def step(self, inputs):
        bars = inputs.get("bars") or {}
        if bars:
            ts = max(int(b["ts"]) for b in bars.values())
            self.points.append({
                "ts": ts,
                "close": {s: float(b["close"]) for s, b in bars.items()},
                "fast": dict(inputs.get("fast") or {}),
                "slow": dict(inputs.get("slow") or {}),
                "vol": dict(inputs.get("vol") or {}),
                "corr": inputs.get("corr"),
            })
        self.alerts.extend(inputs.get("alerts") or [])
        return {}

    def snapshot(self) -> dict:
        return {"points": list(self.points), "alerts": list(self.alerts)}


class Spread(Glyph):
    """Rolling z-score of ln(a_close / b_close) over ``-window`` bars (default
    SPY vs QQQ).  Uses the current bar's close, so it is known at bar close."""
    def __init__(self, params=None):
        super().__init__(params)
        self.window = _int_param(self.params, "window", 60, lo=5)
        self.a = validate_symbol(self.params.get("a", "SPY"))
        self.b = validate_symbol(self.params.get("b", "QQQ"))
        if self.a == self.b:
            raise ValueError("-a and -b must differ")
        self.buf: deque = deque(maxlen=self.window)
        self.last: float | None = None

    def step(self, inputs):
        c = _closes(inputs.get("i"))
        if self.a in c and self.b in c:
            self.buf.append(math.log(c[self.a] / c[self.b]))
            if len(self.buf) == self.window:
                sd = _stdev(self.buf)
                self.last = (self.buf[-1] - sum(self.buf) / self.window) / sd if sd > 0 else None
        return {"o": self.last}


class Strategy(Glyph):
    """Backtest signal glyph: target portfolio weights (fractions of equity)
    computed from information known at the CLOSE of the current bar.  It never
    sees a later bar; the backtest engine executes the weights at the NEXT
    bar's open.  Analysis only: the weights are inputs to a simulation, not orders.

    Emits ``{"ts", "ma", "pairs", "combo"}`` where each of the three is a
    ``{symbol: weight}`` dict:

    * ``ma``: per symbol, long when the fast average is above the slow one,
      else flat; size = ``min(-cap, -tvol / realised vol)`` (volatility-adjusted,
      never levered above ``-cap``), split evenly across symbols.
    * ``pairs``: SPY/QQQ mean-reversion on the spread z-score ``z``: enter when
      ``|z| > -entry`` (long the cheap leg, short the rich one, +/- ``-pw`` each),
      exit when the spread has reverted to within ``-exit`` of its mean, stop out (flat until ``|z| < -entry``) when
      ``|z| > -stop``.
    * ``combo``: half the capital to each sleeve.
    """
    inputs = ("bars", "fast", "slow", "vol", "z")

    def __init__(self, params=None):
        super().__init__(params)
        self.tvol = _float_param(self.params, "tvol", 0.15, lo=0.01, hi=5.0)
        self.cap = _float_param(self.params, "cap", 1.0, lo=0.01, hi=1.0)
        self.entry = _float_param(self.params, "entry", 2.0, lo=0.1, hi=10.0)
        self.exit = _float_param(self.params, "exit", 0.5, lo=0.0, hi=10.0)
        self.stop = _float_param(self.params, "stop", 4.0, lo=0.2, hi=20.0)
        self.pw = _float_param(self.params, "pw", 0.5, lo=0.0, hi=1.0)
        if not self.exit < self.entry < self.stop:
            raise ValueError("need -exit < -entry < -stop")
        self.pair_state = 0          # +1 long SPY / short QQQ, -1 the reverse, 0 flat
        self.locked = False

    def _pairs(self, z, syms) -> dict[str, float]:
        if z is None or "SPY" not in syms or "QQQ" not in syms:
            return {}
        if abs(z) > self.stop:
            self.pair_state = 0; self.locked = True
        elif self.locked and abs(z) < self.entry:
            self.locked = False
        if not self.locked:
            if self.pair_state == 0:
                if z < -self.entry: self.pair_state = 1
                elif z > self.entry: self.pair_state = -1
            elif (self.pair_state == 1 and z > -self.exit) or (self.pair_state == -1 and z < self.exit):
                self.pair_state = 0
        return {"SPY": self.pair_state * self.pw, "QQQ": -self.pair_state * self.pw}

    def step(self, inputs):
        bars = inputs.get("bars") or {}
        if not bars:
            return {"o": None}
        ts = max(int(b["ts"]) for b in bars.values())
        syms = sorted(bars)
        fast = inputs.get("fast") or {}; slow = inputs.get("slow") or {}; vol = inputs.get("vol") or {}
        ma: dict[str, float] = {}
        for sym in syms:
            f, sl, v = fast.get(sym), slow.get(sym), vol.get(sym)
            ma[sym] = 0.0
            if f is not None and sl is not None and v is not None and f > sl:
                ma[sym] = min(self.cap, self.tvol / v if v > 0 else self.cap) / len(syms)
        pairs = self._pairs(inputs.get("z"), syms)
        combo = {s: 0.5 * ma.get(s, 0.0) + 0.5 * pairs.get(s, 0.0) for s in syms}
        return {"o": {"ts": ts, "ma": ma, "pairs": {s: pairs.get(s, 0.0) for s in syms}, "combo": combo}}


class SignalSink(Glyph):
    """Collect the strategy signal per bar for the backtest engine (``-maxlen``)."""
    outputs = ()

    def __init__(self, params=None):
        super().__init__(params)
        self.maxlen = _int_param(self.params, "maxlen", 5000, lo=10, hi=MAX_WINDOW)
        self.signals: deque = deque(maxlen=self.maxlen)

    def step(self, inputs):
        sig = inputs.get("i")
        if sig:
            self.signals.append(sig)
        return {}


class Source(Glyph):
    """Placeholder bound by the runner to a replay or live feed; emits one tick."""
    inputs = ()

    def __init__(self, params=None, feed=None):
        super().__init__(params)
        self.feed = feed
        self.current: dict | None = None

    def step(self, inputs):
        if self.current is None:
            raise RuntimeError("source has no tick loaded")
        return {"o": self.current}


GLYPHS: dict[str, type[Glyph]] = {
    "msource": Source, "msma": SMA, "mema": EMA, "mlogret": LogReturn,
    "mvol": RollingVol, "mcorr": RollingCorr, "malert": Alerts, "mchart": ChartSink,
    "mspread": Spread, "mstrat": Strategy, "mbtsink": SignalSink,
}
