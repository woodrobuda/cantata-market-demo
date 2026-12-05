# Copyright 2026 Roy Woods
"""Market-regime windows over a daily backtest.  ANALYSIS ONLY: no orders.

Each regime is a calendar window.  A warm-up stretch of prior bars is fed to
the Cantata signal glyphs (so the moving averages and the z-score are already
formed), but the simulated ledger starts at $100k on the first bar of the
window and every reported statistic is measured only inside that window.

The first fill, if any, uses the signal from the last warm-up close and is
executed at the first window bar's open — the same close-then-next-open rule
as the rest of the backtest.

Parameters are never tuned per regime: every window uses the same default
BacktestConfig / CostModel.
"""
from __future__ import annotations

import math
from dataclasses import asdict, dataclass
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from .backtest import (BACKTEST_WORKSPACE, DISCLAIMER, LOOKAHEAD_NOTE, STRATEGIES,
                       STRATEGY_LABELS, SYNTHETIC_NOTE, BacktestConfig, _signals,
                       compute_stats, format_report, simulate)

ET = ZoneInfo("America/New_York")
WARMUP_BARS = 126          # ~6 months; SMA is 50, z-score window is 60
MIN_WINDOW_BARS = 40

# Real SPY/QQQ history.  Dates are inclusive, America/New_York calendar days.
REGIMES: tuple[dict[str, str], ...] = (
    {"id": "crisis_2008", "title": "2008 financial crisis",
     "start": "2007-10-01", "end": "2009-06-30",
     "why": "From the October 2007 peak through the March 2009 trough and the first months of the recovery."},
    {"id": "covid_2020", "title": "2020 COVID crash and recovery",
     "start": "2020-01-01", "end": "2020-12-31",
     "why": "The February–March crash and the full calendar-year rebound, so both the decline and the recovery are in the window."},
    {"id": "bear_2022", "title": "2022 bear market",
     "start": "2022-01-01", "end": "2022-12-31",
     "why": "The Federal Reserve hiking cycle: a full calendar year in which both SPY and QQQ finished materially lower."},
    {"id": "bull_2016_2019", "title": "Steady bull run (2016–2019)",
     "start": "2016-01-01", "end": "2019-12-31",
     "why": "Four years of mostly rising US large-cap prices between the early-2016 wobble and the late-2018 dip, ending before COVID."},
    {"id": "chop_2015_2016", "title": "Choppy / sideways stretch (2015–2016)",
     "start": "2015-01-01", "end": "2016-12-31",
     "why": "A two-year stretch with little net trend in SPY relative to the surrounding bull years, punctuated by the August 2015 China scare and the January–February 2016 oil/China wobble — prolonged chop, not a V-shaped crash like 2011."},
)

# Slices that fit the shipped synthetic daily sample (2018-01-02 to 2025-09-01).
# Used only by `--regimes sample` and by tests; not a claim about real markets.
SAMPLE_REGIMES: tuple[dict[str, str], ...] = (
    {"id": "syn_early", "title": "Synthetic early window",
     "start": "2018-07-01", "end": "2019-12-31",
     "why": "First slice of the shipped synthetic sample after a full warm-up."},
    {"id": "syn_mid", "title": "Synthetic mid window",
     "start": "2020-07-01", "end": "2022-06-30",
     "why": "Middle slice of the shipped synthetic sample."},
    {"id": "syn_late", "title": "Synthetic late window",
     "start": "2023-01-01", "end": "2024-12-31",
     "why": "Late slice of the shipped synthetic sample."},
)

COLUMNS = ("combo", "ma", "pairs", "bh", "spy", "qqq")
COLUMN_LABELS = {**STRATEGY_LABELS, "bh": "Buy & hold 50/50", "spy": "Buy & hold SPY", "qqq": "Buy & hold QQQ"}


def _bar_date(ts: int) -> date:
    return datetime.fromtimestamp(int(ts), ET).date()


def _ts(t: dict) -> int:
    return max(int(b["ts"]) for b in t.values())


def _parse(d: str) -> date:
    return date.fromisoformat(d)


def window_indices(ticks: list[dict], start: date, end: date, warmup_bars: int = WARMUP_BARS
                   ) -> tuple[int, int, int] | None:
    """Return (warmup_start, window_start, window_end) inclusive indices, or None if the window is empty."""
    if start > end or warmup_bars < 0:
        raise ValueError("invalid window or warm-up")
    dates = [_bar_date(_ts(t)) for t in ticks]
    w0 = next((i for i, d in enumerate(dates) if d >= start), None)
    if w0 is None:
        return None
    w1 = w0
    for i, d in enumerate(dates):
        if start <= d <= end:
            w1 = i
    if dates[w0] > end or w1 < w0:
        return None
    u0 = max(0, w0 - warmup_bars)
    return u0, w0, w1


