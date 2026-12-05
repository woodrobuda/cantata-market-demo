# Backtest headline stats

> **Past performance does not predict future results. This backtest is a historical simulation for analysis only: it is not investment advice and it places no trades. Simulated results ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, the parameters and the cost assumptions chosen.**

TIMING: the signal is computed on a bar's close and filled at the NEXT bar's open. The final bar's signal is never traded.  Analysis only: this tool never places orders.

Reproduce: `.venv/bin/python -m market_demo --backtest sample --no-server` (offline) or
`--backtest yfinance --years 10` (downloads daily history). Start capital $100,000; costs: $0.005/share
(min $1/order), 2 bp adverse slippage per fill, 0.2 bp sell fees, 25 bp/yr borrow on shorts, cash earns 0%,
whole shares, rebalances under 5% of equity skipped. Turnover = traded notional (buys + sells) / average equity / years.
Win rate = share of closed round trips (flat to flat) with positive PnL net of fill costs.

Equity-curve, drawdown and the trade list are drawn by the local chart page: `.venv/bin/python -m market_demo --backtest sample` (http://127.0.0.1:8765/).

## 1. Shipped sample (SYNTHETIC prices, 2018-01-02 to 2025-09-01, 2,000 daily bars)

DATA: SYNTHETIC SAMPLE. These are generated prices, not SPY or QQQ history, so the numbers illustrate the method only and say nothing about how the signals would have done on the real funds.
The sample is also built with a mean-reverting SPY/QQQ spread, so the pairs sleeve has something to find by construction.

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

## 2. Real history, run locally on 2026-12-04 (Yahoo daily, total-return adjusted, 2016-11-28 to 2026-12-03, 2,518 bars)

Not reproducible offline from this repo: the data is Yahoo's, personal use only, not redistributed, and is
not committed (`backtest_cache/` is git-ignored).  Reproduce with `--backtest yfinance --years 10`.

| |50/50 MA + pairs|MA crossover + vol sizing|SPY/QQQ pairs|B&H 50/50|B&H SPY|B&H QQQ|
|---|---:|---:|---:|---:|---:|---:|
|Total return|+55.1%|+120.5%|-2.0%|+398.5%|+291.9%|+505.7%|
|Annualized return|+4.48%|+8.22%|-0.21%|+17.40%|+14.62%|+19.71%|
|Max drawdown|-11.0%|-18.2%|-10.5%|-30.7%|-33.7%|-35.1%|
|Sharpe (rf=0)|0.85|0.80|-0.04|0.88|0.85|0.90|
|Win rate (round trips)|52.7%|59.6%|54.7%|n/a|n/a|n/a|
|Trades (fills)|321|235|207|2|1|1|
|Turnover / yr (x equity)|6.47x|4.81x|8.87x|0.04x|0.05x|0.03x|
|Avg exposure|41%|65%|47%|100%|100%|100%|
|Costs paid (USD)|2,174|1,839|2,627|24|23|24|

**Reading it:** the signals cut drawdowns (about -11% for MA+pairs against about -31% for buy & hold) but gave up most of the return, because
the strategy was invested only part of the time (average exposure about 40%) in a long bull market, and cash earns nothing in this model.
Sharpe is roughly equal to buy & hold, not better. Costs are small (about $2k on $100k over 10 years).
Numbers depend on the parameters (EMA20/SMA50, 15% target vol, z-entry 2) and were not tuned; tuning on past data would overfit.

**Past performance does not predict future results. This backtest is a historical simulation for analysis only: it is not investment advice and it places no trades. Simulated results ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, the parameters and the cost assumptions chosen.**
