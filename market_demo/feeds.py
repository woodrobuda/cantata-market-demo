# Copyright 2026 Roy Woods
"""Market data feeds: offline CSV replay plus read-only live polling.

Live feeds call *market-data* endpoints only (GET, read-only).  There is no
brokerage, account or order endpoint anywhere in this module.
"""
from __future__ import annotations

import csv
import json
import math
import os
import time
import urllib.parse
import urllib.request
from datetime import datetime
from pathlib import Path
from typing import Callable, Iterator

from .symbols import validate_symbol, validate_symbols

DATA_DIR = Path(__file__).resolve().parent / "data"
NAMED_DATASETS = {"sample": DATA_DIR / "sample_spy_qqq_1m.csv",
                  "sample_1d": DATA_DIR / "sample_spy_qqq_1d.csv"}   # synthetic daily bars for the backtest
MAX_CSV_BYTES = 50 * 1024 * 1024
MAX_ROWS = 1_000_000
MAX_RESPONSE_BYTES = 2 * 1024 * 1024
ALLOWED_HOSTS = frozenset({"query1.finance.yahoo.com", "data.alpaca.markets"})
FIELDS = ("timestamp", "symbol", "open", "high", "low", "close", "volume")

Bar = dict
Fetch = Callable[[str, dict], bytes]


def _num(v, what: str) -> float:
    x = float(v)
    if not math.isfinite(x) or x < 0:
        raise ValueError(f"invalid {what}: {v!r}")
    return x


def make_bar(ts, o, h, l, c, v) -> Bar:
    bar = {"ts": int(ts), "open": _num(o, "open"), "high": _num(h, "high"),
           "low": _num(l, "low"), "close": _num(c, "close"), "volume": _num(v, "volume")}
    if bar["close"] <= 0:
        raise ValueError("close must be positive")
    return bar


# ---------------------------------------------------------------- replay
class ReplayFeed:
    """Plays an OHLCV CSV (columns: timestamp,symbol,open,high,low,close,volume;
    timestamp in epoch seconds) one timestamp group per tick."""

    def __init__(self, source: str | Path, symbols=("SPY", "QQQ")):
        self.symbols = validate_symbols(symbols)
        path = NAMED_DATASETS.get(str(source)) if str(source) in NAMED_DATASETS else Path(source)
        path = Path(path).resolve()
        if not path.is_file() or path.suffix.lower() != ".csv":
            raise ValueError("replay source must be a named dataset or an existing .csv file")
        if path.stat().st_size > MAX_CSV_BYTES:
            raise ValueError("replay CSV is too large")
        groups: dict[int, dict[str, Bar]] = {}
        with path.open(newline="", encoding="utf-8") as fh:
            reader = csv.DictReader(fh)
            if tuple(reader.fieldnames or ()) != FIELDS:
                raise ValueError(f"CSV header must be {','.join(FIELDS)}")
            for n, row in enumerate(reader):
                if n >= MAX_ROWS:
                    raise ValueError("replay CSV has too many rows")
                sym = validate_symbol(row["symbol"])
                if sym not in self.symbols:
                    continue
                bar = make_bar(row["timestamp"], row["open"], row["high"], row["low"], row["close"], row["volume"])
                groups.setdefault(bar["ts"], {})[sym] = bar
        self.ticks = [groups[t] for t in sorted(groups)]

    def __iter__(self) -> Iterator[dict[str, Bar]]:
        return iter(self.ticks)


# ---------------------------------------------------------------- live
def default_fetch(url: str, headers: dict) -> bytes:
    u = urllib.parse.urlsplit(url)
    if u.scheme != "https" or u.hostname not in ALLOWED_HOSTS:
        raise ValueError("refusing to fetch from a non-allowlisted URL")
    req = urllib.request.Request(url, headers=headers, method="GET")
    with urllib.request.urlopen(req, timeout=10) as resp:  # noqa: S310 (https + host allowlist)
        data = resp.read(MAX_RESPONSE_BYTES + 1)
    if len(data) > MAX_RESPONSE_BYTES:
        raise ValueError("response too large")
    return data


class _PollingFeed:
    def __init__(self, symbols=("SPY", "QQQ"), fetch: Fetch | None = None, clock=time.time):
        self.symbols = validate_symbols(symbols)
        self.fetch = fetch or default_fetch
        self.clock = clock
        self.last_ts: dict[str, int] = {}

    def _latest(self) -> dict[str, Bar]:  # pragma: no cover
        raise NotImplementedError

    def poll(self) -> dict[str, Bar]:
        """Return only bars newer than the last one seen for each symbol."""
        out = {}
        for sym, bar in self._latest().items():
            if bar["ts"] > self.last_ts.get(sym, -1):
                self.last_ts[sym] = bar["ts"]; out[sym] = bar
        return out


