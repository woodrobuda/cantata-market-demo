# Copyright 2026 Roy Woods
"""CLI: python -m market_demo --replay sample | --live [--feed yahoo|alpaca]"""
from __future__ import annotations

import argparse
import signal
import sys
import threading
import time

from .feeds import FEEDS, ReplayFeed
from .runtime import WORKSPACE_FILE, StreamPipeline
from .symbols import ALLOWED_SYMBOLS, validate_symbols


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="market_demo", description="SPY/QQQ stream analysis on a Cantata glyph network (analysis and alerts only).")
    mode = ap.add_mutually_exclusive_group(required=True)
    mode.add_argument("--replay", metavar="NAME_OR_CSV", help="'sample' or a path to an OHLCV CSV")
    mode.add_argument("--live", action="store_true", help="poll a live feed")
    ap.add_argument("--feed", choices=sorted(FEEDS), default="yahoo", help="live feed (default: yahoo, keyless)")
    ap.add_argument("--symbols", default="SPY,QQQ", help=f"comma list from {sorted(ALLOWED_SYMBOLS)}")
    ap.add_argument("--speed", type=float, default=10.0, help="replay bars per second (0 = as fast as possible)")
    ap.add_argument("--interval", type=float, default=60.0, help="live poll seconds (min 5)")
    ap.add_argument("--max-ticks", type=int, default=None)
    ap.add_argument("--port", type=int, default=8765, help="chart port on 127.0.0.1")
    ap.add_argument("--no-server", action="store_true", help="print a summary instead of serving the chart")
    ap.add_argument("--hold", action="store_true", help="keep the chart open after replay ends")
    ap.add_argument("--workspace", default=str(WORKSPACE_FILE), help="saved Cantata workspace (.wk)")
    a = ap.parse_args(argv)
    try:
        symbols = validate_symbols(a.symbols.split(","))
    except ValueError as e:
        ap.error(str(e))
    if not 0 <= a.speed <= 1000 or not 1 <= a.port <= 65535 or (a.max_ticks is not None and a.max_ticks < 1):
        ap.error("speed must be 0-1000, port 1-65535, max-ticks >= 1")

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
