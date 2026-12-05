# Copyright 2026 Roy Woods
import math
import pytest
from market_demo.glyphs import SMA, EMA, LogReturn, RollingVol, RollingCorr, Alerts, ChartSink


def bars(**closes):
    return {s: {"ts": 60, "open": c, "high": c, "low": c, "close": c, "volume": 0} for s, c in closes.items()}


def test_sma_hand_values():
    g = SMA({"n": 3})
    outs = [g.step({"i": bars(SPY=c)})["o"]["SPY"] for c in (1, 2, 3, 4)]
    assert outs == [None, None, 2.0, 3.0]


def test_ema_hand_values():
    g = EMA({"n": 3})  # alpha = 0.5
    outs = [g.step({"i": bars(SPY=c)})["o"]["SPY"] for c in (1, 2, 3, 4)]
    assert outs == pytest.approx([1.0, 1.5, 2.25, 3.125])


def test_log_return_hand_values():
    g = LogReturn()
    assert g.step({"i": bars(SPY=100)})["o"] == {}
    assert g.step({"i": bars(SPY=110)})["o"]["SPY"] == pytest.approx(math.log(1.1))
    # a symbol missing from a tick does not emit a return
    assert g.step({"i": bars(QQQ=50)})["o"] == {}


def test_rolling_vol_hand_values():
    g = RollingVol({"window": 3, "ppy": 4})
    for r in (0.01, 0.02):
        assert g.step({"i": {"SPY": r}})["o"]["SPY"] is None
    v = g.step({"i": {"SPY": 0.03}})["o"]["SPY"]
    assert v == pytest.approx(0.01 * 2)  # sample stdev 0.01 * sqrt(4)


def test_rolling_corr_hand_values():
    g = RollingCorr({"window": 3})
    for a, b in ((1, 2), (2, 4)):
        assert g.step({"i": {"SPY": a, "QQQ": b}})["o"] is None
    assert g.step({"i": {"SPY": 3, "QQQ": 6}})["o"] == pytest.approx(1.0)
    g = RollingCorr({"window": 3})
    for a, b in ((1, 3), (2, 2), (3, 1)):
        out = g.step({"i": {"SPY": a, "QQQ": b}})["o"]
    assert out == pytest.approx(-1.0)
    assert g.step({"i": {"SPY": 9}})["o"] == pytest.approx(-1.0)  # needs both; keeps last


def test_alerts_crossover_and_vol_spike_once():
    g = Alerts({"volthresh": 0.2})
    b = bars(SPY=10)
    assert g.step({"bars": b, "fast": {"SPY": 9}, "slow": {"SPY": 10}, "vol": {"SPY": 0.1}})["o"] == []
    out = g.step({"bars": b, "fast": {"SPY": 11}, "slow": {"SPY": 10}, "vol": {"SPY": 0.3}})["o"]
    assert [a["kind"] for a in out] == ["ma_cross_up", "vol_spike"]
    out = g.step({"bars": b, "fast": {"SPY": 9}, "slow": {"SPY": 10}, "vol": {"SPY": 0.4}})["o"]
    assert [a["kind"] for a in out] == ["ma_cross_down"]  # vol spike not repeated while high
    assert all(set(a) == {"ts", "symbol", "kind", "detail"} for a in out)


def test_chart_sink_is_bounded():
    g = ChartSink({"maxlen": 10})
    for i in range(50):
        g.step({"bars": {"SPY": {"ts": i, "close": 1.0}}, "alerts": [{"ts": i}] * 10})
    s = g.snapshot()
    assert len(s["points"]) == 10 and s["points"][-1]["ts"] == 49 and len(s["alerts"]) == 200


@pytest.mark.parametrize("cls,params", [(SMA, {"n": 0}), (SMA, {"n": 10**9}), (SMA, {"n": "5"}),
                                        (RollingVol, {"window": 1}), (RollingCorr, {"a": "TSLA"}),
                                        (RollingCorr, {"a": "SPY", "b": "SPY"}), (Alerts, {"volthresh": float("nan")})])
def test_params_validated(cls, params):
    with pytest.raises(ValueError):
        cls(params)


def test_bad_inputs_rejected():
    with pytest.raises(ValueError):
        SMA({"n": 2}).step({"i": bars(TSLA=1)})
    with pytest.raises(ValueError):
        SMA({"n": 2}).step({"i": bars(SPY=float("nan"))})
