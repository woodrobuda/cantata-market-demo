# Parity report

Copyright 2026 Roy Woods. Apache-2.0.

**Analysis only. Not investment advice. Never trades.**

Frozen Python `source_commit`: `e37277fe23f939e68c296162e4402f92d3b020d0`.

CI verifies the Python library and tests with:

```bash
git diff --quiet e37277fe23f939e68c296162e4402f92d3b020d0 HEAD -- market_demo tests
```

(`fetch-depth: 0`. The check compares those paths, not `HEAD == <sha>`.)

## Harness

```bash
python rust/parity/generate_golden.py
cd rust && cargo run -p parity -- --check
```

`--check` compares:

1. Full offline replay snapshot (`--replay sample`)
2. Full synthetic daily backtest JSON and text report (`--backtest sample`)
3. Synthetic regime bundle (`--regimes sample`)

Floats compare within 1e-8 absolute or 1e-9 relative. Integers, strings, and structure must match exactly.

## Result (local run on this branch)

| Surface | Gap | Fail |
|---|---:|---:|
| Replay snapshot | 0 | 0 |
| Backtest JSON + report | 0 | 0 |
| Regime bundle | 0 | 0 |
| **Total** | **0** | **0** |

Headline synthetic backtest (combo): total return +28.55%, max drawdown −14.31%, Sharpe 0.65, 261 fills. These figures match the frozen Python reference and [HEADLINE_STATS.md](../HEADLINE_STATS.md). They are generated prices, not real SPY/QQQ history.

## Test counts

| Suite | Count |
|---|---|
| Python pytest | 60 passed, 1 skipped |
| Rust `cargo test --workspace --all-features` | 52 passed |

## Known differences that do not affect `--check`

- The Rust CLI uses `clap`; error text can differ from `argparse`, while exit status stays non-zero.
- Regime PNG rendering via headless Chrome is best-effort in Python; the Rust CLI writes SVG/HTML and reports `0 PNGs` when Chrome is unused.
- Optional AI routes exist only in the Rust build with `--features ai` and `CANTATA_AI_ENABLED=1`.

**Past performance does not predict future results.**
