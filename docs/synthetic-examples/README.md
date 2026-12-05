# Synthetic example charts

Copyright 2026 Roy Woods

**SYNTHETIC EXAMPLE DATA.** These charts are produced from
`market_demo/data/sample_spy_qqq_1d.csv`, a generated price series (fixed seed,
regime-switching GBM plus a mean-reverting SPY/QQQ spread). They are not real
SPY or QQQ history and are not derived from Yahoo Finance or any other
market-data provider. They illustrate the `--regimes sample` runner only, and
they say nothing about how the signals would have done on the real funds.

Reproduce offline:

```bash
.venv/bin/python -m market_demo --regimes sample --report DIR
```

Past performance does not predict future results. This is not investment advice.
The demo is for analysis only and places no trades.
