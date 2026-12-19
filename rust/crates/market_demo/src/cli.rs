// Copyright 2026 Roy Woods
//! CLI matching the Python `python -m market_demo` flags.
//! Analysis and alerts only; never places orders.

use crate::backtest::{
    format_report, load_daily_ticks, run_backtest, BacktestConfig, CostModel, DISCLAIMER,
};
use crate::error::{Error, Result};
use crate::feeds::{
    cache_path, default_symbols, fetch_daily_history, write_csv, AlpacaFeed, ReplayFeed, YahooFeed,
    FIELDS,
};
use crate::paths::{market_workspace, repo_root};
use crate::regimes::{format_summary_md, regimes, run_regimes, sample_regimes, write_charts};
use crate::server::start_server;
use crate::symbols::validate_symbols;
use crate::workspace::StreamPipeline;
use clap::{Parser, ValueEnum};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, ValueEnum)]
enum FeedKind {
    Yahoo,
    Alpaca,
}

#[derive(Clone, Debug, ValueEnum)]
enum StrategyKind {
    Ma,
    Pairs,
    Combo,
}

impl StrategyKind {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Ma => "ma",
            Self::Pairs => "pairs",
            Self::Combo => "combo",
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "market_demo",
    about = "SPY/QQQ stream analysis on a Cantata glyph network (analysis and alerts only)."
)]
pub struct Args {
    #[arg(long, value_name = "NAME_OR_CSV", group = "mode")]
    replay: Option<String>,
    #[arg(long, group = "mode")]
    live: bool,
    #[arg(long, value_name = "SAMPLE_YFINANCE_OR_CSV", group = "mode")]
    backtest: Option<String>,
    #[arg(long, value_name = "SAMPLE_YFINANCE_OR_CSV", group = "mode")]
    regimes: Option<String>,
    #[arg(long, value_enum, default_value = "yahoo")]
    feed: FeedKind,
    #[arg(long, default_value = "SPY,QQQ")]
    symbols: String,
    #[arg(long, default_value_t = 10.0)]
    speed: f64,
    #[arg(long, default_value_t = 60.0)]
    interval: f64,
    #[arg(long)]
    max_ticks: Option<usize>,
    #[arg(long, default_value_t = 8765)]
    port: u16,
    #[arg(long)]
    no_server: bool,
    #[arg(long)]
    hold: bool,
    #[arg(long, value_enum, default_value = "combo")]
    strategy: StrategyKind,
    #[arg(long)]
    years: Option<i64>,
    #[arg(long, default_value_t = 100_000.0)]
    capital: f64,
    #[arg(long, default_value_t = 2.0)]
    slippage_bps: f64,
    #[arg(long, default_value_t = 0.005)]
    commission: f64,
    #[arg(long)]
    report: Option<PathBuf>,
    #[arg(long, default_value = "backtest_cache")]
    cache_dir: PathBuf,
    #[arg(long, default_value_t = 126)]
    warmup_bars: i64,
    #[arg(long)]
    workspace: Option<PathBuf>,
}

fn clap_error(msg: &str) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(2);
}