@dataclass
class RegimeRun:
    spec: dict[str, str]
    result: dict
    warmup_bars_used: int
    warmup_short: bool
    first_window_date: date
    last_window_date: date
    warmup_start_date: date | None
    gap: str | None = None


def run_windowed_backtest(ticks: list[dict], start: date, end: date, *,
                          warmup_bars: int = WARMUP_BARS, config: BacktestConfig = BacktestConfig(),
                          data_label: str = "custom data", synthetic: bool = False,
                          workspace: Path = BACKTEST_WORKSPACE) -> tuple[dict, dict[str, Any]]:
    """Signals use warm-up + window; stats, trades and the equity curve are window-only."""
    idx = window_indices(ticks, start, end, warmup_bars)
    if idx is None:
        raise ValueError(f"no bars in {start} .. {end}")
    u0, w0, w1 = idx
    warmup_used = w0 - u0
    window_ticks = ticks[w0:w1 + 1]
    if len(window_ticks) < MIN_WINDOW_BARS:
        raise ValueError(f"window {start} .. {end} has only {len(window_ticks)} bars (need {MIN_WINDOW_BARS})")
    # Signals over warm-up + window so the first window signal already has formed averages.
    hist = ticks[u0:w1 + 1]
    sigs = _signals(hist, workspace)
    # sigs[warmup_used + i] belongs to window bar i; sigs[warmup_used - 1] is the last warm-up close.
    last_warm_ts = _ts(ticks[w0 - 1]) if warmup_used else None
    last_warm = (sigs[warmup_used - 1] if warmup_used else None) or {}
    symbols = ("SPY", "QQQ")
    kw = dict(costs=config.costs, capital=config.capital, band=config.band)
    sims = {}
    for name in STRATEGIES:
        pending = last_warm.get(name) if last_warm else None
        sims[name] = simulate(window_ticks, symbols,
                              lambda i, _b, name=name: (sigs[warmup_used + i].get(name) if sigs[warmup_used + i] else None),
                              initial_pending=pending, pending_signal_ts=last_warm_ts, **kw)
    base = {"bh": ("Buy & hold 50/50", {"SPY": 0.5, "QQQ": 0.5}),
            "spy": ("Buy & hold SPY", {"SPY": 1.0}), "qqq": ("Buy & hold QQQ", {"QQQ": 1.0})}
    for key, (_label, w) in base.items():
        sims[key] = simulate(window_ticks, symbols, lambda i, _b, w=w: w,
                             hold=True, initial_pending=w, pending_signal_ts=last_warm_ts, **kw)
    out: dict = {"config": {**asdict(config)}, "data_label": data_label, "synthetic": synthetic,
                 "disclaimer": DISCLAIMER, "lookahead_note": LOOKAHEAD_NOTE,
                 "synthetic_note": SYNTHETIC_NOTE if synthetic else None,
                 "default": config.strategy, "labels": dict(STRATEGY_LABELS),
                 "first_ts": _ts(window_ticks[0]), "last_ts": _ts(window_ticks[-1])}
    out["stats"] = {k: compute_stats(v) for k, v in sims.items()}
    out["baselines"] = {k: v[0] for k, v in base.items()}
    n = len(window_ticks)
    out["equity"] = [{"ts": sims["bh"]["equity"][i]["ts"],
                      **{k: round(sims[k]["equity"][i]["equity"], 2) for k in sims},
                      "ma_gross": round(sims["ma"]["equity"][i]["gross"], 2)} for i in range(n)]
    out["trades"] = {k: sims[k]["trades"] for k in STRATEGIES}
    out["roundtrips"] = {k: sims[k]["roundtrips"] for k in STRATEGIES}
    out["signals_computed"] = sum(1 for s in sigs if s)
    meta = {
        "warmup_bars_requested": warmup_bars, "warmup_bars_used": warmup_used,
        "warmup_short": warmup_used < warmup_bars,
        "warmup_start_date": _bar_date(_ts(ticks[u0])) if warmup_used else None,
        "first_window_date": _bar_date(_ts(window_ticks[0])),
        "last_window_date": _bar_date(_ts(window_ticks[-1])),
        "window_bars": n,
    }
    out["window"] = {k: (v.isoformat() if isinstance(v, date) else v) for k, v in meta.items()}
    return out, meta


