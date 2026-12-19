// Copyright 2026 Roy Woods
use chrono::{Datelike, NaiveDate, TimeZone, Utc};
use market_demo::backtest::{load_daily_ticks, BacktestConfig, CostModel, DISCLAIMER};
use market_demo::feeds::{default_symbols, Bar, Tick};
use market_demo::regimes::{
    format_summary_md, regimes, run_regimes, run_windowed_backtest, sample_regimes, window_indices,
    write_charts,
};
use serde_json::Value;
use std::fs;

fn ts(d: NaiveDate, hour: u32) -> i64 {
    Utc.with_ymd_and_hms(d.year(), d.month(), d.day(), hour, 30, 0)
        .unwrap()
        .timestamp()
}

fn make_ticks(n: usize, start: NaiveDate, step: f64) -> Vec<Tick> {
    let mut ticks = Vec::new();
    let mut d = start;
    let mut px_spy = 100.0;
    let mut px_qqq = 110.0;
    while ticks.len() < n {
        if d.weekday().num_days_from_monday() < 5 {
            let tstamp = ts(d, 14);
            let mut bars = Tick::new();
            for (s, px) in [("SPY", &mut px_spy), ("QQQ", &mut px_qqq)] {
                let o = *px;
                let c = o + step;
                bars.insert(
                    s.into(),
                    Bar {
                        ts: tstamp,
                        open: o,
                        high: c + 0.1,
                        low: o - 0.1,
                        close: c,
                        volume: 1000.0,
                    },
                );
                *px = c;
            }
            ticks.push(bars);
        }
        d = d.succ_opt().unwrap();
    }
    ticks
}

fn zero_cfg() -> BacktestConfig {
    BacktestConfig {
        costs: CostModel::zero(),
        ..BacktestConfig::default()
    }
}

#[test]
fn test_built_in_regimes_are_well_formed() {
    let regs = regimes();
    let ids: Vec<_> = regs
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.len() >= 5);
    for need in [
        "crisis_2008",
        "covid_2020",
        "bear_2022",
        "bull_2016_2019",
        "chop_2015_2016",
    ] {
        assert!(ids.iter().any(|i| i == need));
    }
    for r in &regs {
        let start = NaiveDate::parse_from_str(r["start"].as_str().unwrap(), "%Y-%m-%d").unwrap();
        let end = NaiveDate::parse_from_str(r["end"].as_str().unwrap(), "%Y-%m-%d").unwrap();
        assert!(start < end);
        assert!(!r["why"].as_str().unwrap().is_empty());
    }
    let chop = regs.iter().find(|r| r["id"] == "chop_2015_2016").unwrap();
    let why = chop["why"].as_str().unwrap();
    assert!(why.contains("2015") && why.contains("2011"));
}

#[test]
fn test_window_indices_and_warmup_length() {
    let ticks = make_ticks(300, NaiveDate::from_ymd_opt(2014, 1, 2).unwrap(), 1.0);
    let (u0, w0, _w1) = window_indices(
        &ticks,
        NaiveDate::from_ymd_opt(2014, 6, 2).unwrap(),
        NaiveDate::from_ymd_opt(2014, 8, 29).unwrap(),
        20,
    )
    .unwrap()
    .unwrap();
    assert_eq!(w0 - u0, 20);
    assert!(window_indices(
        &ticks,
        NaiveDate::from_ymd_opt(2010, 1, 1).unwrap(),
        NaiveDate::from_ymd_opt(2010, 6, 1).unwrap(),
        20
    )
    .unwrap()
    .is_none());
}

