# Security scan

Copyright 2026 Roy Woods. Apache-2.0.

**Analysis only. Not investment advice. Never trades. No brokerage or order endpoints.**

Live market-data hosts remain allow-listed: `query1.finance.yahoo.com`, `data.alpaca.markets`. CI tests use synthetic CSV fixtures and mocked fetches only.

## Results on this branch

| Tool | Result |
|---|---|
| `cargo audit --file rust/Cargo.lock` | **passed** (exit 0). No vulnerabilities. Two unmaintained warnings: `chrono` 0.4.46 (`RUSTSEC-2026-0543`) and `chrono-tz` 0.10.4 (`RUSTSEC-2026-0555`). No fixed upgrade is published for those advisories. |
| `cargo deny --manifest-path rust/Cargo.toml check` | **passed**. advisories ok, bans ok, licenses ok, sources ok. Duplicate-version warnings only. |
| `pip-audit` (after upgrading pip) | **passed**. No known vulnerabilities in the audited environment. `khoros-cantata-python` is skipped because it is installed from GitHub, not PyPI. |

## Policy

- Rust crates: OSI-approved licenses (Apache-2.0, MIT, BSD, ISC) plus the Unicode-3.0 / BSL-1.0 allowances required by transitive crates. `rust/deny.toml` rejects unknown registries and unknown git sources.
- TLS uses `rustls-tls-native-roots` so the Mozilla `webpki-roots` CDLA data crate is not pulled in.
- No order, brokerage, or account endpoints.
- Chart server binds to localhost.
- AI features are advisory, read-only, and off by default.

Vulnerable pins found on the first scan (`serde_json` 1.0.135, `url` 2.5.4, `tokio` 1.42.0, `anyhow` 1.0.95) were upgraded before this report.
