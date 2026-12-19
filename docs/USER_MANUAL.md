# User manual

Copyright 2026 Roy Woods. Licensed under Apache-2.0. See [LICENSE](../LICENSE) and [NOTICE](../NOTICE).

**Not investment advice.** This demo is for analysis and illustration only. It does not place, route, or recommend trades, and it contains no brokerage or order code. **Past performance does not predict future results.** Simulated results ignore taxes, changing liquidity, and real-world behaviour.

The Python implementation remains the reference. The Rust port lives in `rust/` and reuses the same synthetic CSV fixtures and the same static chart pages.

## Who this is for

| Role | Typical workflow |
|---|---|
| Individual analyst (personal use) | Replay the synthetic sample, read alerts, run an offline backtest, optionally poll a personal read-only market-data feed. |
| Reviewer / auditor | Run offline tests, compare Python and Rust reports, confirm allow-listed hosts and disclaimers. |
| Developer | Build the Rust workspace, run `cargo test`, run the parity harness. |
| Facilitator of a study group | Walk through `--replay sample` and `--backtest sample` on synthetic data only. |

Live Yahoo and Alpaca feeds are **personal, non-commercial, read-only** market-data access. This repository does not ship Yahoo- or Alpaca-sourced prices. Do not redistribute downloaded bars. Keys stay in the environment.

Allowed live hosts: `query1.finance.yahoo.com`, `data.alpaca.markets`. Only SPY and QQQ are accepted. The chart server binds to `127.0.0.1` only.

## Setup

Python reference:

```bash
python3 -m venv .venv
.venv/bin/pip install pytest numpy
.venv/bin/pip install "khoros-cantata-python @ git+https://github.com/woodrobuda/khoros-cantata-python.git"
.venv/bin/python -m pytest -q
```

Rust port:

```bash
cd rust
cargo build --release
cargo test --workspace --all-features
cargo run -p parity -- --check
```

## Offline replay (synthetic 1-minute sample)

```bash
.venv/bin/python -m market_demo --replay sample
./rust/target/release/market_demo --replay sample --speed 0 --no-server
```

The chart is served at `http://127.0.0.1:8765/` unless `--no-server` is set. Analysis and alerts only.

## Offline backtest and regimes (synthetic daily sample)

```bash
.venv/bin/python -m market_demo --backtest sample --no-server
./rust/target/release/market_demo --backtest sample --no-server --report out/
./rust/target/release/market_demo --regimes sample --report out/regimes
```

Signals are computed on a bar's close and filled at the **next** bar's open. The last bar's signal is never traded. Costs default to $0.005/share (min $1/order), 2 bp adverse slippage, 0.2 bp sell fees, 25 bp/yr borrow on shorts.

`--regimes sample` slices the shipped synthetic daily series. It does **not** replay 2008, 2020, or 2022.

## Optional live / downloaded history (personal use)

```bash
.venv/bin/python -m market_demo --live
ALPACA_API_KEY_ID=... ALPACA_API_SECRET_KEY=... ./rust/target/release/market_demo --live --feed alpaca
```

These commands call market-data endpoints only. There is no brokerage or order endpoint.

## Optional advisory AI (off by default)

Compile with `--features ai` and set `CANTATA_AI_ENABLED=1`. The assistant is strictly advisory and read-only. A human approves any change. It never trades.

```bash
cd rust
cargo build --features ai
CANTATA_AI_ENABLED=1 ./target/debug/market_demo --replay sample --hold
# open http://127.0.0.1:8765/ai
CANTATA_AI_ENABLED=1 ./target/debug/market_demo_mcp
```

Optional OpenAI-compatible backend: `CANTATA_AI_BASE_URL`, `CANTATA_AI_MODEL`, `CANTATA_AI_API_KEY`. Local models are supported. Without a backend the assistant still returns deterministic advisory text from the offline fixtures.

## Use cases

1. **Analyst, offline session.** Replay `sample`, watch MA crossover and vol-spike alerts, stop. No network.
2. **Analyst, synthetic backtest.** Run `--backtest sample --no-server`, read the disclaimer, compare combo vs buy-and-hold on generated prices only.
3. **Reviewer.** Run Python tests, Rust tests, and `parity --check`. Confirm `ALLOWED_HOSTS` and that Python sources still match the frozen commit.
4. **Personal live watch.** Poll Yahoo or Alpaca IEX bars for SPY/QQQ on your own machine. Do not redistribute the data.
5. **Study group.** Use only synthetic fixtures. State that past performance does not predict future results.

**Not investment advice. Analysis only. Never trades.**