pub fn run() -> i32 {
    let args = Args::parse();
    match run_with(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

pub fn run_from<I, T>(itr: I) -> Result<i32>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args = Args::try_parse_from(itr).map_err(|e| Error::msg(e.to_string()))?;
    run_with(args)
}

fn run_with(mut a: Args) -> Result<i32> {
    if a.replay.is_none() && !a.live && a.backtest.is_none() && a.regimes.is_none() {
        return Err(Error::msg(
            "one of --replay, --live, --backtest, --regimes is required",
        ));
    }
    let symbols = validate_symbols(a.symbols.split(','))?;
    if !(0.0..=1000.0).contains(&a.speed)
        || a.port == 0 && false
        || a.max_ticks.map(|m| m < 1).unwrap_or(false)
    {
        return Err(Error::msg(
            "speed must be 0-1000, port 1-65535, max-ticks >= 1",
        ));
    }
    if a.backtest.is_some() {
        if a.years.is_none() {
            a.years = Some(10);
        }
        return run_backtest_mode(&a, &symbols);
    }
    if a.regimes.is_some() {
        if a.years.is_none() {
            a.years = Some(20);
        }
        return run_regimes_mode(&a, &symbols);
    }
    run_stream_mode(&a, &symbols)
}

fn both_spy_qqq(symbols: &[String]) -> bool {
    let mut s = symbols.to_vec();
    s.sort();
    s == vec!["QQQ".to_string(), "SPY".to_string()]
}

fn run_backtest_mode(a: &Args, symbols: &[String]) -> Result<i32> {
    if !both_spy_qqq(symbols) {
        return Err(Error::msg("--backtest needs both SPY and QQQ"));
    }
    let years = a.years.unwrap_or(10);
    let (src, synthetic, label) = if a.backtest.as_deref() == Some("yfinance") {
        let rows = fetch_daily_history(&default_symbols(), years, None, None)?;
        fs::create_dir_all(&a.cache_dir)?;
        let src = cache_path(&a.cache_dir, years);
        write_csv(&src, &rows)?;
        println!(
            "downloaded {} daily bars -> {} (personal use only; do not redistribute; re-run offline with --backtest {})",
            rows.len() / 2,
            src.display(),
            src.display()
        );
        (
            src.to_string_lossy().to_string(),
            false,
            format!("Yahoo Finance daily bars, total-return adjusted, {years}y (via the public chart endpoint yfinance uses; personal use only)"),
        )
    } else if a.backtest.as_deref() == Some("sample") {
        (
            "sample_1d".into(),
            true,
            "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)".into(),
        )
    } else {
        let p = a.backtest.clone().unwrap();
        let name = PathBuf::from(&p)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&p)
            .to_string();
        (p, false, format!("CSV file {name}"))
    };
    let cfg = BacktestConfig {
        capital: a.capital,
        strategy: a.strategy.as_str().into(),
        costs: CostModel {
            commission_per_share: a.commission,
            slippage_bps: a.slippage_bps,
            ..CostModel::default()
        },
        ..BacktestConfig::default()
    };
    cfg.validate()?;
    let ticks = load_daily_ticks(&src, symbols)?;
    let result = run_backtest(&ticks, &cfg, &label, synthetic, None)?;
    println!("{}", format_report(&result, Some(a.strategy.as_str())));
    if let Some(out) = &a.report {
        fs::create_dir_all(out)?;
        fs::write(
            out.join("report.txt"),
            format!("{}\n", format_report(&result, Some(a.strategy.as_str()))),
        )?;
        fs::write(out.join("result.json"), serde_json::to_vec(&result)?)?;
        let mut w = csv::Writer::from_path(out.join("equity.csv"))?;
        if let Some(first) = result["equity"].as_array().and_then(|a| a.first()) {
            let preferred = ["ts", "ma", "pairs", "combo", "bh", "spy", "qqq", "ma_gross"];
            let mut keys: Vec<String> = preferred
                .iter()
                .filter(|k| first.get(**k).is_some())
                .map(|k| (*k).to_string())
                .collect();
            if let Some(obj) = first.as_object() {
                for k in obj.keys() {
                    if !keys.iter().any(|x| x == k) {
                        keys.push(k.clone());
                    }
                }
            }
            w.write_record(&keys)?;
            for row in result["equity"].as_array().unwrap() {
                let rec: Vec<String> = keys
                    .iter()
                    .map(|k| match &row[k] {
                        serde_json::Value::Number(n) => n.to_string(),
                        other => other.to_string(),
                    })
                    .collect();
                w.write_record(&rec)?;
            }
        }
        w.flush()?;
        for name in ["ma", "pairs", "combo"] {
            let mut tw = csv::Writer::from_path(out.join(format!("trades_{name}.csv")))?;
            tw.write_record([
                "ts",
                "symbol",
                "side",
                "shares",
                "fill_price",
                "next_open",
                "notional",
                "costs",
                "pnl",
                "position_after",
                "signal_ts",
            ])?;
            if let Some(trs) = result["trades"][name].as_array() {
                for t in trs {
                    tw.write_record([
                        t["ts"].to_string(),
                        t["symbol"].as_str().unwrap_or("").into(),
                        t["side"].as_str().unwrap_or("").into(),
                        t["shares"].to_string(),
                        format!("{:.4}", t["price"].as_f64().unwrap_or(0.0)),
                        format!("{:.4}", t["open"].as_f64().unwrap_or(0.0)),
                        format!("{:.2}", t["notional"].as_f64().unwrap_or(0.0)),
                        format!("{:.2}", t["costs"].as_f64().unwrap_or(0.0)),
                        format!("{:.2}", t["pnl"].as_f64().unwrap_or(0.0)),
                        t["position_after"].to_string(),
                        t["signal_ts"].to_string(),
                    ])?;
                }
            }
            tw.flush()?;
        }
        println!("report written to {}", out.display());
    }
    if !a.no_server {
        let srv = start_server(Box::new(|| json!({})), a.port, "backtest", Some(result))?;
        println!(
            "backtest chart: http://127.0.0.1:{}/  (Ctrl-C to stop)",
            srv.addr.port()
        );
        wait_ctrl_c();
        srv.shutdown();
    }
    let _ = FIELDS;
    let _ = DISCLAIMER;
    Ok(0)
}

