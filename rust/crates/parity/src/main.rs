// Copyright 2026 Roy Woods
//! Cross-language differential parity harness.
//! `--check` compares the frozen Python golden outputs with the Rust port.

use anyhow::{bail, Context, Result};
use clap::Parser;
use market_demo::backtest::{format_report, load_daily_ticks, run_backtest, BacktestConfig};
use market_demo::feeds::{default_symbols, ReplayFeed};
use market_demo::paths::repo_root;
use market_demo::regimes::{run_regimes, sample_regimes};
use market_demo::workspace::StreamPipeline;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
struct Args {
    /// Compare golden Python outputs with the Rust port. Exit 0 only on 0 gap / 0 fail.
    #[arg(long)]
    check: bool,
    /// Directory of golden JSON files produced from the frozen Python reference.
    #[arg(long)]
    golden: Option<PathBuf>,
}

fn golden_dir(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p);
    }
    Ok(repo_root()?.join("rust/golden"))
}

fn load_json(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    Ok(serde_json::from_str(&text)?)
}

#[derive(Default)]
struct Diff {
    gap: usize,
    fail: usize,
    notes: Vec<String>,
}

fn close(a: f64, b: f64) -> bool {
    if a == b {
        return true;
    }
    let scale = a.abs().max(b.abs()).max(1.0);
    (a - b).abs() <= 1e-9 * scale || (a - b).abs() <= 1e-8
}

fn diff_value(path: &str, a: &Value, b: &Value, d: &mut Diff) {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let xf = x.as_f64().unwrap_or(f64::NAN);
            let yf = y.as_f64().unwrap_or(f64::NAN);
            if x.is_i64() && y.is_i64() {
                if x.as_i64() != y.as_i64() {
                    d.fail += 1;
                    d.notes.push(format!("{path}: {x} != {y}"));
                }
            } else if !close(xf, yf) {
                d.fail += 1;
                d.notes.push(format!("{path}: {xf} != {yf}"));
            }
        }
        (Value::String(x), Value::String(y)) => {
            if x != y {
                d.fail += 1;
                d.notes.push(format!("{path}: string mismatch"));
            }
        }
        (Value::Bool(x), Value::Bool(y)) => {
            if x != y {
                d.fail += 1;
                d.notes.push(format!("{path}: {x} != {y}"));
            }
        }
        (Value::Null, Value::Null) => {}
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                d.fail += 1;
                d.notes
                    .push(format!("{path}: array len {} != {}", x.len(), y.len()));
                return;
            }
            for (i, (xa, yb)) in x.iter().zip(y.iter()).enumerate() {
                diff_value(&format!("{path}[{i}]"), xa, yb, d);
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys() {
                if !y.contains_key(k) {
                    d.gap += 1;
                    d.notes.push(format!("{path}.{k}: missing in rust"));
                }
            }
            for k in y.keys() {
                if !x.contains_key(k) {
                    d.gap += 1;
                    d.notes.push(format!("{path}.{k}: extra in rust"));
                }
            }
            for (k, xv) in x {
                if let Some(yv) = y.get(k) {
                    diff_value(&format!("{path}.{k}"), xv, yv, d);
                }
            }
        }
        _ => {
            d.fail += 1;
            d.notes
                .push(format!("{path}: type mismatch {a:?} vs {b:?}"));
        }
    }
}

fn rust_replay() -> Result<Value> {
    let feed = ReplayFeed::open("sample", &default_symbols())?;
    let mut pipe = StreamPipeline::open(&market_demo::paths::market_workspace()?)?;
    pipe.run_replay(&feed.ticks, 0.0, None, |_| {}, || false)?;
    Ok(pipe.chart_snapshot())
}

fn rust_backtest() -> Result<Value> {
    let ticks = load_daily_ticks("sample_1d", &default_symbols())?;
    run_backtest(
        &ticks,
        &BacktestConfig::default(),
        "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)",
        true,
        None,
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))
}

fn rust_regimes() -> Result<Value> {
    let ticks = load_daily_ticks("sample_1d", &default_symbols())?;
    run_regimes(
        &ticks,
        &sample_regimes(),
        126,
        &BacktestConfig::default(),
        "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)",
        true,
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))
}

fn check(golden: &Path) -> Result<()> {
    let mut d = Diff::default();
    let py_replay = load_json(&golden.join("replay_snapshot.json"))?;
    let rs_replay = rust_replay()?;
    diff_value("replay", &py_replay, &rs_replay, &mut d);

    let py_bt = load_json(&golden.join("backtest.json"))?;
    let rs_bt = rust_backtest()?;
    diff_value("backtest", &py_bt, &rs_bt, &mut d);

    let py_report = fs::read_to_string(golden.join("backtest_report.txt")).unwrap_or_default();
    let rs_report = format_report(&rs_bt, Some("combo"));
    if py_report.trim() != rs_report.trim() {
        d.fail += 1;
        d.notes.push("backtest_report.txt mismatch".into());
    }

    let py_rg = load_json(&golden.join("regimes.json"))?;
    let rs_rg = rust_regimes()?;
    // Compare compact stats rather than full nested reports if golden is compact.
    if py_rg
        .get("regimes")
        .and_then(|v| v.as_array())
        .map(|a| a.first().and_then(|r| r.get("result")).is_some())
        .unwrap_or(false)
    {
        diff_value("regimes", &py_rg, &rs_rg, &mut d);
    } else {
        let rs_compact = compact_regimes(&rs_rg);
        diff_value("regimes", &py_rg, &rs_compact, &mut d);
    }

    println!("parity gap={} fail={}", d.gap, d.fail);
    for n in d.notes.iter().take(40) {
        println!("  {n}");
    }
    if d.gap != 0 || d.fail != 0 {
        bail!("parity check failed: gap={} fail={}", d.gap, d.fail);
    }
    println!("parity --check: 0 gap / 0 fail");
    Ok(())
}

fn compact_regimes(bundle: &Value) -> Value {
    let mut regimes = Vec::new();
    if let Some(runs) = bundle["regimes"].as_array() {
        for r in runs {
            regimes.push(serde_json::json!({
                "spec": r["spec"],
                "stats": r["result"]["stats"],
                "window": r["result"]["window"],
                "first": r["first_window_date"],
                "last": r["last_window_date"],
                "warmup": r["warmup_bars_used"],
            }));
        }
    }
    serde_json::json!({
        "gaps": bundle["gaps"],
        "disclaimer": bundle["disclaimer"],
        "lookahead_note": bundle["lookahead_note"],
        "synthetic": bundle["synthetic"],
        "synthetic_note": bundle["synthetic_note"],
        "data_label": bundle["data_label"],
        "warmup_bars": bundle["warmup_bars"],
        "config": bundle["config"],
        "labels": bundle["labels"],
        "regime_ids": bundle["regimes"].as_array().map(|a| a.iter().map(|r| r["spec"]["id"].clone()).collect::<Vec<_>>()).unwrap_or_default(),
        "n": bundle["regimes"].as_array().map(|a| a.len()).unwrap_or(0),
        "regimes": regimes,
    })
}

fn main() -> Result<()> {
    let args = Args::parse();
    let golden = golden_dir(args.golden)?;
    if args.check {
        check(&golden)?;
    } else {
        println!("golden dir: {}", golden.display());
        println!("re-run with --check to compare Python goldens against the Rust port");
    }
    Ok(())
}