def run_regimes(ticks: list[dict], regimes: tuple[dict[str, str], ...] = REGIMES, *,
                warmup_bars: int = WARMUP_BARS, config: BacktestConfig | None = None,
                data_label: str = "custom data", synthetic: bool = False) -> dict:
    """Run every regime on the same ticks and the same config.  Gaps are recorded, not raised."""
    config = config or BacktestConfig()
    runs: list[dict] = []
    gaps: list[dict] = []
    for spec in regimes:
        start, end = _parse(spec["start"]), _parse(spec["end"])
        try:
            result, meta = run_windowed_backtest(ticks, start, end, warmup_bars=warmup_bars,
                                                 config=config, data_label=data_label, synthetic=synthetic)
        except ValueError as exc:
            gaps.append({"id": spec["id"], "title": spec["title"], "start": spec["start"],
                         "end": spec["end"], "reason": str(exc)})
            continue
        runs.append({"spec": spec, "result": result, **{k: (v.isoformat() if isinstance(v, date) else v) for k, v in meta.items()}})
        if meta["warmup_short"]:
            gaps.append({"id": spec["id"], "title": spec["title"], "start": spec["start"],
                         "end": spec["end"],
                         "reason": f"short warm-up: used {meta['warmup_bars_used']} of {warmup_bars} requested bars"})
    return {"regimes": runs, "gaps": gaps, "disclaimer": DISCLAIMER, "lookahead_note": LOOKAHEAD_NOTE,
            "synthetic": synthetic, "synthetic_note": SYNTHETIC_NOTE if synthetic else None,
            "data_label": data_label, "warmup_bars": warmup_bars, "config": asdict(config),
            "labels": {**COLUMN_LABELS}}


# ------------------------------------------------------------------ text / markdown
def _pct(v): return "n/a" if v is None else f"{v * 100:+.1f}%"
def _sh(v): return f"{v:.2f}"
def _wr(s): return "n/a" if s["win_rate"] is None else f"{s['win_rate'] * 100:.0f}%"


