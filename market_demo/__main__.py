# Copyright 2026 Roy Woods
"""CLI: python -m market_demo --replay sample | --live [--feed yahoo|alpaca] | --backtest sample|yfinance|FILE.csv"""
from __future__ import annotations

import argparse
import signal
import sys
import threading
import time

from pathlib import Path

from .feeds import FEEDS, FIELDS, ReplayFeed
from .runtime import WORKSPACE_FILE, StreamPipeline
from .symbols import ALLOWED_SYMBOLS, validate_symbols


def run_backtest_mode(a, ap) -> int:
    import csv, json
    from .backtest import BacktestConfig, CostModel, format_report, load_daily_ticks, run_backtest
    from .feeds import fetch_daily_history
    if set(validate_symbols(a.symbols.split(","))) != {"SPY", "QQQ"}:
        ap.error("--backtest needs both SPY and QQQ")
    synthetic = False
    if a.backtest == "yfinance":
        rows = fetch_daily_history(("SPY", "QQQ"), a.years)
        cache = Path(a.cache_dir); cache.mkdir(parents=True, exist_ok=True)
        src = cache / f"yfinance_daily_SPY_QQQ_{a.years}y.csv"
        with src.open("w", newline="") as fh:
            w = csv.writer(fh); w.writerow(FIELDS); w.writerows(rows)
        print(f"downloaded {len(rows) // 2} daily bars -> {src} (personal use only; do not redistribute; re-run offline with --backtest {src})")
        label = f"Yahoo Finance daily bars, total-return adjusted, {a.years}y (via the public chart endpoint yfinance uses; personal use only)"
    elif a.backtest == "sample":
        src, synthetic, label = "sample_1d", True, "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)"
    else:
        src, label = a.backtest, f"CSV file {Path(a.backtest).name}"
    try:
        cfg = BacktestConfig(capital=a.capital, strategy=a.strategy,
                             costs=CostModel(commission_per_share=a.commission, slippage_bps=a.slippage_bps))
        result = run_backtest(load_daily_ticks(src), cfg, label, synthetic)
    except ValueError as e:
        ap.error(str(e))
    print(format_report(result, a.strategy))
    if a.report:
        out = Path(a.report); out.mkdir(parents=True, exist_ok=True)
        (out / "report.txt").write_text(format_report(result, a.strategy) + "\n", encoding="utf-8")
        (out / "result.json").write_text(json.dumps(result), encoding="utf-8")
        keys = [k for k in result["equity"][0]]
        with (out / "equity.csv").open("w", newline="") as fh:
            w = csv.DictWriter(fh, keys); w.writeheader(); w.writerows(result["equity"])
        for name, tr in result["trades"].items():
            with (out / f"trades_{name}.csv").open("w", newline="") as fh:
                w = csv.writer(fh); w.writerow(["ts", "symbol", "side", "shares", "fill_price", "next_open", "notional", "costs", "pnl", "position_after", "signal_ts"])
                for t in tr:
                    w.writerow([t["ts"], t["symbol"], t["side"], t["shares"], f"{t['price']:.4f}", f"{t['open']:.4f}", f"{t['notional']:.2f}", f"{t['costs']:.2f}", f"{t['pnl']:.2f}", t["position_after"], t["signal_ts"]])
        print(f"report written to {out}")
    if not a.no_server:
        from .server import start_server
        srv = start_server(lambda: {}, threading.Lock(), a.port, "backtest", backtest=result)
        print(f"backtest chart: http://127.0.0.1:{srv.server_address[1]}/  (Ctrl-C to stop)")
        stop = threading.Event(); signal.signal(signal.SIGINT, lambda *_: stop.set())
        while not stop.is_set():
            stop.wait(0.5)
        srv.shutdown()
    return 0



