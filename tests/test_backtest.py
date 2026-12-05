# Copyright 2026 Roy Woods
"""Backtest: next-open execution (no look-ahead), cost model, offline sample path. No network."""
import json
import math
import socket
import threading
import urllib.request

import pytest
from market_demo import backtest as bt, feeds
from market_demo.__main__ import main
from market_demo.backtest import (DISCLAIMER, BacktestConfig, CostModel, compute_stats, load_daily_ticks,
                                  run_backtest, simulate)
from market_demo.glyphs import Strategy
from market_demo.server import start_server

SYMS = ("SPY", "QQQ")
DAY = 86400


@pytest.fixture(autouse=True)
def no_network(monkeypatch):
    def boom(*a, **k):
        raise AssertionError("network used in tests")
    monkeypatch.setattr(feeds.urllib.request, "urlopen", boom)


def mk_ticks(n=10, open_step=1.0):
    """Bar i opens at 100+i*step; closes 0.5 above the open (so open != previous close)."""
    out = []
    for i in range(n):
        ts = 1_600_000_000 + i * DAY
        out.append({s: {"ts": ts, "open": 100 + i * open_step + (10 if s == "QQQ" else 0),
                        "high": 200, "low": 1, "close": 100.5 + i * open_step + (10 if s == "QQQ" else 0), "volume": 1}
                    for s in SYMS})
    return out


def sticky(schedule):
    """weight_fn that holds the last scheduled target (the engine treats None/{} as 'go flat')."""
    cur = {}
    def fn(i, bars):
        nonlocal cur
        cur = schedule.get(i, cur)
        return cur
    return fn


ZERO = CostModel(commission_per_share=0, min_commission=0, slippage_bps=0, sell_fee_bps=0, borrow_bps_annual=0)


# ------------------------------------------------ timing: signal on close, fill at NEXT open
def test_signal_on_bar_close_fills_at_next_bar_open():
    ticks = mk_ticks()
    seen = []
    def wf(i, bars):
        seen.append((i, bars["SPY"]["close"]))
        return sticky_fn(i, bars)
    sticky_fn = sticky({3: {"SPY": 0.5}, 6: {}})
    sim = simulate(ticks, SYMS, wf, costs=CostModel(slippage_bps=10), capital=100_000)
    buy, sell = sim["trades"]
    assert buy["side"] == "buy" and sell["side"] == "sell"
    assert buy["ts"] == ticks[4]["SPY"]["ts"] and buy["signal_ts"] == ticks[3]["SPY"]["ts"]   # signal bar 3 -> fill bar 4
    assert buy["open"] == ticks[4]["SPY"]["open"] == 104 and buy["price"] == pytest.approx(104 * 1.001)
    assert buy["price"] != ticks[3]["SPY"]["close"] and buy["price"] != ticks[4]["SPY"]["close"]
    assert sell["ts"] == ticks[7]["SPY"]["ts"] and sell["price"] == pytest.approx(107 * 0.999)  # signal bar 6 -> fill bar 7
    assert all(t["ts"] > t["signal_ts"] for t in sim["trades"])
    assert [i for i, _ in seen] == list(range(10))                                      # called once per bar, in order


def test_final_bar_signal_is_never_traded():
    sim = simulate(mk_ticks(), SYMS, lambda i, b: {"SPY": 1.0} if i == 9 else {}, costs=ZERO)
    assert sim["trades"] == [] and sim["last_signal_unexecuted"] == {"SPY": 1.0}


def test_strategy_signals_use_no_future_data():
    ticks = load_daily_ticks("sample_1d")
    full = bt._signals(ticks)
    cut = 700
    assert bt._signals(ticks[:cut]) == full[:cut]                                       # truncating the future changes nothing
    poisoned = [dict(t) for t in ticks]
    for i in range(cut, len(poisoned)):                                                 # scramble every later bar
        poisoned[i] = {s: {**b, "open": b["open"] * 3, "close": b["close"] * 0.2, "high": b["high"] * 3} for s, b in poisoned[i].items()}
    assert bt._signals(poisoned)[:cut] == full[:cut]


