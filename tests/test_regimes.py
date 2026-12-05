# Copyright 2026 Roy Woods
"""Regime windows: warm-up forms signals, stats are window-only, no look-ahead, offline sample path."""
from datetime import date, datetime, timezone
from zoneinfo import ZoneInfo

import pytest
from market_demo.backtest import DISCLAIMER, BacktestConfig, CostModel, load_daily_ticks
from market_demo.regimes import (REGIMES, SAMPLE_REGIMES, WARMUP_BARS, format_summary_md,
                                 run_regimes, run_windowed_backtest, window_indices,
                                 write_charts)
from market_demo.__main__ import main

ET = ZoneInfo("America/New_York")
SYMS = ("SPY", "QQQ")
DAY = 86400
ZERO = CostModel(commission_per_share=0, min_commission=0, slippage_bps=0, sell_fee_bps=0, borrow_bps_annual=0)


def _ts(d: date, hour=14) -> int:
    return int(datetime(d.year, d.month, d.day, hour, 30, tzinfo=timezone.utc).timestamp())


def make_ticks(n=400, start=date(2014, 1, 2), step=1.0):
    """Weekday-only rising series, open == previous close + a gap of 0 (open at prior close + step on next day)."""
    ticks, d, px = [], start, {"SPY": 100.0, "QQQ": 110.0}
    while len(ticks) < n:
        if d.weekday() < 5:
            ts = _ts(d)
            bars = {}
            for s in SYMS:
                o = px[s]
                c = o + step
                bars[s] = {"ts": ts, "open": o, "high": c + 0.1, "low": o - 0.1, "close": c, "volume": 1_000}
                px[s] = c
            ticks.append(bars)
        d = date.fromordinal(d.toordinal() + 1)
    return ticks


def test_built_in_regimes_are_well_formed():
    ids = [r["id"] for r in REGIMES]
    assert len(ids) == len(set(ids)) >= 5
    needed = {"crisis_2008", "covid_2020", "bear_2022", "bull_2016_2019", "chop_2015_2016"}
    assert needed <= set(ids)
    for r in REGIMES:
        assert date.fromisoformat(r["start"]) < date.fromisoformat(r["end"])
        assert r["why"] and r["title"]
    assert any("2015" in r["why"] and "2011" in r["why"] for r in REGIMES if r["id"] == "chop_2015_2016")


def test_window_indices_and_warmup_length():
    ticks = make_ticks(300)  # 2014-01-02 onward
    u0, w0, w1 = window_indices(ticks, date(2014, 6, 2), date(2014, 8, 29), warmup_bars=20)
    assert w0 - u0 == 20
    assert all(date(2014, 6, 2) <= datetime.fromtimestamp(max(b["ts"] for b in t.values()), ET).date() <= date(2014, 8, 29)
               for t in ticks[w0:w1 + 1])
    # window before the series starts
    assert window_indices(ticks, date(2010, 1, 1), date(2010, 6, 1), 20) is None


def test_stats_and_trades_are_inside_the_window_only():
    ticks = make_ticks(400)
    start, end = date(2014, 8, 1), date(2015, 1, 30)
    res, meta = run_windowed_backtest(ticks, start, end, warmup_bars=80, config=BacktestConfig(costs=ZERO))
    assert meta["warmup_bars_used"] == 80 and not meta["warmup_short"]
    assert start <= meta["first_window_date"] <= end
    assert start <= meta["last_window_date"] <= end
    assert res["stats"]["combo"]["bars"] == meta["window_bars"]
    for e in res["equity"]:
        d = datetime.fromtimestamp(e["ts"], ET).date()
        assert start <= d <= end
    for tr in res["trades"]["combo"] + res["trades"]["ma"] + res["trades"]["pairs"]:
        d = datetime.fromtimestamp(tr["ts"], ET).date()
        assert start <= d <= end
        assert tr["signal_ts"] is not None and tr["signal_ts"] < tr["ts"]


