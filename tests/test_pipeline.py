# Copyright 2026 Roy Woods
import json
import subprocess
import threading
import urllib.request
from pathlib import Path

import pytest
from market_demo.feeds import ReplayFeed
from market_demo.runtime import StreamPipeline, WORKSPACE_FILE, build_registry
from market_demo.server import start_server
from market_demo.__main__ import main

KCP = Path(__file__).resolve().parents[2] / "khoros-cantata-python"


def run_sample():
    p = StreamPipeline(); p.run_replay(ReplayFeed("sample")); return p


def test_replay_is_deterministic():
    a, b = run_sample().chart.snapshot(), run_sample().chart.snapshot()
    assert a == b and len(a["points"]) == 390
    kinds = {x["kind"] for x in a["alerts"]}
    assert {"ma_cross_up", "ma_cross_down", "vol_spike"} <= kinds
    assert -1 <= a["points"][-1]["corr"] <= 1 and a["points"][-1]["corr"] > 0.8


def test_workspace_wiring_matches_direct_glyph_math():
    from market_demo.glyphs import EMA, SMA
    p = run_sample(); ema, sma = EMA({"n": 12}), SMA({"n": 30})
    for t in ReplayFeed("sample"):
        f, s = ema.step({"i": t})["o"], sma.step({"i": t})["o"]
    last = p.chart.snapshot()["points"][-1]
    assert last["fast"] == f and last["slow"] == s


def test_replay_speed_and_max_ticks():
    sleeps = []
    p = StreamPipeline(); n = p.run_replay(ReplayFeed("sample"), speed=4, max_ticks=5, sleep=sleeps.append)
    assert n == 5 and sleeps == [0.25] * 5


def test_replay_rejects_bad_csv(tmp_path):
    bad = tmp_path / "x.csv"
    bad.write_text("timestamp,symbol,open,high,low,close,volume\n1,TSLA,1,1,1,1,1\n")
    with pytest.raises(ValueError):
        ReplayFeed(bad)
    bad.write_text("a,b\n1,2\n")
    with pytest.raises(ValueError):
        ReplayFeed(bad)
    with pytest.raises(ValueError):
        ReplayFeed(tmp_path / "missing.csv")
    with pytest.raises(ValueError):
        ReplayFeed("sample", symbols=["AAPL"])


def test_workspace_rejects_foreign_glyphs(tmp_path):
    wk = tmp_path / "w.wk"
    wk.write_text(WORKSPACE_FILE.read_text() + "\nGlyph:DATAMANIP:kadd:9:0:0::kadd\n")
    with pytest.raises(ValueError):
        StreamPipeline(wk)


def test_registry_ops_are_not_callable_unbound():
    op = build_registry().resolve("MARKET", "msma")
    with pytest.raises(RuntimeError):
        op({}, {})


def test_chart_server_localhost_only():
    p = run_sample(); srv = start_server(p.chart.snapshot, threading.Lock(), port=0)
    try:
        host, port = srv.server_address
        assert host == "127.0.0.1"
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/state") as r:
            data = json.loads(r.read()); assert len(data["points"]) == 390
            assert "default-src 'self'" in r.headers["Content-Security-Policy"]
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/") as r:
            assert b"app.js" in r.read()
        with pytest.raises(urllib.error.HTTPError):
            urllib.request.urlopen(f"http://127.0.0.1:{port}/../../etc/passwd")
    finally:
        srv.shutdown()


def test_cli_replay(capsys):
    assert main(["--replay", "sample", "--speed", "0", "--no-server"]) == 0
    assert "ticks: 390" in capsys.readouterr().out


def test_cli_rejects_symbol():
    with pytest.raises(SystemExit):
        main(["--replay", "sample", "--symbols", "SPY,GME", "--no-server"])


def test_no_order_or_trading_code():
    src = " ".join(p.read_text().lower() for p in Path("market_demo").rglob("*.py"))
    for word in ("/v2/orders", "submit_order", "place_order", "paper-api", "api.alpaca.markets"):
        assert word not in src


@pytest.mark.skipif(not KCP.is_dir(), reason="library checkout not present")
def test_library_checkout_untouched():
    out = subprocess.run(["git", "-C", str(KCP), "status", "--porcelain"], capture_output=True, text=True).stdout
    assert "khoros_cantata/" not in out  # library sources unmodified by this demo
