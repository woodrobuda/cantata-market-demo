// Copyright 2026 Roy Woods
//! Symbol allowlist. Every symbol entering the demo is checked here.

use crate::error::{Error, Result};
use std::collections::BTreeSet;

pub const ALLOWED_SYMBOLS: &[&str] = &["QQQ", "SPY"];

pub fn allowed_set() -> BTreeSet<&'static str> {
    ALLOWED_SYMBOLS.iter().copied().collect()
}

pub fn validate_symbol(sym: &str) -> Result<String> {
    let s = sym.trim().to_uppercase();
    if !ALLOWED_SYMBOLS.contains(&s.as_str()) {
        let shown: String = s.chars().take(12).collect();
        return Err(Error::msg(format!("symbol not in allowlist: {shown:?}")));
    }
    Ok(s)
}

pub fn validate_symbols<I, S>(syms: I) -> Result<Vec<String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Vec::new();
    for s in syms {
        let v = validate_symbol(s.as_ref())?;
        if !out.iter().any(|x| x == &v) {
            out.push(v);
        }
    }
    if out.is_empty() {
        return Err(Error::msg("at least one symbol is required"));
    }
    Ok(out)
}
