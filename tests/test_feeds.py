# Copyright 2026 Roy Woods
"""Live feeds with a mocked fetch: no network is used in tests."""
import json
import socket

import pytest
from market_demo import feeds
from market_demo.feeds import AlpacaFeed, YahooFeed, default_fetch
from market_demo.runtime import StreamPipeline


@pytest.fixture(autouse=True)
def no_network(monkeypatch):
    def boom(*a, **k):
        raise AssertionError("network used in tests")
    monkeypatch.setattr(socket, "create_connection", boom)
    monkeypatch.setattr(feeds.urllib.request, "urlopen", boom)


def yahoo_payload(sym, ts, closes):
    n = len(ts)
    return json.dumps({"chart": {"result": [{"meta": {"symbol": sym}, "timestamp": ts,
            "indicators": {"quote": [{"open": closes, "high": closes, "low": closes, "close": closes, "volume": [100] * n}]}}]}}).encode()


class FakeYahoo:
    def __init__(self):
        self.t0 = 1_000_000; self.k = 0; self.urls = []

    def __call__(self, url, headers):
        self.urls.append(url)
        sym = "SPY" if "/SPY?" in url else "QQQ"
        ts = [self.t0 + 60 * i for i in range(self.k + 3)]
        closes = [100.0 + i + (0 if sym == "SPY" else 50) for i in range(len(ts))]
        closes[-2] = None if self.k == 1 else closes[-2]
        return yahoo_payload(sym, ts, closes)


def test_yahoo_feed_parses_and_dedupes():
    fake = FakeYahoo(); clock = lambda: fake.t0 + 60 * (fake.k + 2)  # last bar still forming
    f = YahooFeed(fetch=fake, clock=clock)
    first = f.poll()
    assert set(first) == {"SPY", "QQQ"} and first["SPY"]["ts"] == fake.t0 + 60 and first["SPY"]["close"] == 101.0
    assert f.poll() == {}                       # nothing new
    fake.k = 2
    assert f.poll()["QQQ"]["ts"] == fake.t0 + 180
    assert all(u.startswith("https://query1.finance.yahoo.com/v8/finance/chart/") for u in fake.urls)


def test_yahoo_rejects_symbol_mismatch():
    f = YahooFeed(symbols=["SPY"], fetch=lambda u, h: yahoo_payload("TSLA", [1], [1.0]), clock=lambda: 10**9)
    with pytest.raises(ValueError):
        f.poll()


def test_alpaca_requires_env_keys_and_sends_them_as_headers():
    with pytest.raises(RuntimeError):
        AlpacaFeed(env={})
    seen = {}
    def fetch(url, headers):
        seen.update(url=url, headers=headers)
        return json.dumps({"bars": {"SPY": {"t": "2026-12-04T20:59:00Z", "o": 1, "h": 2, "l": 0.5, "c": 1.5, "v": 10},
                                    "QQQ": {"t": "2026-12-04T20:59:00Z", "o": 1, "h": 2, "l": 0.5, "c": 1.2, "v": 10}}}).encode()
    f = AlpacaFeed(fetch=fetch, env={"ALPACA_API_KEY_ID": "k-test", "ALPACA_API_SECRET_KEY": "s-test"})
    out = f.poll()
    assert out["SPY"]["close"] == 1.5 and out["SPY"]["ts"] == 1796417940
    assert seen["url"].startswith("https://data.alpaca.markets/v2/stocks/bars/latest?") and "feed=iex" in seen["url"]
    assert seen["headers"]["APCA-API-KEY-ID"] == "k-test"
    assert "s-test" not in repr(f)


def test_default_fetch_refuses_other_hosts():
    for url in ("http://query1.finance.yahoo.com/x", "https://evil.example/x", "file:///etc/passwd"):
        with pytest.raises(ValueError):
            default_fetch(url, {})


def test_live_pipeline_with_mocked_feed_and_errors():
    fake = FakeYahoo(); state = {"n": 0}
    f = YahooFeed(fetch=fake, clock=lambda: fake.t0 + 60 * (fake.k + 2))
    errors = []
    def sleep(_):
        state["n"] += 1; fake.k += 1
        if state["n"] == 2:
            f.fetch = lambda u, h: b"not json"
        if state["n"] == 3:
            f.fetch = fake
    p = StreamPipeline()
    n = p.run_live(f, interval=1, max_ticks=4, sleep=sleep, on_error=errors.append)
    assert n == 4 and len(errors) == 1 and errors[0].startswith("feed error")
    pts = p.chart.snapshot()["points"]
    assert [pt["ts"] for pt in pts] == sorted(pt["ts"] for pt in pts)
