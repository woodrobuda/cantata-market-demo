# cantata-market-demo (private)

Copyright 2026 Roy Woods. Private. Not for publication. No license is granted.

A small demo of dynamic stock-stream analysis for SPY and QQQ, built as a
**Khoros Cantata glyph network** on `khoros-cantata-python`. The library is
imported, not modified. **Analysis and alerts only**: there is no trading,
brokerage or order code, and nothing here is investment advice.

## Network (`market_demo/data/market_stream.wk`, saved Cantata workspace format)

```
msource ─┬─> mema -n 12 (fast) ──┬──────────────> malert ──> mchart
         ├─> msma -n 30 (slow) ──┤                 ^          ^
         ├─> mlogret ─┬─> mvol -window 30 ─────────┘          │
         │            └─> mcorr -window 30 -a SPY -b QQQ ─────┘
         └──────────── bars ─────────────────────────────────>┘
```

| Glyph | What it does |
|---|---|
| `msource` | One tick of bars per pass, bound to replay CSV or a live feed |
| `msma`, `mema` | Rolling SMA / EMA (alpha = 2/(n+1)) of close, per symbol |
| `mlogret` | ln(c_t / c_{t-1}) |
| `mvol` | Sample stdev of the last N log returns × sqrt(periods/year), default 252×390 for 1-minute bars |
| `mcorr` | Rolling Pearson correlation of SPY and QQQ returns |
| `malert` | Fast/slow MA crossover alerts, and a vol-spike alert on first crossing `-volthresh` |
| `mchart` | Bounded buffers feeding the live chart |
| `mspread`, `mstrat`, `mbtsink` | Backtest: SPY/QQQ log-ratio z-score; target weights from the close (ma, pairs, combo); signal collector |

## Setup

```bash
cd /workspace/cantata-market-demo
python3 -m venv .venv && .venv/bin/pip install pytest numpy
# use the local library checkout without installing into (or writing to) it:
echo /workspace/khoros-cantata-python > .venv/lib/python3.*/site-packages/khoros_cantata_path.pth
```

## Run

```bash
.venv/bin/python -m market_demo --replay sample            # offline; chart at http://127.0.0.1:8765/
.venv/bin/python -m market_demo --replay sample --speed 0 --no-server   # summary only
.venv/bin/python -m market_demo --replay my.csv --speed 20 --hold
.venv/bin/python -m market_demo --live                     # Yahoo, keyless, polls every 60 s
ALPACA_API_KEY_ID=... ALPACA_API_SECRET_KEY=... .venv/bin/python -m market_demo --live --feed alpaca
.venv/bin/python -m pytest -q
```

The chart server binds to 127.0.0.1 only. It is read-only and uses no CDN.
Only SPY and QQQ are accepted.

## Backtest (analysis only)

Replays daily SPY/QQQ bars through the same Cantata glyph network (`data/backtest_stream.wk`: `mema`, `msma`,
`mlogret`, `mvol`, new `mspread` and `mstrat` signal glyphs, `mbtsink`) and simulates the signals in a ledger.
It never places orders; there is no broker code.

```bash
.venv/bin/python -m market_demo --backtest sample                 # offline, synthetic data; page at http://127.0.0.1:8765/
.venv/bin/python -m market_demo --backtest sample --no-server --report out/   # text report + CSVs, no server
.venv/bin/python -m market_demo --backtest yfinance --years 10   # downloads daily history (personal use only), cached as CSV
.venv/bin/python -m market_demo --backtest backtest_cache/yfinance_daily_SPY_QQQ_10y.csv   # re-run that download offline
```

* **No look-ahead:** a signal is computed from a bar's close and filled at the next bar's open; the last bar's signal is never traded. Tests poison and truncate future bars to prove it.
* **Signals:** `ma` (EMA20 over SMA50, long/flat per symbol, sized `min(1, 15% / realised vol)`), `pairs` (SPY/QQQ log-ratio z-score: enter at |z|>2, exit near 0, stop at 4; long the cheap leg, short the rich one), `combo` (half each).
* **Costs:** $0.005/share (min $1/order), 2 bp adverse slippage per fill, 0.2 bp sell fees, 25 bp/yr borrow on shorts, cash earns 0%, whole shares, rebalances under 5% of equity skipped. Flags: `--commission`, `--slippage-bps`, `--capital`.
* **Stats vs buy & hold (50/50, SPY, QQQ):** total and annualised return, max drawdown, Sharpe (rf=0), win rate, trades, turnover. Equity curve, drawdown and trade list are on the page.
* **Data:** `data/sample_spy_qqq_1d.csv` is **synthetic** (`scripts/make_sample_daily.py`, regime-switching GBM plus an OU SPY/QQQ spread, so pairs has something to find by construction). yfinance mode uses the same Yahoo endpoint as the live feed, total-return adjusted; downloads go to the git-ignored `backtest_cache/`. Same terms as above: personal use, no redistribution.
* See `HEADLINE_STATS.md`. Past performance does not predict future results.

## Data sources and terms (checked Dec 4, 2026)

* **Default live: Yahoo Finance chart endpoint (keyless).** This is the
  unofficial endpoint that yfinance uses. yfinance's README says the Yahoo
  Finance API "is intended for personal use only" and points to Yahoo's
  terms (https://github.com/ranaroussi/yfinance,
  https://legal.yahoo.com/us/en/yahoo/terms/otos/index.html). It is
  unofficial, so it can change or rate-limit at any time. Use it only for
  personal, non-commercial use, and don't redistribute the data.
* **Optional live: Alpaca Market Data, free Basic plan, IEX feed.** This needs
  a free Alpaca account's API key and secret in `ALPACA_API_KEY_ID` and
  `ALPACA_API_SECRET_KEY`. It gives real-time IEX-only data at 200 calls/min.
  The terms require "personal and non-commercial purposes" and allow no
  redistribution
  (https://docs.alpaca.markets/us/docs/about-market-data-api,
  https://files.alpaca.markets/disclosures/library/TermsAndConditions.pdf).
  The demo calls only `data.alpaca.markets/v2/stocks/bars/latest` and never
  calls a trading endpoint.
* **Considered: Massive (formerly Polygon.io), free Stocks Basic.** It needs a
  key, allows 5 calls/min and has end-of-day data only, so it isn't suitable
  for a live stream (https://massive.com/stocks).
* **Sample data:** `market_demo/data/sample_spy_qqq_1m.csv` is **synthetic**.
  It is correlated GBM generated by `scripts/make_sample.py` with a fixed seed,
  is not real prices, and carries no third-party terms.