fn run_regimes_mode(a: &Args, symbols: &[String]) -> Result<i32> {
    if !both_spy_qqq(symbols) {
        return Err(Error::msg("--regimes needs both SPY and QQQ"));
    }
    if !(0..=500).contains(&a.warmup_bars) {
        return Err(Error::msg("--warmup-bars must be between 0 and 500"));
    }
    let years = a.years.unwrap_or(20);
    let (src, synthetic, label, specs) = if a.regimes.as_deref() == Some("yfinance") {
        let rows = fetch_daily_history(&default_symbols(), years, None, None)?;
        fs::create_dir_all(&a.cache_dir)?;
        let src = cache_path(&a.cache_dir, years);
        write_csv(&src, &rows)?;
        println!(
            "downloaded {} daily bars -> {} (personal use only; do not redistribute; re-run offline with --regimes {})",
            rows.len() / 2,
            src.display(),
            src.display()
        );
        (
            src.to_string_lossy().to_string(),
            false,
            format!("Yahoo Finance daily bars, total-return adjusted, {years}y (via the public chart endpoint yfinance uses; personal use only)"),
            regimes(),
        )
    } else if a.regimes.as_deref() == Some("sample") {
        (
            "sample_1d".into(),
            true,
            "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)".into(),
            sample_regimes(),
        )
    } else {
        let p = a.regimes.clone().unwrap();
        let name = PathBuf::from(&p)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&p)
            .to_string();
        (p, false, format!("CSV file {name}"), regimes())
    };
    let cfg = BacktestConfig {
        capital: a.capital,
        strategy: a.strategy.as_str().into(),
        costs: CostModel {
            commission_per_share: a.commission,
            slippage_bps: a.slippage_bps,
            ..CostModel::default()
        },
        ..BacktestConfig::default()
    };
    let ticks = load_daily_ticks(&src, symbols)?;
    let bundle = run_regimes(&ticks, &specs, a.warmup_bars, &cfg, &label, synthetic)?;
    let runs = bundle["regimes"].as_array().cloned().unwrap_or_default();
    let gaps = bundle["gaps"].as_array().cloned().unwrap_or_default();
    if runs.is_empty() && !gaps.is_empty() {
        for g in &gaps {
            println!(
                "gap: {}: {}",
                g["title"].as_str().unwrap_or(""),
                g["reason"].as_str().unwrap_or("")
            );
        }
        return Err(Error::msg("no regime window had enough data"));
    }
    for run in &runs {
        println!("{}", "=".repeat(72));
        println!(
            "{}  ({} to {}, warm-up {} bars)",
            run["spec"]["title"].as_str().unwrap_or(""),
            run["first_window_date"].as_str().unwrap_or(""),
            run["last_window_date"].as_str().unwrap_or(""),
            run["warmup_bars_used"]
        );
        println!(
            "{}",
            format_report(&run["result"], Some(a.strategy.as_str()))
        );
    }
    if !gaps.is_empty() {
        println!("Data gaps:");
        for g in &gaps {
            println!(
                "  - {}: {}",
                g["title"].as_str().unwrap_or(""),
                g["reason"].as_str().unwrap_or("")
            );
        }
    }
    if let Some(out) = &a.report {
        fs::create_dir_all(out)?;
        for run in &runs {
            write_charts(run, out)?;
            fs::write(
                out.join(format!(
                    "{}.json",
                    run["spec"]["id"].as_str().unwrap_or("regime")
                )),
                serde_json::to_vec(&run["result"])?,
            )?;
        }
        fs::write(out.join("SUMMARY.md"), format_summary_md(&bundle))?;
        let ids: Vec<_> = runs.iter().map(|r| r["spec"]["id"].clone()).collect();
        let mut summary = bundle.clone();
        if let Some(obj) = summary.as_object_mut() {
            obj.remove("regimes");
            obj.insert("regime_ids".into(), json!(ids));
            obj.insert("n".into(), json!(runs.len()));
        }
        fs::write(out.join("regimes.json"), serde_json::to_vec(&summary)?)?;
        println!(
            "regime report written to {}  (0 PNGs, {} windows)",
            out.display(),
            runs.len()
        );
    }
    Ok(0)
}

