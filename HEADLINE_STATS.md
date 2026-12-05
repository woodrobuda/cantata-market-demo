# Backtest headline stats

Copyright 2026 Roy Woods

> **Past performance does not predict future results. This backtest is a historical simulation for analysis only: it is not investment advice and it places no trades. Simulated results ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, the parameters and the cost assumptions chosen.**

TIMING: the signal is computed on a bar's close and filled at the NEXT bar's open. The final bar's signal is never traded. Analysis only: this tool never places orders.

**DATA: SYNTHETIC SAMPLE.** Every number and chart in this file is produced from the shipped generated series (`market_demo/data/sample_spy_qqq_1d.csv`, fixed seed). These are not real SPY or QQQ prices and are not derived from Yahoo Finance or any other market-data provider. They illustrate the method only and say nothing about how the signals would have done on the real funds. The daily sample is also built with a mean-reverting SPY/QQQ spread, so the pairs sleeve has something to find by construction; that is not evidence of a real edge.

Reproduce offline: `.venv/bin/python -m market_demo --backtest sample --no-server` or
`.venv/bin/python -m market_demo --regimes sample --report DIR`.
Start capital $100,000; costs: $0.005/share (min $1/order), 2 bp adverse slippage per fill,
0.2 bp sell fees, 25 bp/yr borrow on shorts, cash earns 0%, whole shares, rebalances under
5% of equity skipped. Turnover = traded notional (buys + sells) / average equity / years.
Win rate = share of closed round trips (flat to flat) with positive PnL net of fill costs.
Optional `--backtest yfinance` / `--regimes yfinance` can download daily history on your
own machine for personal use; that data is not shipped and must not be redistributed
(`backtest_cache/` is gitignored).

The local chart page (`.venv/bin/python -m market_demo --backtest sample`, http://127.0.0.1:8765/)
draws the equity curve, drawdown and trade list.

## Full shipped sample (synthetic prices, 2018-01-02 to 2025-09-01, 2,000 daily bars)

| |50/50 MA + pairs|MA crossover + vol sizing|SPY/QQQ pairs|B&H 50/50|B&H SPY|B&H QQQ|
|---|---:|---:|---:|---:|---:|---:|
|Total return|+28.6%|+60.8%|+1.7%|+116.2%|+92.2%|+140.3%|
|Annualized return|+3.33%|+6.40%|+0.23%|+10.59%|+8.90%|+12.12%|
|Max drawdown|-14.3%|-17.8%|-10.7%|-25.5%|-24.4%|-29.9%|
|Sharpe (rf=0)|0.65|0.69|0.07|0.73|0.63|0.73|
|Win rate (round trips)|55.4%|58.7%|51.4%|n/a|n/a|n/a|
|Trades (fills)|261|157|161|2|1|1|
|Turnover / yr (x equity)|7.60x|5.92x|9.76x|0.08x|0.09x|0.08x|
|Avg exposure|35%|59%|46%|100%|100%|100%|
|Costs paid (USD)|1,756|1,434|2,245|23|22|23|

## Synthetic regime slices (same generated series, windowed)

`--regimes sample` cuts the shipped synthetic series into three windows, with a 126-trading-day warm-up before each window so the averages and z-score are formed. Statistics are measured only inside the window. Parameters are not tuned per window. These slices use the sample's fake calendar dates; they are not the real 2008 / 2020 / 2022 regimes (those require `--regimes yfinance` on your machine).

| Window (synthetic dates) | Strategy | Total return | Ann. return | Max drawdown | Sharpe | Time in market |
|---|---|---:|---:|---:|---:|---:|
| Early (2018-07-02 to 2019-12-31) | Combo | +2.9% | +1.9% | −3.9% | 0.45 | 79% |
|  | Buy & hold 50/50 | +1.3% | +0.8% | −24.2% | 0.13 | 100% |
| Mid (2020-07-01 to 2022-06-30) | Combo | +15.8% | +7.6% | −4.1% | 1.59 | 85% |
|  | Buy & hold 50/50 | +40.8% | +18.7% | −7.7% | 1.55 | 100% |
| Late (2023-01-02 to 2024-12-31) | Combo | +1.4% | +0.7% | −14.3% | 0.14 | 89% |
|  | Buy & hold 50/50 | +13.0% | +6.3% | −25.0% | 0.41 | 100% |

Equity-curve charts, labelled "SYNTHETIC DATA", are in [docs/synthetic-examples/](docs/synthetic-examples/).

In the early slice the strategy cut a deep drawdown and slightly beat a nearly flat buy-and-hold; in the mid and late slices it lagged a rising (or noisily rising) buy-and-hold while still showing smaller drawdowns. That is the same variability the runner is meant to show, on generated data only.

**Past performance does not predict future results. This backtest is a historical simulation for analysis only: it is not investment advice and it places no trades. Simulated results ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, the parameters and the cost assumptions chosen.**