class YahooFeed(_PollingFeed):
    """Keyless 1-minute bars from Yahoo Finance's public chart endpoint (the
    one yfinance uses). Unofficial; Yahoo intends it for personal use only."""
    URL = "https://query1.finance.yahoo.com/v8/finance/chart/{sym}?interval=1m&range=1d"
    HEADERS = {"User-Agent": "Mozilla/5.0 (cantata-market-demo; personal use)", "Accept": "application/json"}

    def _latest(self):
        out = {}
        for sym in self.symbols:
            raw = json.loads(self.fetch(self.URL.format(sym=urllib.parse.quote(sym)), dict(self.HEADERS)))
            res = raw["chart"]["result"][0]
            if validate_symbol(res["meta"]["symbol"]) != sym:
                raise ValueError("feed returned a different symbol")
            q = res["indicators"]["quote"][0]
            now = self.clock()
            for i in range(len(res.get("timestamp") or []) - 1, -1, -1):
                ts = res["timestamp"][i]
                if q["close"][i] is None or ts + 60 > now:   # skip empty / still-forming bars
                    continue
                out[sym] = make_bar(ts, q["open"][i], q["high"][i], q["low"][i], q["close"][i], q["volume"][i] or 0)
                break
        return out


class AlpacaFeed(_PollingFeed):
    """Free Alpaca Basic plan, IEX feed, latest 1-minute bars (market-data API
    only). Keys come from ALPACA_API_KEY_ID / ALPACA_API_SECRET_KEY."""
    URL = "https://data.alpaca.markets/v2/stocks/bars/latest?symbols={syms}&feed=iex"

    def __init__(self, *a, env=None, **kw):
        super().__init__(*a, **kw)
        env = os.environ if env is None else env
        self._key = env.get("ALPACA_API_KEY_ID", ""); self._secret = env.get("ALPACA_API_SECRET_KEY", "")
        if not self._key or not self._secret:
            raise RuntimeError("set ALPACA_API_KEY_ID and ALPACA_API_SECRET_KEY to use --feed alpaca")

    def __repr__(self):  # never expose credentials
        return f"AlpacaFeed(symbols={self.symbols})"

    def _latest(self):
        url = self.URL.format(syms=urllib.parse.quote(",".join(self.symbols)))
        raw = json.loads(self.fetch(url, {"APCA-API-KEY-ID": self._key, "APCA-API-SECRET-KEY": self._secret,
                                          "Accept": "application/json"}))
        out = {}
        for sym, b in (raw.get("bars") or {}).items():
            sym = validate_symbol(sym)
            if sym in self.symbols:
                ts = int(datetime.fromisoformat(b["t"].replace("Z", "+00:00")).timestamp())
                out[sym] = make_bar(ts, b["o"], b["h"], b["l"], b["c"], b["v"])
        return out


# ---------------------------------------------------------------- history
DAILY_URL = ("https://query1.finance.yahoo.com/v8/finance/chart/{sym}"
             "?interval=1d&period1={p1}&period2={p2}&events=div%2Csplit")


def fetch_daily_history(symbols=("SPY", "QQQ"), years: int = 10, fetch: Fetch | None = None,
                        clock=time.time) -> list[list]:
    """Daily bars from Yahoo's public chart endpoint (the one yfinance uses),
    GET only.  Open/high/low/close are all scaled by adjclose/close so the
    series is total-return adjusted (dividends and splits) and internally
    consistent.  Returns CSV rows (timestamp,symbol,open,high,low,close,volume)
    for the dates on which every requested symbol has a bar.  Personal use only."""
    symbols = validate_symbols(symbols); fetch = fetch or default_fetch
    if isinstance(years, bool) or not isinstance(years, int) or not 1 <= years <= 30:
        raise ValueError("years must be an integer between 1 and 30")
    now = int(clock()); per_sym: dict[str, dict[int, Bar]] = {}
    for sym in symbols:
        url = DAILY_URL.format(sym=urllib.parse.quote(sym), p1=now - years * 366 * 86400, p2=now)
        res = json.loads(fetch(url, dict(YahooFeed.HEADERS)))["chart"]["result"][0]
        if validate_symbol(res["meta"]["symbol"]) != sym:
            raise ValueError("feed returned a different symbol")
        q = res["indicators"]["quote"][0]; adj = (res["indicators"].get("adjclose") or [{}])[0].get("adjclose")
        bars: dict[int, Bar] = {}
        for i, ts in enumerate(res.get("timestamp") or []):
            if None in (q["open"][i], q["high"][i], q["low"][i], q["close"][i]) or ts + 86400 > now:
                continue                                    # empty or still-forming bar
            f = (adj[i] / q["close"][i]) if adj and adj[i] else 1.0
            bars[int(ts)] = make_bar(ts, q["open"][i] * f, q["high"][i] * f, q["low"][i] * f, q["close"][i] * f, q["volume"][i] or 0)
        per_sym[sym] = bars
    # align on calendar day (UTC date of the session's timestamp)
    day = lambda t: t // 86400
    by_day = {sym: {day(t): v for t, v in b.items()} for sym, b in per_sym.items()}
    common = set.intersection(*[set(b) for b in by_day.values()])
    rows = []
    for d in sorted(common):
        for sym in symbols:
            b = by_day[sym][d]
            rows.append([b["ts"], sym, f"{b['open']:.4f}", f"{b['high']:.4f}", f"{b['low']:.4f}", f"{b['close']:.4f}", int(b["volume"])])
    if not rows:
        raise ValueError("no overlapping daily bars returned")
    return rows


FEEDS = {"yahoo": YahooFeed, "alpaca": AlpacaFeed}