fn run_stream_mode(a: &Args, symbols: &[String]) -> Result<i32> {
    let ws = a.workspace.clone().unwrap_or(market_workspace()?);
    let pipe = Arc::new(Mutex::new(StreamPipeline::open(&ws)?));
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let _ = ctrlc_flag(stop);
    }
    let srv = if !a.no_server {
        let pipe2 = pipe.clone();
        let mode = if a.live {
            format!(
                "live/{}",
                match a.feed {
                    FeedKind::Yahoo => "yahoo",
                    FeedKind::Alpaca => "alpaca",
                }
            )
        } else {
            "replay".into()
        };
        let srv = start_server(
            Box::new(move || pipe2.lock().unwrap().chart_snapshot()),
            a.port,
            &mode,
            None,
        )?;
        println!(
            "chart: http://127.0.0.1:{}/  (Ctrl-C to stop)",
            srv.addr.port()
        );
        Some(srv)
    } else {
        None
    };

    if a.live {
        println!(
            "live: {} feed, polling every {:.0}s for {}",
            match a.feed {
                FeedKind::Yahoo => "yahoo",
                FeedKind::Alpaca => "alpaca",
            },
            a.interval.max(5.0),
            symbols.join(",")
        );
        match a.feed {
            FeedKind::Yahoo => {
                let mut feed = YahooFeed::new(symbols)?;
                let stop2 = stop.clone();
                pipe.lock().unwrap().run_live(
                    &mut feed,
                    a.interval,
                    a.max_ticks,
                    |s| std::thread::sleep(Duration::from_secs_f64(s)),
                    || stop2.load(Ordering::SeqCst),
                    |m| eprintln!("{m}"),
                )?;
            }
            FeedKind::Alpaca => {
                let mut feed = AlpacaFeed::new(symbols)?;
                let stop2 = stop.clone();
                pipe.lock().unwrap().run_live(
                    &mut feed,
                    a.interval,
                    a.max_ticks,
                    |s| std::thread::sleep(Duration::from_secs_f64(s)),
                    || stop2.load(Ordering::SeqCst),
                    |m| eprintln!("{m}"),
                )?;
            }
        }
    } else {
        let feed = ReplayFeed::open(a.replay.as_deref().unwrap_or("sample"), symbols)?;
        let stop2 = stop.clone();
        pipe.lock().unwrap().run_replay(
            &feed.ticks,
            a.speed,
            a.max_ticks,
            |s| std::thread::sleep(Duration::from_secs_f64(s)),
            || stop2.load(Ordering::SeqCst),
        )?;
    }

    let snap = pipe.lock().unwrap().chart_snapshot();
    let ticks = pipe.lock().unwrap().ticks;
    let alerts = snap["alerts"].as_array().cloned().unwrap_or_default();
    println!("ticks: {ticks}  alerts: {}", alerts.len());
    if let Some(last) = snap["points"].as_array().and_then(|p| p.last()) {
        println!(
            "last close {} vol {} corr {}",
            fmt_map(&last["close"]),
            fmt_map(&last["vol"]),
            last["corr"]
                .as_f64()
                .map(|v| format!("{v:.4}"))
                .unwrap_or_else(|| "None".into())
        );
    }
    for al in alerts.iter().rev().take(5).rev() {
        println!(
            "  alert {} {}: {}",
            al["symbol"].as_str().unwrap_or(""),
            al["kind"].as_str().unwrap_or(""),
            al["detail"].as_str().unwrap_or("")
        );
    }
    if let Some(srv) = srv {
        if a.hold && !a.live {
            println!("replay finished; chart stays up until Ctrl-C");
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        srv.shutdown();
    }
    let _ = repo_root();
    Ok(0)
}

fn fmt_map(v: &serde_json::Value) -> String {
    let mut parts = Vec::new();
    if let Some(map) = v.as_object() {
        let mut keys: Vec<_> = map.keys().cloned().collect();
        keys.sort();
        for k in keys {
            let val = if map[&k].is_null() {
                "None".into()
            } else {
                format!("{:.4}", map[&k].as_f64().unwrap_or(0.0))
            };
            parts.push(format!("'{k}': {val}"));
        }
    }
    format!("{{{}}}", parts.join(", "))
}

fn wait_ctrl_c() {
    let stop = Arc::new(AtomicBool::new(false));
    let _ = ctrlc_flag(stop.clone());
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn ctrlc_flag(stop: Arc<AtomicBool>) -> Result<()> {
    ctrlc_set(stop)
}

fn ctrlc_set(stop: Arc<AtomicBool>) -> Result<()> {
    // tokio signal in a tiny runtime on a side thread
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok();
        if let Some(rt) = rt {
            rt.block_on(async {
                let _ = tokio::signal::ctrl_c().await;
                stop.store(true, Ordering::SeqCst);
            });
        }
    });
    Ok(())
}

#[allow(dead_code)]
fn _unused_clap_error() {
    clap_error("x");
}