def test_warmup_forms_signals_and_future_bars_do_not_leak():
    ticks = make_ticks(400)
    start, end = date(2014, 8, 1), date(2015, 1, 30)
    base, meta = run_windowed_backtest(ticks, start, end, warmup_bars=80, config=BacktestConfig(costs=ZERO))
    # Scramble every bar after the window: window stats must not change.
    poisoned = [dict(t) for t in ticks]
    _, w0, w1 = window_indices(ticks, start, end, 80)
    for i in range(w1 + 1, len(poisoned)):
        poisoned[i] = {s: {**b, "open": b["open"] * 3, "close": b["close"] * 0.2} for s, b in poisoned[i].items()}
    after, _ = run_windowed_backtest(poisoned, start, end, warmup_bars=80, config=BacktestConfig(costs=ZERO))
    assert after["stats"]["combo"] == base["stats"]["combo"]
    assert after["equity"] == base["equity"]
    # Scramble the warm-up (not the window): the first fill must be allowed to change,
    # which proves the warm-up was actually consumed by the signal glyphs.
    burned = [dict(t) for t in ticks]
    for i in range(w0 - 80, w0):
        burned[i] = {s: {**b, "close": b["close"] * 1.5, "open": b["open"] * 1.5,
                         "high": b["high"] * 1.5, "low": b["low"] * 1.5} for s, b in burned[i].items()}
    # Keep a continuous path into the window so the feed stays valid; only pre-window history is different.
    dirty, _ = run_windowed_backtest(burned, start, end, warmup_bars=80, config=BacktestConfig(costs=ZERO))
    assert dirty["trades"]["combo"] != base["trades"]["combo"] or dirty["equity"][0]["combo"] != base["equity"][0]["combo"]


def test_first_fill_uses_last_warmup_close_and_first_window_open():
    ticks = make_ticks(250, step=0.5)
    start, end = date(2014, 7, 1), date(2014, 12, 31)
    res, meta = run_windowed_backtest(ticks, start, end, warmup_bars=60, config=BacktestConfig(costs=ZERO, band=0.0))
    u0, w0, w1 = window_indices(ticks, start, end, 60)
    last_warm_ts = max(b["ts"] for b in ticks[w0 - 1].values())
    first_ts = res["first_ts"]
    day1 = [t for k in ("ma", "pairs", "combo") for t in res["trades"][k] if t["ts"] == first_ts]
    if day1:
        assert all(t["signal_ts"] == last_warm_ts for t in day1)
        assert all(t["open"] == pytest.approx(ticks[w0][t["symbol"]]["open"]) for t in day1)
    assert res["stats"]["spy"]["total_return"] > 0
    assert res["stats"]["spy"]["time_in_market"] == 1.0
    assert meta["warmup_bars_used"] == 60


def test_short_window_and_short_warmup_are_reported():
    ticks = make_ticks(80)
    # Window near the start: not enough warm-up.
    res, meta = run_windowed_backtest(ticks, date(2014, 1, 6), date(2014, 6, 30), warmup_bars=126,
                                      config=BacktestConfig(costs=ZERO))
    assert meta["warmup_short"] and meta["warmup_bars_used"] < 126
    with pytest.raises(ValueError, match="only"):
        run_windowed_backtest(ticks, date(2014, 1, 6), date(2014, 1, 20), warmup_bars=5,
                              config=BacktestConfig(costs=ZERO))


def test_same_config_is_used_for_every_regime():
    ticks = load_daily_ticks("sample_1d")
    cfg = BacktestConfig(capital=50_000, costs=ZERO)
    bundle = run_regimes(ticks, SAMPLE_REGIMES, warmup_bars=80, config=cfg, synthetic=True, data_label="syn")
    assert len(bundle["regimes"]) == 3 and not bundle["gaps"]
    caps = {r["result"]["config"]["capital"] for r in bundle["regimes"]}
    costs = {r["result"]["config"]["costs"]["slippage_bps"] for r in bundle["regimes"]}
    assert caps == {50_000} and costs == {0.0}
    # each window is shorter than the full sample
    assert all(r["window_bars"] < 2000 for r in bundle["regimes"])


def test_offline_cli_regimes_sample_writes_report(tmp_path, capsys):
    assert main(["--regimes", "sample", "--no-server", "--report", str(tmp_path), "--warmup-bars", "80"]) == 0
    out = capsys.readouterr().out
    assert DISCLAIMER in out and "SYNTHETIC" in (tmp_path / "SUMMARY.md").read_text()
    md = (tmp_path / "SUMMARY.md").read_text()
    assert "not** tuned per regime" in md.replace(" ", "") or "not**tuned" in md.replace(" ", "") or "not" in md and "tuned per regime" in md
    assert "Time in market" in md and "Max drawdown" in md
    for spec in SAMPLE_REGIMES:
        assert (tmp_path / f"{spec['id']}.svg").is_file()
        assert (tmp_path / f"{spec['id']}.html").is_file()
        assert f"{spec['title']}" in md or spec["id"] in md
    assert "Past performance does not predict future results" in md


def test_cli_regimes_rejects_bad_input():
    with pytest.raises(SystemExit):
        main(["--regimes", "sample", "--symbols", "SPY"])
    with pytest.raises(SystemExit):
        main(["--regimes", "/etc/passwd"])
    with pytest.raises(SystemExit):
        main(["--regimes", "sample", "--warmup-bars", "-4"])