def test_weight_fn_only_sees_bars_up_to_t():
    ticks = mk_ticks(); order = []
    simulate(ticks, SYMS, lambda i, b: order.append(b["SPY"]["ts"]) or None, costs=ZERO)
    assert order == [t["SPY"]["ts"] for t in ticks]


# ------------------------------------------------ cost model
def test_cost_model_pieces():
    c = CostModel(commission_per_share=0.01, min_commission=1.0, slippage_bps=5, sell_fee_bps=1, borrow_bps_annual=25)
    assert c.fill_price(100, 10) == pytest.approx(100.05) and c.fill_price(100, -10) == pytest.approx(99.95)
    assert c.fees(50, 100) == 1.0                                       # minimum commission
    assert c.fees(500, 100) == pytest.approx(5.0)                       # per-share commission, no sell fee on buys
    assert c.fees(-500, 100) == pytest.approx(5.0 + 0.0001 * 100 * 500)  # sell fee on sells
    with pytest.raises(ValueError):
        CostModel(slippage_bps=-1)
    with pytest.raises(ValueError):
        CostModel(commission_per_share=float("nan"))


def test_costs_reduce_final_equity_and_are_accounted():
    ticks = mk_ticks(30)
    wf = sticky({2: {"SPY": 0.5, "QQQ": 0.5}, 20: {}})
    free = simulate(ticks, SYMS, wf, costs=ZERO)
    paid = simulate(ticks, SYMS, wf, costs=CostModel())
    assert paid["equity"][-1]["equity"] < free["equity"][-1]["equity"]
    t = paid["totals"]
    # every dollar lost vs the frictionless run is a modelled cost (plus whole-share rounding differences)
    gap = free["equity"][-1]["equity"] - paid["equity"][-1]["equity"]
    assert gap == pytest.approx(t["commission"] + t["sell_fees"] + t["slippage"], rel=0.2)
    assert t["commission"] >= 4.0 and t["slippage"] > 0 and t["sell_fees"] > 0   # two buys, two sells at >= $1 each


def test_borrow_charged_on_shorts_only():
    ticks = mk_ticks(30)
    sim = simulate(ticks, SYMS, sticky({1: {"SPY": -0.5}}),
                   costs=CostModel(commission_per_share=0, min_commission=0, slippage_bps=0, sell_fee_bps=0, borrow_bps_annual=100))
    assert sim["totals"]["borrow"] > 0
    flat = simulate(ticks, SYMS, sticky({1: {"SPY": 0.5}}),
                    costs=CostModel(commission_per_share=0, min_commission=0, slippage_bps=0, sell_fee_bps=0, borrow_bps_annual=100))
    assert flat["totals"]["borrow"] == 0


def test_ledger_identity_and_no_overspend():
    ticks = mk_ticks(40)
    sim = simulate(ticks, SYMS, sticky({i: ({"SPY": 0.6, "QQQ": 0.6} if i % 7 == 0 else {"SPY": 0.1}) for i in range(0, 40, 3)}),
                   costs=CostModel(), capital=50_000, band=0.0)
    realised = sum(t["pnl"] for t in sim["trades"])
    last = ticks[-1]; unreal = 0.0
    # reconstruct unrealised from final positions (avg cost is not exported, so check bounds via equity instead)
    eq_end = sim["equity"][-1]["equity"]
    assert eq_end - 50_000 == pytest.approx(realised + sim["totals"]["borrow"] * -1 + _unrealised(sim, ticks), abs=1e-6)
    assert all(e["equity"] > 0 for e in sim["equity"])


def _unrealised(sim, ticks):
    """Replay the fills with average-cost accounting to get the open P&L at the final close."""
    pos = {s: 0 for s in SYMS}; avg = {s: 0.0 for s in SYMS}
    for t in sorted(sim["trades"], key=lambda t: t["ts"]):
        q = t["shares"] * (1 if t["side"] == "buy" else -1); s = t["symbol"]; p = pos[s]
        if p == 0 or (p > 0) == (q > 0):
            avg[s] = (avg[s] * abs(p) + t["price"] * abs(q)) / abs(p + q)
        elif abs(q) > abs(p):
            avg[s] = t["price"]
        pos[s] = p + q
    return sum((ticks[-1][s]["close"] - avg[s]) * pos[s] for s in SYMS if pos[s])


