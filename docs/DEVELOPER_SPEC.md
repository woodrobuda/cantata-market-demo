# Developer specification

Copyright 2026 Roy Woods. Apache-2.0.

**Analysis only. Not investment advice. Never trades. No brokerage or order endpoints.**

## Layout

| Path | Role |
|---|---|
| `market_demo/` | Frozen Python reference library, data, and static front end |
| `tests/` | Frozen Python tests |
| `rust/` | Rust workspace (`market_demo` crate + `parity` harness) |
| `rust/golden/` | Deterministic outputs from the frozen Python reference |
| `market_demo/static/` | Existing HTML/JS/CSS served by both implementations |

Python library and test paths are frozen at `e37277fe23f939e68c296162e4402f92d3b020d0`. CI checks `git diff --quiet <sha> HEAD -- market_demo tests` with `fetch-depth: 0`.

## Rust crates

- `market_demo`: CLI (`clap`), CSV replay, read-only live polling (`reqwest`), glyph engine, Cantata `.wk` execution, backtest/regimes, `axum` server.
- `parity`: `--check` compares golden Python JSON/text with the Rust port. Target: 0 gap / 0 fail.

Optional `--features ai` adds advisory MCP read tools, a local chat page, backtest explanation, regime summary, and replay comparison. Runtime gate: `CANTATA_AI_ENABLED=1`. Default is off.

## Data contract

CSV header, exact: `timestamp,symbol,open,high,low,close,volume`.

Named datasets: `sample` → `sample_spy_qqq_1m.csv`, `sample_1d` → `sample_spy_qqq_1d.csv`. Both are synthetic.

`ALLOWED_HOSTS`: `query1.finance.yahoo.com`, `data.alpaca.markets`. HTTPS GET only.

## Engine notes

- One Cantata dataflow pass per tick (`reset` of ports, glyph state kept).
- SMA/EMA/vol/corr/spread match the Python glyphs.
- Backtest: signal on close, fill at next open, whole shares, cost model, 5% band.
- Equity curve values use Python-compatible `round(x, 2)` (half to even on the decimal expansion).

## HTTP

Binds `127.0.0.1`. Serves the existing static files.

| Path | Mode |
|---|---|
| `/`, `/app.js`, `/api/state` | replay / live |
| `/api/events` | SSE snapshot of the same state |
| `/`, `/backtest.js`, `/api/backtest` | backtest |
| `/ai`, `/api/ai/*` | advisory AI, only with `--features ai` and the env gate |

## Tests and CI

Python: 3.11, 3.12, 3.13, offline pytest on synthetic fixtures.

Rust: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --all-features`, `parity --check`, `cargo audit`, `cargo deny check`, `pip-audit`.

CI test bodies do not call live market-data hosts.

## Licenses

Project: Apache-2.0. Rust dependencies must be OSI-approved (see `rust/deny.toml`).