#[test]
fn test_stats_and_trades_are_inside_the_window_only() {
    let ticks = make_ticks(400, NaiveDate::from_ymd_opt(2014, 1, 2).unwrap(), 1.0);
    let start = NaiveDate::from_ymd_opt(2014, 8, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(2015, 1, 30).unwrap();
    let (res, meta) = run_windowed_backtest(
        &ticks,
        start,
        end,
        80,
        &zero_cfg(),
        "custom data",
        false,
        None,
    )
    .unwrap();
    assert_eq!(meta["warmup_bars_used"], 80);
    assert_eq!(meta["warmup_short"], false);
    assert_eq!(res["stats"]["combo"]["bars"], meta["window_bars"]);
    for e in res["equity"].as_array().unwrap() {
        let d = market_demo::regimes::bar_date(e["ts"].as_i64().unwrap());
        assert!(d >= start && d <= end);
    }
    for key in ["combo", "ma", "pairs"] {
        for tr in res["trades"][key].as_array().unwrap() {
            let d = market_demo::regimes::bar_date(tr["ts"].as_i64().unwrap());
            assert!(d >= start && d <= end);
            assert!(tr["signal_ts"].as_i64().unwrap() < tr["ts"].as_i64().unwrap());
        }
    }
}

#[test]
fn test_warmup_forms_signals_and_future_bars_do_not_leak() {
    let ticks = make_ticks(400, NaiveDate::from_ymd_opt(2014, 1, 2).unwrap(), 1.0);
    let start = NaiveDate::from_ymd_opt(2014, 8, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(2015, 1, 30).unwrap();
    let (base, _) = run_windowed_backtest(
        &ticks,
        start,
        end,
        80,
        &zero_cfg(),
        "custom data",
        false,
        None,
    )
    .unwrap();
    let (_u0, w0, w1) = window_indices(&ticks, start, end, 80).unwrap().unwrap();
    let mut poisoned = ticks.clone();
    for tick in poisoned.iter_mut().skip(w1 + 1) {
        for b in tick.values_mut() {
            b.open *= 3.0;
            b.close *= 0.2;
        }
    }
    let (after, _) = run_windowed_backtest(
        &poisoned,
        start,
        end,
        80,
        &zero_cfg(),
        "custom data",
        false,
        None,
    )
    .unwrap();
    assert_eq!(after["stats"]["combo"], base["stats"]["combo"]);
    assert_eq!(after["equity"], base["equity"]);
    let mut burned = ticks.clone();
    for tick in burned.iter_mut().take(w0).skip(w0 - 80) {
        for b in tick.values_mut() {
            b.close *= 1.5;
            b.open *= 1.5;
            b.high *= 1.5;
            b.low *= 1.5;
        }
    }
    let (dirty, _) = run_windowed_backtest(
        &burned,
        start,
        end,
        80,
        &zero_cfg(),
        "custom data",
        false,
        None,
    )
    .unwrap();
    assert!(
        dirty["trades"]["combo"] != base["trades"]["combo"]
            || dirty["equity"][0]["combo"] != base["equity"][0]["combo"]
    );
}

#[test]
fn test_first_fill_uses_last_warmup_close_and_first_window_open() {
    let ticks = make_ticks(250, NaiveDate::from_ymd_opt(2014, 1, 2).unwrap(), 0.5);
    let start = NaiveDate::from_ymd_opt(2014, 7, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(2014, 12, 31).unwrap();
    let mut cfg = zero_cfg();
    cfg.band = 0.0;
    let (res, meta) =
        run_windowed_backtest(&ticks, start, end, 60, &cfg, "custom data", false, None).unwrap();
    let (_u0, w0, _w1) = window_indices(&ticks, start, end, 60).unwrap().unwrap();
    let last_warm_ts = ticks[w0 - 1].values().map(|b| b.ts).max().unwrap();
    let first_ts = res["first_ts"].as_i64().unwrap();
    for key in ["ma", "pairs", "combo"] {
        for t in res["trades"][key].as_array().unwrap() {
            if t["ts"].as_i64() == Some(first_ts) {
                assert_eq!(t["signal_ts"].as_i64(), Some(last_warm_ts));
                let sym = t["symbol"].as_str().unwrap();
                assert!((t["open"].as_f64().unwrap() - ticks[w0][sym].open).abs() < 1e-9);
            }
        }
    }
    assert!(res["stats"]["spy"]["total_return"].as_f64().unwrap() > 0.0);
    assert_eq!(res["stats"]["spy"]["time_in_market"], 1.0);
    assert_eq!(meta["warmup_bars_used"], 60);
}

#[test]
fn test_short_window_and_short_warmup_are_reported() {
    let ticks = make_ticks(80, NaiveDate::from_ymd_opt(2014, 1, 2).unwrap(), 1.0);
    let (_res, meta) = run_windowed_backtest(
        &ticks,
        NaiveDate::from_ymd_opt(2014, 1, 6).unwrap(),
        NaiveDate::from_ymd_opt(2014, 6, 30).unwrap(),
        126,
        &zero_cfg(),
        "custom data",
        false,
        None,
    )
    .unwrap();
    assert_eq!(meta["warmup_short"], true);
    assert!(meta["warmup_bars_used"].as_u64().unwrap() < 126);
    assert!(run_windowed_backtest(
        &ticks,
        NaiveDate::from_ymd_opt(2014, 1, 6).unwrap(),
        NaiveDate::from_ymd_opt(2014, 1, 20).unwrap(),
        5,
        &zero_cfg(),
        "custom data",
        false,
        None
    )
    .is_err());
}

#[test]
fn test_same_config_is_used_for_every_regime() {
    let ticks = load_daily_ticks("sample_1d", &default_symbols()).unwrap();
    let cfg = BacktestConfig {
        capital: 50_000.0,
        costs: CostModel::zero(),
        ..BacktestConfig::default()
    };
    let bundle = run_regimes(&ticks, &sample_regimes(), 80, &cfg, "syn", true).unwrap();
    assert_eq!(bundle["regimes"].as_array().unwrap().len(), 3);
    assert!(bundle["gaps"].as_array().unwrap().is_empty());
    for r in bundle["regimes"].as_array().unwrap() {
        assert_eq!(r["result"]["config"]["capital"], 50_000.0);
        assert_eq!(r["result"]["config"]["costs"]["slippage_bps"], 0.0);
        assert!(r["window_bars"].as_u64().unwrap() < 2000);
    }
}

#[test]
fn test_offline_cli_regimes_sample_writes_report() {
    let dir = tempfile::tempdir().unwrap();
    let code = market_demo::cli::run_from([
        "market_demo",
        "--regimes",
        "sample",
        "--no-server",
        "--report",
        dir.path().to_str().unwrap(),
        "--warmup-bars",
        "80",
    ])
    .unwrap();
    assert_eq!(code, 0);
    let md = fs::read_to_string(dir.path().join("SUMMARY.md")).unwrap();
    assert!(md.contains("SYNTHETIC"));
    assert!(md.contains("tuned per regime"));
    assert!(md.contains("Time in market"));
    assert!(md.contains("Max drawdown"));
    assert!(
        md.contains(DISCLAIMER) || md.contains("Past performance does not predict future results")
    );
    for spec in sample_regimes() {
        let id = spec["id"].as_str().unwrap();
        assert!(dir.path().join(format!("{id}.svg")).is_file());
        assert!(dir.path().join(format!("{id}.html")).is_file());
    }
    let _ = format_summary_md(&json_bundle());
    let _ = write_charts;
}

fn json_bundle() -> Value {
    serde_json::json!({
        "disclaimer": DISCLAIMER,
        "lookahead_note": "x",
        "data_label": "syn",
        "regimes": [],
        "gaps": []
    })
}

#[test]
fn test_cli_regimes_rejects_bad_input() {
    assert!(
        market_demo::cli::run_from(["market_demo", "--regimes", "sample", "--symbols", "SPY"])
            .is_err()
    );
    assert!(market_demo::cli::run_from(["market_demo", "--regimes", "/etc/passwd"]).is_err());
    assert!(market_demo::cli::run_from([
        "market_demo",
        "--regimes",
        "sample",
        "--warmup-bars",
        "-4"
    ])
    .is_err());
}