def test_rebalance_band_skips_small_trades_but_exits_always_trade():
    ticks = mk_ticks(12)
    weights = {0: {"SPY": 0.5}, 3: {"SPY": 0.51}, 6: {"SPY": 0.0}}
    sim = simulate(ticks, SYMS, sticky(weights), costs=ZERO, band=0.05)
    assert [t["side"] for t in sim["trades"]] == ["buy", "sell"]        # 0.50 -> 0.51 is inside the band; the exit still trades
    assert sim["final_positions"]["SPY"] == 0


def test_buy_and_hold_never_rebalances_and_whole_shares():
    ticks = mk_ticks(20)
    sim = simulate(ticks, SYMS, lambda i, b: {"SPY": 1.0}, costs=CostModel(), hold=True)
    assert len(sim["trades"]) == 1 and isinstance(sim["trades"][0]["shares"], int)
    assert sim["trades"][0]["ts"] == ticks[1]["SPY"]["ts"]


# ------------------------------------------------ stats
def test_stats_on_a_known_curve():
    eq = [100.0, 110.0, 99.0, 108.9]
    sim = {"equity": [{"ts": 1_600_000_000 + i * DAY * 91.3125, "equity": v, "gross": v} for i, v in enumerate(eq)],
           "trades": [1, 2, 3], "roundtrips": [{"pnl": 5}, {"pnl": -1}, {"pnl": 2}, {"pnl": 0}],
           "totals": {"notional": 300.0, "commission": 1.0, "sell_fees": 0.0, "slippage": 0.0, "borrow": 0.0, "interest": 0.0}}
    s = compute_stats(sim)
    assert s["total_return"] == pytest.approx(0.089)
    assert s["max_drawdown"] == pytest.approx(99 / 110 - 1)
    assert s["win_rate"] == pytest.approx(0.5) and s["round_trips"] == 4 and s["trades"] == 3
    years = (3 * 91.3125 * DAY) / DAY / 365.25
    assert s["annualized_return"] == pytest.approx(1.089 ** (1 / years) - 1)
    assert s["turnover_annual"] == pytest.approx(300 / (sum(eq) / 4) / years)
    rets = [0.10, -0.10, 0.10]; m = sum(rets) / 3; sd = math.sqrt(sum((r - m) ** 2 for r in rets) / 2)
    assert s["sharpe"] == pytest.approx(m / sd * math.sqrt(252), rel=1e-3)


def test_round_trips_and_flip_pnl():
    ticks = mk_ticks(10)
    w = {0: {"SPY": 0.5}, 2: {"SPY": -0.5}, 5: {}}                      # long, flip to short, flat
    sim = simulate(ticks, SYMS, sticky(w), costs=ZERO, band=0.05)
    assert [t["side"] for t in sim["trades"]] == ["buy", "sell", "buy"]
    assert [r["side"] for r in sim["roundtrips"]] == ["long", "short"]
    assert sim["trades"][1]["position_after"] < 0
    # rising market: the long wins, the short loses
    assert sim["roundtrips"][0]["pnl"] > 0 > sim["roundtrips"][1]["pnl"]


# ------------------------------------------------ strategy glyph
def bar(ts, c): return {"ts": ts, "open": c, "high": c, "low": c, "close": c, "volume": 1}


def test_ma_weights_are_vol_sized_and_capped():
    g = Strategy({"tvol": 0.15, "cap": 1.0})
    bars = {"SPY": bar(1, 100), "QQQ": bar(1, 100)}
    out = g.step({"bars": bars, "fast": {"SPY": 2, "QQQ": 2}, "slow": {"SPY": 1, "QQQ": 3}, "vol": {"SPY": 0.30, "QQQ": 0.30}, "z": None})["o"]
    assert out["ma"] == {"SPY": pytest.approx(0.25), "QQQ": 0.0}          # 0.15/0.30 = 0.5 of a 1/2 sleeve; QQQ is below its slow MA
    calm = g.step({"bars": bars, "fast": {"SPY": 2}, "slow": {"SPY": 1}, "vol": {"SPY": 0.05}, "z": None})["o"]
    assert calm["ma"]["SPY"] == pytest.approx(0.5)                          # capped at 100% of the sleeve, no leverage
    warm = g.step({"bars": bars, "fast": {"SPY": 2}, "slow": {"SPY": None}, "vol": {"SPY": None}, "z": None})["o"]
    assert warm["ma"]["SPY"] == 0.0


