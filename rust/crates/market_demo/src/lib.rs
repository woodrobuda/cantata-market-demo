// Copyright 2026 Roy Woods
//! SPY/QQQ stream-analysis demo. Analysis and alerts only.
//! This crate contains no trading or order code.

pub mod backtest;
pub mod cli;
pub mod error;
pub mod feeds;
pub mod glyphs;
pub mod paths;
pub mod regimes;
pub mod round;
pub mod server;
pub mod symbols;
pub mod workspace;

#[cfg(feature = "ai")]
pub mod ai;

pub fn ai_gate() -> bool {
    #[cfg(feature = "ai")]
    {
        crate::ai::ai_runtime_enabled()
    }
    #[cfg(not(feature = "ai"))]
    {
        false
    }
}

pub const VERSION: &str = "0.1.0";
