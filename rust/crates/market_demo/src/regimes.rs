// Copyright 2026 Roy Woods
//! Market-regime windows over a daily backtest. ANALYSIS ONLY: no orders.

use crate::backtest::{
    compute_stats, signals, simulate, BacktestConfig, DISCLAIMER, LOOKAHEAD_NOTE, STRATEGIES,
    SYNTHETIC_NOTE,
};
use crate::error::{Error, Result};
use crate::feeds::Tick;
use crate::paths::backtest_workspace;
use crate::round::python_round;
use chrono::{NaiveDate, TimeZone};
use chrono_tz::America::New_York;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const WARMUP_BARS: i64 = 126;
pub const MIN_WINDOW_BARS: usize = 40;

pub fn regimes() -> Vec<Value> {
    vec![
        json!({"id": "crisis_2008", "title": "2008 financial crisis", "start": "2007-10-01", "end": "2009-06-30",
            "why": "From the October 2007 peak through the March 2009 trough and the first months of the recovery."}),
        json!({"id": "covid_2020", "title": "2020 COVID crash and recovery", "start": "2020-01-01", "end": "2020-12-31",
            "why": "The February–March crash and the full calendar-year rebound, so both the decline and the recovery are in the window."}),
        json!({"id": "bear_2022", "title": "2022 bear market", "start": "2022-01-01", "end": "2022-12-31",
            "why": "The Federal Reserve hiking cycle: a full calendar year in which both SPY and QQQ finished materially lower."}),
        json!({"id": "bull_2016_2019", "title": "Steady bull run (2016–2019)", "start": "2016-01-01", "end": "2019-12-31",
            "why": "Four years of mostly rising US large-cap prices between the early-2016 wobble and the late-2018 dip, ending before COVID."}),
        json!({"id": "chop_2015_2016", "title": "Choppy / sideways stretch (2015–2016)", "start": "2015-01-01", "end": "2016-12-31",
            "why": "A two-year stretch with little net trend in SPY relative to the surrounding bull years, punctuated by the August 2015 China scare and the January–February 2016 oil/China wobble — prolonged chop, not a V-shaped crash like 2011."}),
    ]
}

pub fn sample_regimes() -> Vec<Value> {
    vec![
        json!({"id": "syn_early", "title": "Synthetic early window", "start": "2018-07-01", "end": "2019-12-31",
            "why": "First slice of the shipped synthetic sample after a full warm-up."}),
        json!({"id": "syn_mid", "title": "Synthetic mid window", "start": "2020-07-01", "end": "2022-06-30",
            "why": "Middle slice of the shipped synthetic sample."}),
        json!({"id": "syn_late", "title": "Synthetic late window", "start": "2023-01-01", "end": "2024-12-31",
            "why": "Late slice of the shipped synthetic sample."}),
    ]
}

fn tick_ts(t: &Tick) -> i64 {
    t.values().map(|b| b.ts).max().unwrap_or(0)
}

pub fn bar_date(ts: i64) -> NaiveDate {
    New_York
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.date_naive())
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
}

fn parse_date(d: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|e| Error::msg(e.to_string()))
}

pub fn window_indices(
    ticks: &[Tick],
    start: NaiveDate,
    end: NaiveDate,
    warmup_bars: i64,
) -> Result<Option<(usize, usize, usize)>> {
    if start > end || warmup_bars < 0 {
        return Err(Error::msg("invalid window or warm-up"));
    }
    let dates: Vec<NaiveDate> = ticks.iter().map(|t| bar_date(tick_ts(t))).collect();
    let w0 = dates.iter().position(|d| *d >= start);
    let Some(w0) = w0 else {
        return Ok(None);
    };
    let mut w1 = w0;
    for (i, d) in dates.iter().enumerate() {
        if *d >= start && *d <= end {
            w1 = i;
        }
    }
    if dates[w0] > end || w1 < w0 {
        return Ok(None);
    }
    let u0 = w0.saturating_sub(warmup_bars as usize);
    Ok(Some((u0, w0, w1)))
}