def test_pairs_state_machine():
    g = Strategy({"entry": 2.0, "exit": 0.5, "stop": 4.0, "pw": 0.5})
    z = lambda v: g.step({"bars": {"SPY": bar(1, 1), "QQQ": bar(1, 1)}, "z": v})["o"]["pairs"]
    assert z(None) == {"SPY": 0.0, "QQQ": 0.0} and z(1.0) == {"SPY": 0.0, "QQQ": 0.0}
    assert z(-2.5) == {"SPY": 0.5, "QQQ": -0.5}                            # SPY cheap vs QQQ: long SPY, short QQQ
    assert z(-1.0)["SPY"] == 0.5                                           # holds until reversion
    assert z(-0.2) == {"SPY": 0.0, "QQQ": 0.0}
    assert z(2.5) == {"SPY": -0.5, "QQQ": 0.5}
    assert z(4.5) == {"SPY": 0.0, "QQQ": 0.0} and z(3.0) == {"SPY": 0.0, "QQQ": 0.0}   # stopped out, locked
    assert z(1.0) == {"SPY": 0.0, "QQQ": 0.0} and z(-2.2)["SPY"] == 0.5                 # unlocked once inside entry band


def test_strategy_param_validation():
    with pytest.raises(ValueError):
        Strategy({"entry": 1.0, "exit": 1.5})
    with pytest.raises(ValueError):
        Strategy({"cap": 2.0})


# ------------------------------------------------ offline sample path + outputs
def test_sample_backtest_is_offline_deterministic_and_labelled(monkeypatch):
    def boom(*a, **k):
        raise AssertionError("network used")
    monkeypatch.setattr(socket, "create_connection", boom)
    ticks = load_daily_ticks("sample_1d")
    assert len(ticks) == 2000 and all(set(t) == set(SYMS) for t in ticks)
    a = run_backtest(ticks, data_label="s", synthetic=True); b = run_backtest(ticks, data_label="s", synthetic=True)
    assert json.dumps(a) == json.dumps(b)
    assert a["synthetic"] and "SYNTHETIC" in a["synthetic_note"] and a["disclaimer"] == DISCLAIMER
    for k in ("ma", "pairs", "combo", "bh", "spy", "qqq"):
        s = a["stats"][k]
        assert -1 < s["max_drawdown"] <= 0 and s["bars"] == 2000
    assert a["stats"]["bh"]["trades"] == 2 and a["stats"]["spy"]["trades"] == 1
    assert all(t["ts"] > t["signal_ts"] for k in bt.STRATEGIES for t in a["trades"][k])
    assert len(a["equity"]) == 2000 and {"ts", "combo", "bh", "spy", "qqq"} <= set(a["equity"][0])


def test_cli_backtest_sample_prints_report_and_writes_files(tmp_path, capsys):
    assert main(["--backtest", "sample", "--no-server", "--report", str(tmp_path), "--strategy", "ma"]) == 0
    out = capsys.readouterr().out
    assert DISCLAIMER in out and "SYNTHETIC SAMPLE" in out and "NEXT bar's open" in out
    assert "Total return" in out and "Max drawdown" in out and "Sharpe" in out and "Win rate" in out and "Turnover" in out
    assert (tmp_path / "report.txt").read_text().count(DISCLAIMER) == 1
    assert (tmp_path / "equity.csv").read_text().splitlines()[0].startswith("ts,")
    assert (tmp_path / "trades_ma.csv").read_text().splitlines()[0].startswith("ts,symbol,side")
    assert json.loads((tmp_path / "result.json").read_text())["default"] == "ma"


