// Copyright 2026 Roy Woods
//! Locate the repository root so the Rust port can reuse the shipped Python
//! data files and the existing static front end without copying them.

use crate::error::{Error, Result};
use std::path::{Path, PathBuf};

pub fn repo_root() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("CANTATA_MARKET_ROOT") {
        let pb = PathBuf::from(p);
        if pb.join("market_demo/data").is_dir() {
            return Ok(pb);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.to_path_buf());
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    for start in candidates {
        let mut cur = start;
        for _ in 0..8 {
            if cur.join("market_demo/data/sample_spy_qqq_1d.csv").is_file() {
                return Ok(cur);
            }
            if !cur.pop() {
                break;
            }
        }
    }
    Err(Error::msg(
        "cannot find repository root (expected market_demo/data). Set CANTATA_MARKET_ROOT.",
    ))
}

pub fn data_dir() -> Result<PathBuf> {
    Ok(repo_root()?.join("market_demo/data"))
}

pub fn static_dir() -> Result<PathBuf> {
    Ok(repo_root()?.join("market_demo/static"))
}

pub fn market_workspace() -> Result<PathBuf> {
    Ok(data_dir()?.join("market_stream.wk"))
}

pub fn backtest_workspace() -> Result<PathBuf> {
    Ok(data_dir()?.join("backtest_stream.wk"))
}

pub fn named_dataset(name: &str) -> Result<Option<PathBuf>> {
    let dir = data_dir()?;
    Ok(match name {
        "sample" => Some(dir.join("sample_spy_qqq_1m.csv")),
        "sample_1d" => Some(dir.join("sample_spy_qqq_1d.csv")),
        _ => None,
    })
}

pub fn resolve_csv(source: &str) -> Result<PathBuf> {
    if let Some(p) = named_dataset(source)? {
        return Ok(p);
    }
    let path = Path::new(source);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(resolved)
}