fn weights_from_value(v: &Value) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    if let Some(map) = v.as_object() {
        for (k, val) in map {
            if let Some(f) = val.as_f64() {
                out.insert(k.clone(), f);
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn run_windowed_backtest(
    ticks: &[Tick],
    start: NaiveDate,
    end: NaiveDate,
    warmup_bars: i64,
    config: &BacktestConfig,
    data_label: &str,
    synthetic: bool,
    workspace: Option<&Path>,
) -> Result<(Value, Value)> {
    config.validate()?;
    let idx = window_indices(ticks, start, end, warmup_bars)?;
    let Some((u0, w0, w1)) = idx else {
        return Err(Error::msg(format!("no bars in {start} .. {end}")));
    };
    let warmup_used = w0 - u0;
    let window_ticks = &ticks[w0..=w1];
    if window_ticks.len() < MIN_WINDOW_BARS {
        return Err(Error::msg(format!(
            "window {start} .. {end} has only {} bars (need {MIN_WINDOW_BARS})",
            window_ticks.len()
        )));
    }
    let hist = &ticks[u0..=w1];
    let ws = match workspace {
        Some(p) => p.to_path_buf(),
        None => backtest_workspace()?,
    };
    let sigs = signals(hist, &ws)?;
    let last_warm_ts = if warmup_used > 0 {
        Some(tick_ts(&ticks[w0 - 1]))
    } else {
        None
    };
    let last_warm = if warmup_used > 0 {
        sigs[warmup_used - 1].clone()
    } else {
        json!({})
    };
    let symbols = ["SPY", "QQQ"];
    let mut sims = HashMap::new();
    for name in STRATEGIES {
        let pending = last_warm.get(name).map(weights_from_value);
        let sim = simulate(
            window_ticks,
            &symbols,
            |i, _b| {
                let s = &sigs[warmup_used + i];
                if s.as_object().map(|o| o.is_empty()).unwrap_or(false) {
                    None
                } else {
                    s.get(name).map(weights_from_value)
                }
            },
            &config.costs,
            config.capital,
            config.band,
            false,
            pending,
            last_warm_ts,
        )?;
        sims.insert(name.to_string(), sim);
    }
    let base = [
        ("bh", json!({"SPY": 0.5, "QQQ": 0.5})),
        ("spy", json!({"SPY": 1.0})),
        ("qqq", json!({"QQQ": 1.0})),
    ];
    for (key, w) in &base {
        let ww = weights_from_value(w);
        let sim = simulate(
            window_ticks,
            &symbols,
            |_i, _b| Some(ww.clone()),
            &config.costs,
            config.capital,
            config.band,
            true,
            Some(ww.clone()),
            last_warm_ts,
        )?;
        sims.insert((*key).to_string(), sim);
    }
    let mut stats = Map::new();
    for (k, v) in &sims {
        stats.insert(k.clone(), compute_stats(v));
    }
    let n = window_ticks.len();
    let mut equity = Vec::new();
    for i in 0..n {
        let mut row = Map::new();
        row.insert("ts".into(), sims["bh"].equity[i]["ts"].clone());
        for k in ["ma", "pairs", "combo", "bh", "spy", "qqq"] {
            row.insert(
                k.into(),
                json!(python_round(
                    sims[k].equity[i]["equity"].as_f64().unwrap(),
                    2
                )),
            );
        }
        row.insert(
            "ma_gross".into(),
            json!(python_round(
                sims["ma"].equity[i]["gross"].as_f64().unwrap(),
                2
            )),
        );
        equity.push(Value::Object(row));
    }
    let mut trades = Map::new();
    let mut roundtrips = Map::new();
    for name in STRATEGIES {
        trades.insert(name.into(), json!(sims[name].trades));
        roundtrips.insert(name.into(), json!(sims[name].roundtrips));
    }
    let warmup_start_date = if warmup_used > 0 {
        json!(bar_date(tick_ts(&ticks[u0])).to_string())
    } else {
        Value::Null
    };
    let meta = json!({
        "warmup_bars_requested": warmup_bars,
        "warmup_bars_used": warmup_used,
        "warmup_short": (warmup_used as i64) < warmup_bars,
        "warmup_start_date": warmup_start_date,
        "first_window_date": bar_date(tick_ts(&window_ticks[0])).to_string(),
        "last_window_date": bar_date(tick_ts(&window_ticks[window_ticks.len()-1])).to_string(),
        "window_bars": n,
    });
    let out = json!({
        "config": {
            "capital": config.capital,
            "band": config.band,
            "costs": {
                "commission_per_share": config.costs.commission_per_share,
                "min_commission": config.costs.min_commission,
                "slippage_bps": config.costs.slippage_bps,
                "sell_fee_bps": config.costs.sell_fee_bps,
                "borrow_bps_annual": config.costs.borrow_bps_annual,
                "cash_rate_annual": config.costs.cash_rate_annual,
            },
            "strategy": config.strategy,
        },
        "data_label": data_label,
        "synthetic": synthetic,
        "disclaimer": DISCLAIMER,
        "lookahead_note": LOOKAHEAD_NOTE,
        "synthetic_note": if synthetic { json!(SYNTHETIC_NOTE) } else { Value::Null },
        "default": config.strategy,
        "labels": crate::backtest::strategy_labels(),
        "first_ts": tick_ts(&window_ticks[0]),
        "last_ts": tick_ts(&window_ticks[window_ticks.len()-1]),
        "stats": stats,
        "baselines": {"bh": "Buy & hold 50/50", "spy": "Buy & hold SPY", "qqq": "Buy & hold QQQ"},
        "equity": equity,
        "trades": trades,
        "roundtrips": roundtrips,
        "signals_computed": sigs.iter().filter(|s| s.as_object().map(|o| !o.is_empty()).unwrap_or(false)).count(),
        "window": meta,
    });
    Ok((out, meta))
}

pub fn run_regimes(
    ticks: &[Tick],
    specs: &[Value],
    warmup_bars: i64,
    config: &BacktestConfig,
    data_label: &str,
    synthetic: bool,
) -> Result<Value> {
    let mut runs = Vec::new();
    let mut gaps = Vec::new();
    for spec in specs {
        let start = parse_date(spec["start"].as_str().unwrap_or(""))?;
        let end = parse_date(spec["end"].as_str().unwrap_or(""))?;
        match run_windowed_backtest(
            ticks,
            start,
            end,
            warmup_bars,
            config,
            data_label,
            synthetic,
            None,
        ) {
            Ok((result, meta)) => {
                let mut run = json!({
                    "spec": spec,
                    "result": result,
                });
                if let (Some(obj), Some(m)) = (run.as_object_mut(), meta.as_object()) {
                    for (k, v) in m {
                        obj.insert(k.clone(), v.clone());
                    }
                }
                runs.push(run);
                if meta["warmup_short"].as_bool() == Some(true) {
                    gaps.push(json!({
                        "id": spec["id"],
                        "title": spec["title"],
                        "start": spec["start"],
                        "end": spec["end"],
                        "reason": format!("short warm-up: used {} of {warmup_bars} requested bars", meta["warmup_bars_used"]),
                    }));
                }
            }
            Err(exc) => {
                gaps.push(json!({
                    "id": spec["id"],
                    "title": spec["title"],
                    "start": spec["start"],
                    "end": spec["end"],
                    "reason": exc.to_string(),
                }));
            }
        }
    }
    Ok(json!({
        "regimes": runs,
        "gaps": gaps,
        "disclaimer": DISCLAIMER,
        "lookahead_note": LOOKAHEAD_NOTE,
        "synthetic": synthetic,
        "synthetic_note": if synthetic { json!(SYNTHETIC_NOTE) } else { Value::Null },
        "data_label": data_label,
        "warmup_bars": warmup_bars,
        "config": {
            "capital": config.capital,
            "band": config.band,
            "costs": {
                "commission_per_share": config.costs.commission_per_share,
                "min_commission": config.costs.min_commission,
                "slippage_bps": config.costs.slippage_bps,
                "sell_fee_bps": config.costs.sell_fee_bps,
                "borrow_bps_annual": config.costs.borrow_bps_annual,
                "cash_rate_annual": config.costs.cash_rate_annual,
            },
            "strategy": config.strategy,
        },
        "labels": {
            "ma": "MA crossover + vol-adjusted size",
            "pairs": "SPY/QQQ pairs (z-score)",
            "combo": "50/50 MA + pairs",
            "bh": "Buy & hold 50/50",
            "spy": "Buy & hold SPY",
            "qqq": "Buy & hold QQQ",
        },
    }))
}

fn pct(v: Option<f64>) -> String {
    match v {
        None => "n/a".into(),
        Some(v) => format!("{:+.1}%", v * 100.0),
    }
}

pub fn format_summary_md(bundle: &Value) -> String {
    let mut lines = vec![
        "# Market-regime backtest".into(),
        String::new(),
        format!("> **{}**", bundle["disclaimer"].as_str().unwrap_or(DISCLAIMER)),
        String::new(),
        bundle["lookahead_note"].as_str().unwrap_or(LOOKAHEAD_NOTE).into(),
        "Analysis only: this tool never places orders. Parameters were **not** tuned per regime: every window uses the same defaults (EMA20 / SMA50, 15% target vol, z-entry 2 / exit 0.5 / stop 4, $0.005/share with a $1 minimum, 2 bp adverse slippage, 0.2 bp sell fees, 25 bp/yr borrow, cash earns 0%, whole shares, 5% rebalance band). Warm-up is 126 trading days (~6 months) before each window so the averages and the z-score are formed; statistics are measured only inside the window, starting from $100,000.".into(),
        "Time in market = share of window days with any open position. Avg exposure = average |position| / equity.".into(),
        String::new(),
    ];
    if let Some(note) = bundle["synthetic_note"].as_str() {
        lines.push(format!("**{note}**"));
        lines.push(String::new());
    }
    lines.push(format!(
        "Data: {}",
        bundle["data_label"].as_str().unwrap_or("")
    ));
    lines.push(String::new());
    lines.push("## Combined snapshot (combo vs MA vs pairs vs buy & hold 50/50)".into());
    lines.push(String::new());
    lines.push("| Regime | Strategy | Total return | Ann. return | Max drawdown | Sharpe | Win rate | Trades | Time in market | Avg exposure |".into());
    lines.push("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|".into());
    let columns = [
        ("combo", "50/50 MA + pairs"),
        ("ma", "MA crossover + vol-adjusted size"),
        ("pairs", "SPY/QQQ pairs (z-score)"),
        ("bh", "Buy & hold 50/50"),
        ("spy", "Buy & hold SPY"),
        ("qqq", "Buy & hold QQQ"),
    ];
    if let Some(runs) = bundle["regimes"].as_array() {
        for run in runs {
            let st = &run["result"]["stats"];
            let title = run["spec"]["title"].as_str().unwrap_or("");
            let span = format!(
                "{} to {}",
                run["first_window_date"].as_str().unwrap_or(""),
                run["last_window_date"].as_str().unwrap_or("")
            );
            let mut first = true;
            for (key, label) in columns {
                let s = &st[key];
                let left = if first {
                    format!("{title} ({span})")
                } else {
                    String::new()
                };
                first = false;
                let wr = if s["win_rate"].is_null() {
                    "n/a".into()
                } else {
                    format!("{:.0}%", s["win_rate"].as_f64().unwrap() * 100.0)
                };
                lines.push(format!(
                    "| {left} | {label} | {} | {} | {} | {:.2} | {wr} | {} | {:.0}% | {:.0}% |",
                    pct(s["total_return"].as_f64()),
                    pct(s["annualized_return"].as_f64()),
                    pct(s["max_drawdown"].as_f64()),
                    s["sharpe"].as_f64().unwrap_or(0.0),
                    s["trades"].as_i64().unwrap_or(0),
                    s["time_in_market"].as_f64().unwrap_or(0.0) * 100.0,
                    s["avg_exposure"].as_f64().unwrap_or(0.0) * 100.0,
                ));
            }
        }
        lines.push(String::new());
        lines.push("## Per regime".into());
        lines.push(String::new());
        for run in runs {
            let sp = &run["spec"];
            let short = if run["warmup_short"].as_bool() == Some(true) {
                " (warm-up shorter than requested)"
            } else {
                ""
            };
            let warm = if run["warmup_start_date"].is_null() {
                " (none)".to_string()
            } else {
                format!(
                    " starting {}",
                    run["warmup_start_date"].as_str().unwrap_or("")
                )
            };
            lines.push(format!("### {}", sp["title"].as_str().unwrap_or("")));
            lines.push(String::new());
            lines.push(format!(
                "{} to {} (measured {} to {}, {} daily bars). Warm-up: {} bars{}{}.",
                sp["start"].as_str().unwrap_or(""),
                sp["end"].as_str().unwrap_or(""),
                run["first_window_date"].as_str().unwrap_or(""),
                run["last_window_date"].as_str().unwrap_or(""),
                run["window_bars"],
                run["warmup_bars_used"],
                warm,
                short
            ));
            lines.push(String::new());
            lines.push(format!(
                "Why this window: {}",
                sp["why"].as_str().unwrap_or("")
            ));
            lines.push(String::new());
            lines.push(format!(
                "![Equity curve: {}]({}.png)",
                sp["title"].as_str().unwrap_or(""),
                sp["id"].as_str().unwrap_or("")
            ));
            lines.push(String::new());
        }
    }
    if let Some(gaps) = bundle["gaps"].as_array() {
        if !gaps.is_empty() {
            lines.push("## Data gaps".into());
            lines.push(String::new());
            for g in gaps {
                lines.push(format!(
                    "- **{}** ({} to {}): {}",
                    g["title"].as_str().unwrap_or(""),
                    g["start"].as_str().unwrap_or(""),
                    g["end"].as_str().unwrap_or(""),
                    g["reason"].as_str().unwrap_or("")
                ));
            }
            lines.push(String::new());
        }
    }
    lines.push("---".into());
    lines.push(String::new());
    lines.push(bundle["disclaimer"].as_str().unwrap_or(DISCLAIMER).into());
    lines.push(String::new());
    lines.join("\n")
}

const WIDTH: i32 = 1100;
const HEIGHT: i32 = 680;

pub fn equity_curve_svg(result: &Value, title: &str, subtitle: &str) -> String {
    let eq = result["equity"].as_array().cloned().unwrap_or_default();
    let xs: Vec<i64> = eq.iter().map(|e| e["ts"].as_i64().unwrap_or(0)).collect();
    let colors = [
        ("combo", "#1b7f3b"),
        ("ma", "#0b6e99"),
        ("pairs", "#7a3e9d"),
        ("bh", "#222222"),
        ("spy", "#1f5fbf"),
        ("qqq", "#c0392b"),
    ];
    let short = [
        ("combo", "Combo"),
        ("ma", "MA + vol size"),
        ("pairs", "Pairs"),
        ("bh", "B&H 50/50"),
        ("spy", "B&H SPY"),
        ("qqq", "B&H QQQ"),
    ];
    type Series<'a> = (&'a str, &'a str, &'a str, f64, Vec<i32>, Vec<f64>);
    let series: Vec<Series<'_>> = colors
        .iter()
        .map(|(k, c)| {
            let label = short.iter().find(|(a, _)| a == k).unwrap().1;
            let width = if *k == "combo" || *k == "bh" {
                2.2
            } else {
                1.3
            };
            let dash = if *k == "spy" || *k == "qqq" {
                vec![6, 4]
            } else {
                vec![]
            };
            let ys: Vec<f64> = eq.iter().map(|e| e[*k].as_f64().unwrap_or(0.0)).collect();
            (*k, label, *c, width, dash, ys)
        })
        .collect();
    let l = 72.0;
    let r = 24.0;
    let mid = 455.0;
    let b = 48.0;
    let banner_h = if result["synthetic"].as_bool() == Some(true) {
        22.0
    } else {
        0.0
    };
    let title_y = banner_h + 22.0;
    let sub_y = title_y + 16.0;
    let legend_y = sub_y + 16.0;
    let t = legend_y + 22.0;
    let scale = |vals: &[f64], y0: f64, y1: f64| {
        let mut lo = vals.iter().cloned().fold(f64::INFINITY, f64::min);
        let mut hi = vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        if hi == lo {
            hi += 1.0;
            lo -= 1.0;
        }
        let pad = 0.04 * (hi - lo);
        lo -= pad;
        hi += pad;
        (lo, hi, y0, y1)
    };
    let all_y: Vec<f64> = series.iter().flat_map(|s| s.5.clone()).collect();
    let (elo, ehi, ey0, ey1) = scale(&all_y, t + 8.0, mid - 28.0);
    let ey = |v: f64| ey1 - (ey1 - ey0) * (v - elo) / (ehi - elo);
    let n = xs.len().max(1);
    let x = |i: usize| {
        l + (WIDTH as f64 - l - r)
            * if n > 1 {
                i as f64 / (n as f64 - 1.0)
            } else {
                0.0
            }
    };
    let line = |ys: &[f64], ymap: &dyn Fn(f64) -> f64, color: &str, width: f64, dash: &[i32]| {
        let d = ys
            .iter()
            .enumerate()
            .map(|(i, v)| {
                format!(
                    "{}{:.1},{:.1}",
                    if i == 0 { "M" } else { "L" },
                    x(i),
                    ymap(*v)
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let ds = if dash.is_empty() {
            String::new()
        } else {
            format!(
                " stroke-dasharray=\"{}\"",
                dash.iter()
                    .map(|d| d.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        };
        format!("<path d=\"{d}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width}\"{ds}/>")
    };
    let ticks_y = |lo: f64, hi: f64, ymap: &dyn Fn(f64) -> f64, fmt: &dyn Fn(f64) -> String| {
        let mut out = String::new();
        for k in 0..5 {
            let v = lo + (hi - lo) * k as f64 / 4.0;
            let y = ymap(v);
            out.push_str(&format!(
                "<line x1=\"{l}\" y1=\"{y:.1}\" x2=\"{}\" y2=\"{y:.1}\" stroke=\"#eee\"/><text x=\"6\" y=\"{:.1}\" font-size=\"11\" fill=\"#555\">{}</text>",
                WIDTH as f64 - r,
                y + 4.0,
                fmt(v)
            ));
        }
        out
    };
    let dd = |ys: &[f64]| {
        let mut p = f64::NEG_INFINITY;
        ys.iter()
            .map(|v| {
                p = p.max(*v);
                v / p - 1.0
            })
            .collect::<Vec<_>>()
    };
    let d_combo = dd(&eq
        .iter()
        .map(|e| e["combo"].as_f64().unwrap_or(0.0))
        .collect::<Vec<_>>());
    let d_bh = dd(&eq
        .iter()
        .map(|e| e["bh"].as_f64().unwrap_or(0.0))
        .collect::<Vec<_>>());
    let mut dvals = d_combo.clone();
    dvals.extend(d_bh.clone());
    dvals.push(0.0);
    let (dlo, dhi, dy0, dy1) = scale(&dvals, mid + 18.0, HEIGHT as f64 - b - 8.0);
    let dy = |v: f64| dy1 - (dy1 - dy0) * (v - dlo) / (dhi - dlo);
    let fmt_usd = |v: f64| {
        if v.abs() >= 1000.0 {
            format!("${}", crate::backtest::format_commas_pub(v))
        } else {
            format!("${v:.0}")
        }
    };
    let fmt_dd = |v: f64| format!("{:.0}%", v * 100.0);
    let dates: Vec<String> = xs.iter().map(|t| bar_date(*t).to_string()).collect();
    let xlabels = if n > 0 {
        vec![
            (0, dates[0].clone()),
            (n / 2, dates[n / 2].clone()),
            (n - 1, dates[n - 1].clone()),
        ]
    } else {
        vec![]
    };
    let xlab: String = xlabels
        .iter()
        .map(|(i, lab)| {
            format!(
                "<text x=\"{:.1}\" y=\"{}\" font-size=\"11\" fill=\"#555\">{lab}</text>",
                x(*i).min(WIDTH as f64 - 80.0),
                mid - 8.0
            )
        })
        .collect();
    let xlab2: String = xlabels
        .iter()
        .map(|(i, lab)| {
            format!(
                "<text x=\"{:.1}\" y=\"{}\" font-size=\"11\" fill=\"#555\">{lab}</text>",
                x(*i).min(WIDTH as f64 - 80.0),
                HEIGHT as f64 - 22.0
            )
        })
        .collect();
    let mut legend_x = l;
    let mut legend = String::new();
    for (_k, label, color, _, _, _) in &series {
        legend.push_str(&format!(
            "<rect x=\"{legend_x}\" y=\"{}\" width=\"18\" height=\"3\" fill=\"{color}\"/><text x=\"{}\" y=\"{legend_y}\" font-size=\"12\" fill=\"#333\">{label}</text>",
            legend_y - 4.0,
            legend_x + 22.0
        ));
        legend_x += 22.0 + label.len() as f64 * 7.2 + 18.0;
    }
    let banner = if result["synthetic"].as_bool() == Some(true) {
        format!("<rect x=\"0\" y=\"0\" width=\"{WIDTH}\" height=\"22\" fill=\"#fde8e8\"/><text x=\"10\" y=\"15\" font-size=\"11\" fill=\"#7a2020\">SYNTHETIC DATA — not real SPY/QQQ prices. Method illustration only.</text>")
    } else {
        String::new()
    };
    let disc = "Past performance does not predict future results. Analysis only; this is not investment advice and it places no trades.";
    let sub = subtitle.replace('&', "&amp;").replace('<', "&lt;");
    let title_esc = title.replace('&', "&amp;").replace('<', "&lt;");
    let mut parts = vec![
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{HEIGHT}\" viewBox=\"0 0 {WIDTH} {HEIGHT}\" font-family=\"system-ui,sans-serif\">"),
        "<rect width=\"100%\" height=\"100%\" fill=\"#fafafa\"/>".into(),
        banner,
        format!("<text x=\"12\" y=\"{title_y}\" font-size=\"17\" font-weight=\"600\" fill=\"#222\">{title_esc}</text>"),
        format!("<text x=\"12\" y=\"{sub_y}\" font-size=\"11\" fill=\"#555\">{sub}</text>"),
        legend,
        ticks_y(elo, ehi, &ey, &fmt_usd),
        format!("<text x=\"12\" y=\"{}\" font-size=\"11\" fill=\"#333\">Equity (USD)</text>", t + 2.0),
    ];
    for (_k, _l, color, w, dash, ys) in &series {
        parts.push(line(ys, &ey, color, *w, dash));
    }
    parts.push(xlab);
    parts.push(format!(
        "<line x1=\"{l}\" y1=\"{mid}\" x2=\"{}\" y2=\"{mid}\" stroke=\"#ccc\"/>",
        WIDTH as f64 - r
    ));
    parts.push(format!(
        "<text x=\"12\" y=\"{}\" font-size=\"11\" fill=\"#333\">Drawdown from peak (combo vs buy &amp; hold 50/50)</text>",
        mid + 14.0
    ));
    parts.push(ticks_y(dlo, dhi, &dy, &fmt_dd));
    parts.push(line(&d_combo, &dy, "#1b7f3b", 2.0, &[]));
    parts.push(line(&d_bh, &dy, "#222222", 1.4, &[]));
    parts.push(xlab2);
    parts.push(format!(
        "<text x=\"12\" y=\"{}\" font-size=\"10\" fill=\"#666\">{disc}</text>",
        HEIGHT - 8
    ));
    parts.push("</svg>".into());
    parts.join("\n")
}

pub fn write_charts(run: &Value, out_dir: &Path) -> Result<HashMap<String, PathBuf>> {
    fs::create_dir_all(out_dir)?;
    let sp = &run["spec"];
    let res = &run["result"];
    let src = if res["synthetic"].as_bool() == Some(true) {
        "synthetic sample"
    } else {
        "Yahoo daily, total-return adjusted (personal use)"
    };
    let sub = format!(
        "{} to {}  ·  {} daily bars  ·  warm-up {} bars  ·  {src}",
        run["first_window_date"].as_str().unwrap_or(""),
        run["last_window_date"].as_str().unwrap_or(""),
        run["window_bars"],
        run["warmup_bars_used"]
    );
    let svg = equity_curve_svg(res, sp["title"].as_str().unwrap_or(""), &sub);
    let id = sp["id"].as_str().unwrap_or("regime");
    let svg_path = out_dir.join(format!("{id}.svg"));
    let html_path = out_dir.join(format!("{id}.html"));
    fs::write(&svg_path, svg.as_bytes())?;
    let title = sp["title"].as_str().unwrap_or("").replace('<', "");
    fs::write(
        &html_path,
        format!("<!doctype html><meta charset='utf-8'><title>{title}</title><body style='margin:0;background:#fafafa'>{svg}</body>"),
    )?;
    let mut out = HashMap::new();
    out.insert("svg".into(), svg_path);
    out.insert("html".into(), html_path);
    Ok(out)
}
