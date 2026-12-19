// Copyright 2026 Roy Woods
//! Read-only MCP stdio server. Requires `--features ai` and CANTATA_AI_ENABLED=1.
//! Analysis only; not investment advice; never trades.

fn main() {
    if let Err(e) = market_demo::ai::run_mcp_stdio() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
