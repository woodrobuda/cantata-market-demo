# Market-regime backtest

> **Past performance does not predict future results. This backtest is a historical simulation for analysis only: it is not investment advice and it places no trades. Simulated results ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, the parameters and the cost assumptions chosen.**

TIMING: the signal is computed on a bar's close and filled at the NEXT bar's open. The final bar's signal is never traded.
Analysis only: this tool never places orders. Parameters were **not** tuned per regime: every window uses the same defaults (EMA20 / SMA50, 15% target vol, z-entry 2 / exit 0.5 / stop 4, $0.005/share with a $1 minimum, 2 bp adverse slippage, 0.2 bp sell fees, 25 bp/yr borrow, cash earns 0%, whole shares, 5% rebalance band). Warm-up is 126 trading days (~6 months) before each window so the averages and the z-score are formed; statistics are measured only inside the window, starting from $100,000.
Time in market = share of window days with any open position. Avg exposure = average |position| / equity.

**DATA: SYNTHETIC SAMPLE. These are generated prices, not SPY or QQQ history, so the numbers illustrate the method only and say nothing about how the signals would have done on the real funds.**

Data: synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)

## Combined snapshot (combo vs MA vs pairs vs buy & hold 50/50)

| Regime | Strategy | Total return | Ann. return | Max drawdown | Sharpe | Win rate | Trades | Time in market | Avg exposure |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Synthetic early window (2018-07-02 to 2019-12-31) | 50/50 MA + pairs | +2.9% | +1.9% | -3.9% | 0.45 | 62% | 49 | 79% | 32% |
|  | MA crossover + vol-adjusted size | +8.3% | +5.4% | -6.9% | 0.67 | 56% | 30 | 74% | 58% |
|  | SPY/QQQ pairs (z-score) | -1.8% | -1.2% | -8.0% | -0.23 | 50% | 31 | 54% | 54% |
|  | Buy & hold 50/50 | +1.3% | +0.8% | -24.2% | 0.13 | n/a | 2 | 100% | 100% |
|  | Buy & hold SPY | -10.2% | -6.9% | -24.4% | -0.46 | n/a | 1 | 100% | 100% |
|  | Buy & hold QQQ | +12.6% | +8.2% | -26.3% | 0.57 | n/a | 1 | 100% | 100% |
| Synthetic mid window (2020-07-01 to 2022-06-30) | 50/50 MA + pairs | +15.8% | +7.6% | -4.1% | 1.59 | 50% | 60 | 85% | 37% |
|  | MA crossover + vol-adjusted size | +27.2% | +12.8% | -8.8% | 1.38 | 55% | 27 | 75% | 65% |
|  | SPY/QQQ pairs (z-score) | +4.2% | +2.1% | -4.6% | 0.65 | 55% | 43 | 43% | 43% |
|  | Buy & hold 50/50 | +40.8% | +18.7% | -7.7% | 1.55 | n/a | 2 | 100% | 100% |
|  | Buy & hold SPY | +35.4% | +16.4% | -8.1% | 1.37 | n/a | 1 | 100% | 100% |
|  | Buy & hold QQQ | +46.1% | +20.9% | -10.6% | 1.50 | n/a | 1 | 100% | 100% |
| Synthetic late window (2023-01-02 to 2024-12-31) | 50/50 MA + pairs | +1.4% | +0.7% | -14.3% | 0.14 | 61% | 71 | 89% | 40% |
|  | MA crossover + vol-adjusted size | +6.9% | +3.4% | -17.8% | 0.36 | 67% | 43 | 72% | 59% |
|  | SPY/QQQ pairs (z-score) | -3.0% | -1.5% | -10.3% | -0.25 | 55% | 46 | 53% | 53% |
|  | Buy & hold 50/50 | +13.0% | +6.3% | -25.0% | 0.41 | n/a | 2 | 100% | 99% |
|  | Buy & hold SPY | +13.3% | +6.5% | -22.1% | 0.42 | n/a | 1 | 100% | 100% |
|  | Buy & hold QQQ | +12.7% | +6.2% | -29.9% | 0.38 | n/a | 1 | 100% | 100% |

## Per regime

### Synthetic early window

2018-07-01 to 2019-12-31 (measured 2018-07-02 to 2019-12-31, 392 daily bars). Warm-up: 126 bars starting 2018-01-05.

Why this window: First slice of the shipped synthetic sample after a full warm-up.

![Equity curve: Synthetic early window](syn_early.png)

### Synthetic mid window

2020-07-01 to 2022-06-30 (measured 2020-07-01 to 2022-06-30, 522 daily bars). Warm-up: 126 bars starting 2020-01-07.

Why this window: Middle slice of the shipped synthetic sample.

![Equity curve: Synthetic mid window](syn_mid.png)

### Synthetic late window

2023-01-01 to 2024-12-31 (measured 2023-01-02 to 2024-12-31, 522 daily bars). Warm-up: 126 bars starting 2022-07-08.

Why this window: Late slice of the shipped synthetic sample.

![Equity curve: Synthetic late window](syn_late.png)

---

Past performance does not predict future results. This backtest is a historical simulation for analysis only: it is not investment advice and it places no trades. Simulated results ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, the parameters and the cost assumptions chosen.
