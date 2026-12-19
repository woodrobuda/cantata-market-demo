# cantata-market-demo

Copyright 2026 Roy Woods. Licensed under the Apache License, Version 2.0.
See [LICENSE](LICENSE) and [NOTICE](NOTICE).

A small example of dynamic stock-stream analysis and a historical backtest for
SPY and QQQ, built as a **Khoros Cantata glyph network** on the public
[`khoros-cantata-python`](https://github.com/woodrobuda/khoros-cantata-python)
library (Apache-2.0). The library is imported, not bundled or modified.

**Not investment advice.** This demo is for analysis and illustration only.
It does not place, route, or recommend trades, and it contains no brokerage or
order code. **Past performance does not predict future results.** Simulated
results ignore taxes, changing liquidity, and real-world behaviour, and they
are sensitive to the data, the parameters, and the cost assumptions chosen.

## Setup

`khoros-cantata-python` is not on PyPI. Install it from the public GitHub
repository (do not `pip install khoros-cantata-python` from PyPI; that name is
unclaimed and a later typo-squatted package would be a different project):

```bash
python3 -m venv .venv
.venv/bin/pip install pytest numpy
.venv/bin/pip install "khoros-cantata-python @ git+https://github.com/woodrobuda/khoros-cantata-python.git"
.venv/bin/python -m pytest -q
```

If you already have a local checkout of the library, you can point at it
instead of installing from Git:

```bash
echo /path/to/khoros-cantata-python > .venv/lib/python3.*/site-packages/khoros_cantata_path.pth
```

## Run

Offline replay and backtest use the **synthetic** sample datasets shipped in
`market_demo/data/`. No network is required.

```bash
.venv/bin/python -m market_demo --replay sample              # offline; chart at http://127.0.0.1:8765/
.venv/bin/python -m market_demo --replay sample --speed 0 --no-server
.venv/bin/python -m market_demo --backtest sample            # offline synthetic daily backtest
.venv/bin/python -m market_demo --backtest sample --no-server --report out/
.venv/bin/python -m market_demo --replay my.csv --speed 20 --hold
.venv/bin/python -m pytest -q
```

Optional live / downloaded history (personal, non-commercial use only; **not
shipped** in this repository):

```bash
.venv/bin/python -m market_demo --live                       # Yahoo, keyless, polls every 60 s
ALPACA_API_KEY_ID=... ALPACA_API_SECRET_KEY=... .venv/bin/python -m market_demo --live --feed alpaca
.venv/bin/python -m market_demo --backtest yfinance --years 10   # downloads daily history; cached under gitignored backtest_cache/
```

Put Alpaca keys in the environment only. Do not commit keys, `.env` files, or
anything under `backtest_cache/` (Yahoo-sourced bars must not be redistributed).

The chart server binds to 127.0.0.1 only. It is read-only and uses no CDN.
Only SPY and QQQ are accepted.

## Rust port

A behaviour-compatible Rust workspace lives in [`rust/`](rust/). The Python
library, tests, synthetic fixtures, and static front end stay in place. See
[docs/USER_MANUAL.md](docs/USER_MANUAL.md) and [docs/DEVELOPER_SPEC.md](docs/DEVELOPER_SPEC.md).

```bash
cd rust
cargo test --workspace --all-features
cargo run -p parity -- --check
cargo run -p market_demo -- --replay sample --speed 0 --no-server
```

Optional advisory AI is off by default (`--features ai` and `CANTATA_AI_ENABLED=1`).
It is read-only, not investment advice, and never trades.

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

## Backtest (analysis only)

Replays daily SPY/QQQ bars through the Cantata glyph network
(`market_demo/data/backtest_stream.wk`: `mema`, `msma`, `mlogret`, `mvol`,
`mspread`, `mstrat`, `mbtsink`) and simulates the signals in a ledger.
It never places orders; there is no broker code.

* **No look-ahead:** a signal is computed from a bar's close and filled at the
  next bar's open; the last bar's signal is never traded. Tests poison and
  truncate future bars to prove it.
* **Signals:** `ma` (EMA20 over SMA50, long/flat per symbol, sized
  `min(1, 15% / realised vol)`), `pairs` (SPY/QQQ log-ratio z-score: enter at
  |z|>2, exit near 0, stop at 4; long the cheap leg, short the rich one),
  `combo` (half each).
* **Costs:** $0.005/share (min $1/order), 2 bp adverse slippage per fill,
  0.2 bp sell fees, 25 bp/yr borrow on shorts, cash earns 0%, whole shares,
  rebalances under 5% of equity skipped. Flags: `--commission`,
  `--slippage-bps`, `--capital`.
* **Stats vs buy & hold (50/50, SPY, QQQ):** total and annualised return, max
  drawdown, Sharpe (rf=0), win rate, trades, turnover. Equity curve, drawdown
  and trade list are on the local chart page (`--backtest sample`).
* **Data:** `market_demo/data/sample_spy_qqq_1d.csv` and
  `sample_spy_qqq_1m.csv` are **synthetic** (`scripts/make_sample_daily.py` and
  `scripts/make_sample.py`, fixed seed). The daily sample is regime-switching
  GBM plus an OU SPY/QQQ spread, so the pairs sleeve has something to find by
  construction; that is not evidence of a real edge. Optional `--backtest
  yfinance` uses the Yahoo chart endpoint, total-return adjusted; downloads go
  to the git-ignored `backtest_cache/` and are for personal use only, not
  redistribution.
* Headline numbers for the shipped **synthetic** sample, including windowed
  `--regimes sample` slices, are in [HEADLINE_STATS.md](HEADLINE_STATS.md).
  This repository does not ship Yahoo-sourced prices or results.
  **Past performance does not predict future results.**

## Regime windows

`--regimes` runs the same backtest over fixed calendar windows (2008 crisis,
2020 COVID, 2022 bear, 2016–2019 bull, 2015–2016 chop). A 126-trading-day
warm-up is fed to the glyphs before each window so the averages and the
z-score are already formed; statistics are measured only inside the window,
starting from $100,000. Parameters are never tuned per regime.

```bash
.venv/bin/python -m market_demo --regimes sample --report out/regimes
.venv/bin/python -m market_demo --regimes yfinance --years 20 --report DIR
```

* `--regimes sample` is **offline**. It slices the shipped synthetic daily
  series (fake dates, 2018–2025) into three demonstration windows. It does
  **not** replay 2008, 2020 or 2022 — those real calendar regimes are only
  available if you download history on your own machine.
* `--regimes yfinance` downloads Yahoo daily bars (total-return adjusted) to
  the git-ignored `backtest_cache/`. Yahoo intends that data for personal,
  non-commercial use; this repository does not ship it and you must not
  redistribute it.

**Not investment advice. Past performance does not predict future results.**

### Synthetic example data (not real market history)

The table and charts below are produced from `market_demo/data/sample_spy_qqq_1d.csv`
(generated GBM, fixed seed). They illustrate that the same rules behave
differently in different windows. They say nothing about how the signals would
have done on real SPY or QQQ. Each chart is labelled "SYNTHETIC DATA".

| Window (synthetic dates) | Combo total / max DD | Buy & hold 50/50 total / max DD |
|---|---:|---:|
| Early (2018-07-02 to 2019-12-31) | +2.9% / −3.9% | +1.3% / −24.2% |
| Mid (2020-07-01 to 2022-06-30) | +15.8% / −4.1% | +40.8% / −7.7% |
| Late (2023-01-02 to 2024-12-31) | +1.4% / −14.3% | +13.0% / −25.0% |

![Synthetic example: early window equity curve](docs/synthetic-examples/syn_early.png)

![Synthetic example: late window equity curve](docs/synthetic-examples/syn_late.png)

More charts and a short note are in [docs/synthetic-examples/](docs/synthetic-examples/). Full figures, including the mid window and the un-windowed sample, are in [HEADLINE_STATS.md](HEADLINE_STATS.md).

## Data sources and terms (checked Dec 4, 2026)

* **Shipped sample data** is synthetic, generated with a fixed seed, and
  carries no third-party terms.
* **Optional live: Yahoo Finance chart endpoint (keyless).** This is the
  unofficial endpoint that yfinance uses. yfinance's README says the Yahoo
  Finance API "is intended for personal use only" and points to Yahoo's
  terms (https://github.com/ranaroussi/yfinance,
  https://legal.yahoo.com/us/en/yahoo/terms/otos/index.html). It is
  unofficial, so it can change or rate-limit at any time. Use it only for
  personal, non-commercial use, and don't redistribute the data. This
  repository does not ship Yahoo-sourced price files.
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