def test_cli_rejects_bad_input():
    with pytest.raises(SystemExit):
        main(["--backtest", "sample", "--no-server", "--symbols", "SPY"])
    with pytest.raises(SystemExit):
        main(["--backtest", "/etc/passwd", "--no-server"])
    with pytest.raises(SystemExit):
        main(["--backtest", "sample", "--no-server", "--capital", "5"])


def test_backtest_server_serves_result_page_and_disclaimer():
    res = run_backtest(load_daily_ticks("sample_1d"), data_label="s", synthetic=True)
    srv = start_server(lambda: {}, threading.Lock(), port=0, mode="backtest", backtest=res)
    base = f"http://127.0.0.1:{srv.server_address[1]}"
    real_open = urllib.request.build_opener().open          # tests patch feeds.urllib.request.urlopen only
    try:
        with real_open(base + "/api/backtest") as r:
            data = json.loads(r.read()); assert data["disclaimer"] == DISCLAIMER and r.headers["Content-Security-Policy"]
        with real_open(base + "/") as r:
            html = r.read().decode(); assert "backtest.js" in html and "Analysis only" in html
        with real_open(base + "/backtest.js") as r:
            assert b"/api/backtest" in r.read()
        with pytest.raises(urllib.error.HTTPError):
            real_open(base + "/api/state")
    finally:
        srv.shutdown()
    assert srv.server_address[0] == "127.0.0.1"


# ------------------------------------------------ yfinance daily history (mocked fetch)
def fake_daily(adj_factor=0.5):
    def fetch(url, headers):
        assert "interval=1d" in url
        sym = "SPY" if "/SPY?" in url else "QQQ"
        base = 1_600_000_000 - (1_600_000_000 % DAY) + 14 * 3600
        ts = [base + i * DAY for i in range(5)]
        o = [100.0, 101, 102, 103, 104]; c = [100.5, 101.5, None if sym == "QQQ" else 102.5, 103.5, 104.5]
        q = {"open": o, "high": [x + 1 for x in o], "low": [x - 1 for x in o], "close": c, "volume": [10] * 5}
        if sym == "QQQ":
            q["open"][2] = None
        return json.dumps({"chart": {"result": [{"meta": {"symbol": sym}, "timestamp": ts,
                           "indicators": {"quote": [q], "adjclose": [{"adjclose": [x * adj_factor if x else None for x in c]}]}}]}}).encode()
    return fetch


def test_fetch_daily_history_adjusts_aligns_and_validates():
    rows = feeds.fetch_daily_history(("SPY", "QQQ"), 5, fetch=fake_daily(0.5), clock=lambda: 1_600_000_000 + 30 * DAY)
    days = {r[0] for r in rows}
    assert len(days) == 4 and len(rows) == 8                     # day with a missing QQQ bar is dropped for both
    spy0 = next(r for r in rows if r[1] == "SPY")
    assert float(spy0[2]) == pytest.approx(50.0) and float(spy0[5]) == pytest.approx(50.25)   # OHLC scaled by adjclose/close
    for bad in (0, 31, True, 2.5):
        with pytest.raises(ValueError):
            feeds.fetch_daily_history(("SPY", "QQQ"), bad, fetch=fake_daily())
    with pytest.raises(ValueError):
        feeds.fetch_daily_history(("SPY", "AAPL"), 5, fetch=fake_daily())


def test_fetched_rows_replay_through_the_backtest(tmp_path):
    ticks_src = load_daily_ticks("sample_1d")
    path = tmp_path / "d.csv"
    import csv
    with path.open("w", newline="") as fh:
        w = csv.writer(fh); w.writerow(feeds.FIELDS)
        for t in ticks_src[:300]:
            for s in SYMS:
                b = t[s]; w.writerow([b["ts"], s, b["open"], b["high"], b["low"], b["close"], int(b["volume"])])
    res = run_backtest(load_daily_ticks(path), BacktestConfig(strategy="ma"), "csv")
    assert res["default"] == "ma" and len(res["equity"]) == 300
    with pytest.raises(ValueError):
        load_daily_ticks("sample")                                  # 1-minute data is not a daily history