def run_regimes_mode(a, ap) -> int:
    import json
    from .backtest import BacktestConfig, CostModel, format_report, load_daily_ticks
    from .feeds import fetch_daily_history
    from .regimes import (REGIMES, SAMPLE_REGIMES, format_summary_md, render_pngs,
                          run_regimes, write_charts)
    if set(validate_symbols(a.symbols.split(","))) != {"SPY", "QQQ"}:
        ap.error("--regimes needs both SPY and QQQ")
    if not 0 <= a.warmup_bars <= 500:
        ap.error("--warmup-bars must be between 0 and 500")
    synthetic = False
    if a.regimes == "yfinance":
        rows = fetch_daily_history(("SPY", "QQQ"), a.years)
        cache = Path(a.cache_dir); cache.mkdir(parents=True, exist_ok=True)
        src = cache / f"yfinance_daily_SPY_QQQ_{a.years}y.csv"
        import csv
        with src.open("w", newline="") as fh:
            w = csv.writer(fh); w.writerow(FIELDS); w.writerows(rows)
        print(f"downloaded {len(rows) // 2} daily bars -> {src} (personal use only; do not redistribute; re-run offline with --regimes {src})")
        label = (f"Yahoo Finance daily bars, total-return adjusted, {a.years}y "
                 "(via the public chart endpoint yfinance uses; personal use only)")
        specs = REGIMES
    elif a.regimes == "sample":
        src, synthetic, label, specs = "sample_1d", True, "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)", SAMPLE_REGIMES
    else:
        src, label, specs = a.regimes, f"CSV file {Path(a.regimes).name}", REGIMES
    try:
        cfg = BacktestConfig(capital=a.capital, strategy=a.strategy,
                             costs=CostModel(commission_per_share=a.commission, slippage_bps=a.slippage_bps))
        ticks = load_daily_ticks(src)
        bundle = run_regimes(ticks, specs, warmup_bars=a.warmup_bars, config=cfg,
                             data_label=label, synthetic=synthetic)
    except ValueError as e:
        ap.error(str(e))
    if not bundle["regimes"] and bundle["gaps"]:
        for g in bundle["gaps"]:
            print(f"gap: {g['title']}: {g['reason']}")
        ap.error("no regime window had enough data")
    for run in bundle["regimes"]:
        print("=" * 72)
        print(f"{run['spec']['title']}  ({run['first_window_date']} to {run['last_window_date']}, "
              f"warm-up {run['warmup_bars_used']} bars)")
        print(format_report(run["result"], a.strategy))
    if bundle["gaps"]:
        print("Data gaps:")
        for g in bundle["gaps"]:
            print(f"  - {g['title']}: {g['reason']}")
    out = Path(a.report) if a.report else None
    if out:
        out.mkdir(parents=True, exist_ok=True)
        htmls = []
        for run in bundle["regimes"]:
            paths = write_charts(run, out)
            htmls.append(paths["html"])
            (out / f"{run['spec']['id']}.json").write_text(json.dumps(run["result"]), encoding="utf-8")
        pngs = render_pngs(htmls, out) if htmls else []
        (out / "SUMMARY.md").write_text(format_summary_md(bundle), encoding="utf-8")
        (out / "regimes.json").write_text(json.dumps({k: bundle[k] for k in bundle if k != "regimes"} |
                                                     {"regime_ids": [r["spec"]["id"] for r in bundle["regimes"]],
                                                      "n": len(bundle["regimes"])}), encoding="utf-8")
        print(f"regime report written to {out}  ({len(pngs)} PNGs, {len(bundle['regimes'])} windows)")
    return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="market_demo", description="SPY/QQQ stream analysis on a Cantata glyph network (analysis and alerts only).")
    mode = ap.add_mutually_exclusive_group(required=True)
    mode.add_argument("--replay", metavar="NAME_OR_CSV", help="'sample' or a path to an OHLCV CSV")
    mode.add_argument("--live", action="store_true", help="poll a live feed")
    mode.add_argument("--backtest", metavar="SAMPLE_YFINANCE_OR_CSV",
                      help="historical daily backtest (analysis only): 'sample' (synthetic, offline), 'yfinance' (downloads daily history) or a daily OHLCV CSV")
    mode.add_argument("--regimes", metavar="SAMPLE_YFINANCE_OR_CSV",
                      help="run built-in market-regime windows (analysis only): 'sample' (synthetic, offline), 'yfinance' (downloads history) or a daily OHLCV CSV")
    ap.add_argument("--feed", choices=sorted(FEEDS), default="yahoo", help="live feed (default: yahoo, keyless)")
    ap.add_argument("--symbols", default="SPY,QQQ", help=f"comma list from {sorted(ALLOWED_SYMBOLS)}")
    ap.add_argument("--speed", type=float, default=10.0, help="replay bars per second (0 = as fast as possible)")
    ap.add_argument("--interval", type=float, default=60.0, help="live poll seconds (min 5)")
    ap.add_argument("--max-ticks", type=int, default=None)
    ap.add_argument("--port", type=int, default=8765, help="chart port on 127.0.0.1")
    ap.add_argument("--no-server", action="store_true", help="print a summary instead of serving the chart")
    ap.add_argument("--hold", action="store_true", help="keep the chart open after replay ends")
    bt = ap.add_argument_group("backtest options (with --backtest)")
    bt.add_argument("--strategy", choices=("ma", "pairs", "combo"), default="combo", help="strategy shown first (all three are always computed)")
    bt.add_argument("--years", type=int, default=None, help="yfinance history length in years (1-30); default 10 for --backtest, 20 for --regimes")
    bt.add_argument("--capital", type=float, default=100_000.0)
    bt.add_argument("--slippage-bps", type=float, default=2.0, help="adverse slippage per fill, basis points")
    bt.add_argument("--commission", type=float, default=0.005, help="USD per share (min $1 per order)")
    bt.add_argument("--report", metavar="DIR", help="write report.txt, equity.csv, trades_*.csv and result.json to DIR")
    bt.add_argument("--cache-dir", default="backtest_cache", help="where downloaded yfinance data is saved (reusable offline as a CSV)")
    bt.add_argument("--warmup-bars", type=int, default=126, help="prior trading days fed to the signals before each regime window (stats exclude this stretch)")
    ap.add_argument("--workspace", default=str(WORKSPACE_FILE), help="saved Cantata workspace (.wk)")
    a = ap.parse_args(argv)
    try:
        symbols = validate_symbols(a.symbols.split(","))
    except ValueError as e:
        ap.error(str(e))
    if not 0 <= a.speed <= 1000 or not 1 <= a.port <= 65535 or (a.max_ticks is not None and a.max_ticks < 1):
        ap.error("speed must be 0-1000, port 1-65535, max-ticks >= 1")

    if a.backtest:
        if a.years is None:
            a.years = 10
        return run_backtest_mode(a, ap)
    if a.regimes:
        if a.years is None:
            a.years = 20
        return run_regimes_mode(a, ap)

    pipe = StreamPipeline(a.workspace)
    lock = threading.Lock(); stop = threading.Event()
    signal.signal(signal.SIGINT, lambda *_: stop.set())

    orig_push = pipe.push
    def locked_push(bars):
        with lock:
            orig_push(bars)
    pipe.push = locked_push

    srv = None
    if not a.no_server:
        from .server import start_server
        srv = start_server(pipe.chart.snapshot, lock, a.port, "live/" + a.feed if a.live else "replay")
        print(f"chart: http://127.0.0.1:{srv.server_address[1]}/  (Ctrl-C to stop)")

    if a.live:
        feed = FEEDS[a.feed](symbols)
        print(f"live: {a.feed} feed, polling every {max(5.0, a.interval):.0f}s for {','.join(symbols)}")
        pipe.run_live(feed, a.interval, a.max_ticks, sleep=stop.wait, stop=stop.is_set,
                      on_error=lambda m: print(m, file=sys.stderr))
    else:
        pipe.run_replay(ReplayFeed(a.replay, symbols), a.speed, a.max_ticks, sleep=stop.wait, stop=stop.is_set)

    snap = pipe.chart.snapshot()
    last = snap["points"][-1] if snap["points"] else None
    print(f"ticks: {pipe.ticks}  alerts: {len(snap['alerts'])}")
    if last:
        fmt = lambda d: {k: (round(v, 4) if v is not None else None) for k, v in d.items()}
        print(f"last close {fmt(last['close'])} vol {fmt(last['vol'])} corr {last['corr'] if last['corr'] is None else round(last['corr'], 4)}")
    for al in snap["alerts"][-5:]:
        print(f"  alert {al['symbol']} {al['kind']}: {al['detail']}")
    if srv:
        if a.hold and not a.live:
            print("replay finished; chart stays up until Ctrl-C")
            while not stop.is_set():
                stop.wait(0.5)
        srv.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