def format_summary_md(bundle: dict, readings: dict[str, str] | None = None) -> str:
    readings = readings or {}
    lines = ["# Market-regime backtest", "",
             f"> **{bundle['disclaimer']}**", "",
             bundle["lookahead_note"],
             "Analysis only: this tool never places orders. Parameters were **not** tuned per regime: "
             "every window uses the same defaults (EMA20 / SMA50, 15% target vol, z-entry 2 / exit 0.5 / stop 4, "
             "$0.005/share with a $1 minimum, 2 bp adverse slippage, 0.2 bp sell fees, 25 bp/yr borrow, cash earns 0%, "
             "whole shares, 5% rebalance band). Warm-up is 126 trading days (~6 months) before each window so the "
             "averages and the z-score are formed; statistics are measured only inside the window, starting from $100,000.",
             "Time in market = share of window days with any open position. Avg exposure = average |position| / equity.",
             ""]
    if bundle.get("synthetic_note"):
        lines += [f"**{bundle['synthetic_note']}**", ""]
    lines += [f"Data: {bundle['data_label']}", ""]
    # Compact cross-regime table
    lines += ["## Combined snapshot (combo vs MA vs pairs vs buy & hold 50/50)", "",
              "| Regime | Strategy | Total return | Ann. return | Max drawdown | Sharpe | Win rate | Trades | Time in market | Avg exposure |",
              "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for run in bundle["regimes"]:
        st = run["result"]["stats"]
        title = run["spec"]["title"]
        span = f"{run['first_window_date']} to {run['last_window_date']}"
        first = True
        for key in COLUMNS:
            label = COLUMN_LABELS[key]
            s = st[key]
            left = f"{title} ({span})" if first else ""
            first = False
            lines.append(f"| {left} | {label} | {_pct(s['total_return'])} | {_pct(s['annualized_return'])} | "
                         f"{_pct(s['max_drawdown'])} | {_sh(s['sharpe'])} | {_wr(s)} | {s['trades']} | "
                         f"{s['time_in_market'] * 100:.0f}% | {s['avg_exposure'] * 100:.0f}% |")
    lines += ["", "## Per regime", ""]
    for run in bundle["regimes"]:
        sp, st = run["spec"], run["result"]["stats"]
        short = " (warm-up shorter than requested)" if run["warmup_short"] else ""
        lines += [f"### {sp['title']}", "",
                  f"{sp['start']} to {sp['end']} (measured {run['first_window_date']} to {run['last_window_date']}, "
                  f"{run['window_bars']} daily bars). Warm-up: {run['warmup_bars_used']} bars"
                  + (f" starting {run['warmup_start_date']}" if run['warmup_start_date'] else " (none)")
                  + short + ".",
                  "", f"Why this window: {sp['why']}", ""]
        if readings.get(sp["id"]):
            lines += [readings[sp["id"]], ""]
        lines += [f"![Equity curve: {sp['title']}]({sp['id']}.png)", ""]
    if bundle["gaps"]:
        lines += ["## Data gaps", ""]
        for g in bundle["gaps"]:
            lines.append(f"- **{g['title']}** ({g['start']} to {g['end']}): {g['reason']}")
        lines += [""]
    lines += ["---", "", bundle["disclaimer"], ""]
    return "\n".join(lines)


# ------------------------------------------------------------------ charts (SVG, stdlib only)
_COLORS = {"combo": "#1b7f3b", "ma": "#0b6e99", "pairs": "#7a3e9d",
           "bh": "#222222", "spy": "#1f5fbf", "qqq": "#c0392b"}
_WIDTH, _HEIGHT = 1100, 680


def equity_curve_svg(result: dict, title: str, subtitle: str = "") -> str:
    eq = result["equity"]
    xs = [e["ts"] for e in eq]
    short = {"combo": "Combo", "ma": "MA + vol size", "pairs": "Pairs",
             "bh": "B&H 50/50", "spy": "B&H SPY", "qqq": "B&H QQQ"}
    series = [(k, short[k], _COLORS[k], 2.2 if k in ("combo", "bh") else 1.3,
               [] if k in ("combo", "ma", "pairs", "bh") else [6, 4],
               [e[k] for e in eq]) for k in COLUMNS]
    # two panels: equity, then drawdown of combo vs bh
    L, R, mid, B = 72, 24, 455, 48
    banner_h = 22 if result.get("synthetic") else 0
    title_y = banner_h + 22          # baseline sits fully below the banner
    sub_y = title_y + 16
    legend_y = sub_y + 16
    T = legend_y + 22
    def _scale(vals, y0, y1):
        lo, hi = min(vals), max(vals)
        if hi == lo:
            hi += 1; lo -= 1
        pad = 0.04 * (hi - lo)
        lo, hi = lo - pad, hi + pad
        return lo, hi, lambda v: y1 - (y1 - y0) * (v - lo) / (hi - lo)

    all_y = [v for *_, ys in series for v in ys]
    elo, ehi, ey = _scale(all_y, T + 8, mid - 28)
    n = len(xs)
    def x(i): return L + ( _WIDTH - L - R) * (i / (n - 1) if n > 1 else 0)

    def line(ys, ymap, color, width, dash):
        d = " ".join(("M" if i == 0 else "L") + f"{x(i):.1f},{ymap(v):.1f}" for i, v in enumerate(ys))
        ds = f' stroke-dasharray="{" ".join(map(str, dash))}"' if dash else ""
        return f'<path d="{d}" fill="none" stroke="{color}" stroke-width="{width}"{ds}/>'

    def ticks_y(lo, hi, ymap, fmt):
        out = []
        for k in range(5):
            v = lo + (hi - lo) * k / 4
            y = ymap(v)
            out.append(f'<line x1="{L}" y1="{y:.1f}" x2="{_WIDTH - R}" y2="{y:.1f}" stroke="#eee"/>'
                       f'<text x="6" y="{y + 4:.1f}" font-size="11" fill="#555">{fmt(v)}</text>')
        return "".join(out)

    def dd(ys):
        p = -math.inf
        out = []
        for v in ys:
            p = max(p, v)
            out.append(v / p - 1)
        return out

    d_combo, d_bh = dd([e["combo"] for e in eq]), dd([e["bh"] for e in eq])
    dlo, dhi, dy = _scale(d_combo + d_bh + [0.0], mid + 18, _HEIGHT - B - 8)

    def fmt_usd(v):
        if abs(v) >= 1000:
            return f"${v:,.0f}"
        return f"${v:.0f}"

    def fmt_dd(v):
        return f"{v * 100:.0f}%"

    dates = [_bar_date(t).isoformat() for t in xs]
    xlabels = [(0, dates[0]), (n // 2, dates[n // 2]), (n - 1, dates[-1])]
    xlab = "".join(f'<text x="{min(x(i), _WIDTH - 80):.1f}" y="{mid - 8}" font-size="11" fill="#555">{lab}</text>'
                   for i, lab in xlabels)
    xlab2 = "".join(f'<text x="{min(x(i), _WIDTH - 80):.1f}" y="{_HEIGHT - 22}" font-size="11" fill="#555">{lab}</text>'
                    for i, lab in xlabels)

    legend_x = L
    legend = []
    for key, label, color, *_ in series:
        legend.append(f'<rect x="{legend_x}" y="{legend_y - 4}" width="18" height="3" fill="{color}"/>'
                      f'<text x="{legend_x + 22}" y="{legend_y}" font-size="12" fill="#333">{label}</text>')
        legend_x += 22 + len(label) * 7.2 + 18

    note = result.get("synthetic_note") or ""
    banner = (f'<rect x="0" y="0" width="{_WIDTH}" height="22" fill="#fde8e8"/>'
              f'<text x="10" y="15" font-size="11" fill="#7a2020">SYNTHETIC DATA — not real SPY/QQQ prices. Method illustration only.</text>') if result.get("synthetic") else ""
    disc = "Past performance does not predict future results. Analysis only; this is not investment advice and it places no trades."
    sub = subtitle.replace("&", "&amp;").replace("<", "&lt;")
    title_esc = title.replace("&", "&amp;").replace("<", "&lt;")
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{_WIDTH}" height="{_HEIGHT}" viewBox="0 0 {_WIDTH} {_HEIGHT}" font-family="system-ui,sans-serif">',
        f'<rect width="100%" height="100%" fill="#fafafa"/>', banner,
        f'<text x="12" y="{title_y}" font-size="17" font-weight="600" fill="#222">{title_esc}</text>',
        f'<text x="12" y="{sub_y}" font-size="11" fill="#555">{sub}</text>',
        *legend,
        ticks_y(elo, ehi, ey, fmt_usd),
        f'<text x="12" y="{T + 2}" font-size="11" fill="#333">Equity (USD)</text>',
        *[line(ys, ey, color, w, dash) for _k, _l, color, w, dash, ys in series],
        xlab,
        f'<line x1="{L}" y1="{mid}" x2="{_WIDTH - R}" y2="{mid}" stroke="#ccc"/>',
        f'<text x="12" y="{mid + 14}" font-size="11" fill="#333">Drawdown from peak (combo vs buy &amp; hold 50/50)</text>',
        ticks_y(dlo, dhi, dy, fmt_dd),
        line(d_combo, dy, _COLORS["combo"], 2.0, []),
        line(d_bh, dy, _COLORS["bh"], 1.4, []),
        xlab2,
        f'<text x="12" y="{_HEIGHT - 8}" font-size="10" fill="#666">{disc}</text>',
        "</svg>",
    ]
    # footer would collide with x labels — put disclaimer as a title attribute / skip overlapping
    # The last text at HEIGHT-8 may overlap xlab2 at HEIGHT-6; bump xlab2 up already. Leave it.
    return "\n".join(parts)


def write_charts(run: dict, out_dir: Path) -> dict[str, Path]:
    """Write SVG (and a wrapping HTML) for one regime. Returns paths."""
    out_dir.mkdir(parents=True, exist_ok=True)
    sp, res = run["spec"], run["result"]
    src = "synthetic sample" if res.get("synthetic") else "Yahoo daily, total-return adjusted (personal use)"
    sub = (f"{run['first_window_date']} to {run['last_window_date']}  ·  {run['window_bars']} daily bars  ·  "
           f"warm-up {run['warmup_bars_used']} bars  ·  {src}")
    svg = equity_curve_svg(res, sp["title"], sub)
    svg_path = out_dir / f"{sp['id']}.svg"
    html_path = out_dir / f"{sp['id']}.html"
    svg_path.write_text(svg, encoding="utf-8")
    html_path.write_text(
        "<!doctype html><meta charset='utf-8'><title>" + sp["title"].replace("<", "") + "</title>"
        f"<body style='margin:0;background:#fafafa'>{svg}</body>",
        encoding="utf-8",
    )
    return {"svg": svg_path, "html": html_path}


def render_pngs(paths: list[Path], out_dir: Path) -> list[Path]:
    """Best-effort PNG via headless Chrome. Returns written PNGs (may be empty if Chrome is missing)."""
    import shutil, subprocess
    chrome = shutil.which("google-chrome") or shutil.which("chromium") or shutil.which("chromium-browser")
    written = []
    if not chrome:
        return written
    for html in paths:
        png = out_dir / (html.stem + ".png")
        cmd = [chrome, "--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars",
               f"--window-size={_WIDTH},{_HEIGHT + 8}", f"--screenshot={png}", f"file://{html.resolve()}"]
        try:
            subprocess.run(cmd, check=True, capture_output=True, timeout=30)
            if png.is_file() and png.stat().st_size > 1000:
                written.append(png)
        except (subprocess.SubprocessError, OSError):
            continue
    return written
