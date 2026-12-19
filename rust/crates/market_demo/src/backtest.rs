// Copyright 2026 Roy Woods
//! Backtest of the demo's signals on daily SPY/QQQ bars. ANALYSIS ONLY.
//!
//! Nothing here talks to a broker or places, routes or schedules an order: a
//! "fill" is a line in a simulated ledger.

use crate::error::{Error, Result};
use crate::feeds::{ReplayFeed, Tick};
use crate::paths::backtest_workspace;
use crate::round::python_round;
use crate::workspace::StreamPipeline;
use chrono::{TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const STRATEGIES: [&str; 3] = ["ma", "pairs", "combo"];
pub const PERIODS_PER_YEAR: f64 = 252.0;

pub const DISCLAIMER: &str = "Past performance does not predict future results. This backtest is a historical simulation for analysis only: it is not investment advice and it places no trades. Simulated results ignore taxes, changing liquidity and real-world behaviour, and are sensitive to the data, the parameters and the cost assumptions chosen.";
pub const SYNTHETIC_NOTE: &str = "DATA: SYNTHETIC SAMPLE. These are generated prices, not SPY or QQQ history, so the numbers illustrate the method only and say nothing about how the signals would have done on the real funds.";
pub const LOOKAHEAD_NOTE: &str = "TIMING: the signal is computed on a bar's close and filled at the NEXT bar's open. The final bar's signal is never traded.";

pub fn strategy_labels() -> Value {
    json!({
        "ma": "MA crossover + vol-adjusted size",
        "pairs": "SPY/QQQ pairs (z-score)",
        "combo": "50/50 MA + pairs",
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CostModel {
    pub commission_per_share: f64,
    pub min_commission: f64,
    pub slippage_bps: f64,
    pub sell_fee_bps: f64,
    pub borrow_bps_annual: f64,
    pub cash_rate_annual: f64,
}

impl Default for CostModel {
    fn default() -> Self {
        Self {
            commission_per_share: 0.005,
            min_commission: 1.00,
            slippage_bps: 2.0,
            sell_fee_bps: 0.2,
            borrow_bps_annual: 25.0,
            cash_rate_annual: 0.0,
        }
    }
}

impl CostModel {
    pub fn zero() -> Self {
        Self {
            commission_per_share: 0.0,
            min_commission: 0.0,
            slippage_bps: 0.0,
            sell_fee_bps: 0.0,
            borrow_bps_annual: 0.0,
            cash_rate_annual: 0.0,
        }
    }

    pub fn validate(&self) -> Result<()> {
        for (k, v) in [
            ("commission_per_share", self.commission_per_share),
            ("min_commission", self.min_commission),
            ("slippage_bps", self.slippage_bps),
            ("sell_fee_bps", self.sell_fee_bps),
            ("borrow_bps_annual", self.borrow_bps_annual),
            ("cash_rate_annual", self.cash_rate_annual),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(Error::msg(format!(
                    "cost {k} must be a non-negative number"
                )));
            }
        }
        if self.slippage_bps > 500.0 {
            return Err(Error::msg("slippage_bps is unreasonably large"));
        }
        Ok(())
    }

    pub fn fill_price(&self, open_px: f64, signed_qty: i64) -> f64 {
        let s = self.slippage_bps / 1e4;
        if signed_qty > 0 {
            open_px * (1.0 + s)
        } else {
            open_px * (1.0 - s)
        }
    }

    pub fn fees(&self, signed_qty: i64, price: f64) -> f64 {
        let q = signed_qty.abs() as f64;
        let mut f = if q != 0.0 {
            self.min_commission.max(self.commission_per_share * q)
        } else {
            0.0
        };
        if signed_qty < 0 {
            f += self.sell_fee_bps / 1e4 * price * q;
        }
        f
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BacktestConfig {
    pub capital: f64,
    pub band: f64,
    pub costs: CostModel,
    pub strategy: String,
}

impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            capital: 100_000.0,
            band: 0.05,
            costs: CostModel::default(),
            strategy: "combo".into(),
        }
    }
}

impl BacktestConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.capital.is_finite() || self.capital < 1_000.0 || self.capital > 1e9 {
            return Err(Error::msg("capital must be between 1,000 and 1e9"));
        }
        if !(0.0..1.0).contains(&self.band) {
            return Err(Error::msg("band must be in [0, 1)"));
        }
        if !STRATEGIES.contains(&self.strategy.as_str()) {
            return Err(Error::msg(format!(
                "strategy must be one of {STRATEGIES:?}"
            )));
        }
        self.costs.validate()
    }
}

#[derive(Clone, Debug)]
pub struct SimResult {
    pub equity: Vec<Value>,
    pub trades: Vec<Value>,
    pub roundtrips: Vec<Value>,
    pub totals: HashMap<String, f64>,
    pub final_positions: HashMap<String, i64>,
    pub last_signal_unexecuted: Value,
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

fn tick_ts(bars: &Tick) -> i64 {
    bars.values().map(|b| b.ts).max().unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
pub fn simulate<F>(
    ticks: &[Tick],
    symbols: &[&str],
    mut weight_fn: F,
    costs: &CostModel,
    capital: f64,
    band: f64,
    hold: bool,
    initial_pending: Option<HashMap<String, f64>>,
    pending_signal_ts: Option<i64>,
) -> Result<SimResult>
where
    F: FnMut(usize, &Tick) -> Option<HashMap<String, f64>>,
{
    let mut cash = capital;
    let mut pos: HashMap<String, i64> = symbols.iter().map(|s| ((*s).to_string(), 0)).collect();
    let mut avg: HashMap<String, f64> = symbols.iter().map(|s| ((*s).to_string(), 0.0)).collect();
    let mut rt_pnl: HashMap<String, f64> =
        symbols.iter().map(|s| ((*s).to_string(), 0.0)).collect();
    let mut rt_entry: HashMap<String, i64> =
        symbols.iter().map(|s| ((*s).to_string(), 0)).collect();
    let mut trades = Vec::new();
    let mut roundtrips = Vec::new();
    let mut equity = Vec::new();
    let mut totals: HashMap<String, f64> = [
        "notional",
        "commission",
        "slippage",
        "sell_fees",
        "borrow",
        "interest",
    ]
    .into_iter()
    .map(|k| (k.to_string(), 0.0))
    .collect();
    let mut pending = initial_pending;
    let mut pending_ts = pending_signal_ts;

    for (i, bars) in ticks.iter().enumerate() {
        let ts = tick_ts(bars);
        if let Some(pending_w) = pending.clone() {
            let opens: HashMap<String, f64> = symbols
                .iter()
                .map(|s| ((*s).to_string(), bars[*s].open))
                .collect();
            let eq_open = cash
                + symbols
                    .iter()
                    .map(|s| pos[*s] as f64 * opens[*s])
                    .sum::<f64>();
            let mut orders: Vec<(String, i64)> = Vec::new();
            for s in symbols {
                let target =
                    (pending_w.get(*s).copied().unwrap_or(0.0) * eq_open / opens[*s]) as i64;
                let delta = target - pos[*s];
                if delta == 0 || (hold && pos[*s] != 0) {
                    continue;
                }
                if target != 0 && (delta.abs() as f64) * opens[*s] < band * eq_open {
                    continue;
                }
                orders.push(((*s).to_string(), delta));
            }
            orders.sort_by(|a, b| {
                let ab = a.1 > 0;
                let bb = b.1 > 0;
                ab.cmp(&bb).then(a.0.cmp(&b.0))
            });
            for (s, mut delta) in orders {
                let px = costs.fill_price(opens[&s], delta);
                if delta > 0 {
                    let afford = ((cash - costs.min_commission) / (px + costs.commission_per_share))
                        .floor() as i64;
                    delta = delta.min(afford.max(0));
                    if delta <= 0 {
                        continue;
                    }
                }
                let fee = costs.fees(delta, px);
                let comm = costs
                    .min_commission
                    .max(costs.commission_per_share * delta.abs() as f64);
                cash -= delta as f64 * px + fee;
                let notional = delta.abs() as f64 * px;
                *totals.get_mut("notional").unwrap() += notional;
                *totals.get_mut("commission").unwrap() += comm;
                *totals.get_mut("sell_fees").unwrap() += fee - comm;
                *totals.get_mut("slippage").unwrap() += (px - opens[&s]).abs() * delta.abs() as f64;
                let p = pos[&s];
                let row_pnl;
                if p == 0 || (p > 0) == (delta > 0) {
                    let new = p + delta;
                    avg.insert(
                        s.clone(),
                        (avg[&s] * (p.abs() as f64) + px * (delta.abs() as f64))
                            / (new.abs() as f64),
                    );
                    if p == 0 {
                        rt_entry.insert(s.clone(), ts);
                        rt_pnl.insert(s.clone(), 0.0);
                    }
                    pos.insert(s.clone(), new);
                    *rt_pnl.get_mut(&s).unwrap() -= fee;
                    row_pnl = -fee;
                } else {
                    let closed = delta.abs().min(p.abs());
                    let sign = if p > 0 { 1.0 } else { -1.0 };
                    let realised = (px - avg[&s]) * closed as f64 * sign;
                    pos.insert(s.clone(), p + delta);
                    row_pnl = realised - fee;
                    *rt_pnl.get_mut(&s).unwrap() += row_pnl;
                    let remainder = delta.abs() - closed;
                    if pos[&s] == 0 || remainder > 0 {
                        roundtrips.push(json!({
                            "symbol": s,
                            "side": if p > 0 { "long" } else { "short" },
                            "entry_ts": rt_entry[&s],
                            "exit_ts": ts,
                            "pnl": rt_pnl[&s],
                        }));
                        rt_pnl.insert(s.clone(), 0.0);
                        if remainder > 0 {
                            avg.insert(s.clone(), px);
                            rt_entry.insert(s.clone(), ts);
                        }
                    }
                }
                let signal_ts = pending_ts.or_else(|| {
                    if i > 0 {
                        Some(tick_ts(&ticks[i - 1]))
                    } else {
                        None
                    }
                });
                trades.push(json!({
                    "ts": ts,
                    "symbol": s,
                    "side": if delta > 0 { "buy" } else { "sell" },
                    "shares": delta.abs(),
                    "price": px,
                    "open": opens[&s],
                    "notional": notional,
                    "costs": fee,
                    "pnl": row_pnl,
                    "position_after": pos[&s],
                    "signal_ts": signal_ts,
                }));
            }
        }
        let short_val: f64 = symbols
            .iter()
            .filter(|s| pos[**s] < 0)
            .map(|s| -(pos[*s] as f64) * bars[*s].close)
            .sum();
        let borrow = costs.borrow_bps_annual / 1e4 / PERIODS_PER_YEAR * short_val;
        let interest = if cash > 0.0 {
            costs.cash_rate_annual / PERIODS_PER_YEAR * cash
        } else {
            0.0
        };
        cash += interest - borrow;
        *totals.get_mut("borrow").unwrap() += borrow;
        *totals.get_mut("interest").unwrap() += interest;
        let gross: f64 = symbols
            .iter()
            .map(|s| (pos[*s].abs() as f64) * bars[*s].close)
            .sum();
        let eq = cash
            + symbols
                .iter()
                .map(|s| pos[*s] as f64 * bars[*s].close)
                .sum::<f64>();
        equity.push(json!({"ts": ts, "equity": eq, "gross": gross}));
        pending = Some(weight_fn(i, bars).unwrap_or_default());
        pending_ts = Some(ts);
    }
    let last = pending
        .map(|m| {
            let mut o = Map::new();
            for (k, v) in m {
                o.insert(k, json!(v));
            }
            Value::Object(o)
        })
        .unwrap_or(json!({}));
    Ok(SimResult {
        equity,
        trades,
        roundtrips,
        totals,
        final_positions: pos,
        last_signal_unexecuted: last,
    })
}

fn stdev(xs: &[f64]) -> f64 {
    let n = xs.len();
    if n < 2 {
        return 0.0;
    }
    let m = xs.iter().sum::<f64>() / n as f64;
    (xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n as f64 - 1.0)).sqrt()
}

pub fn compute_stats(sim: &SimResult) -> Value {
    let eq: Vec<f64> = sim
        .equity
        .iter()
        .map(|e| e["equity"].as_f64().unwrap())
        .collect();
    let ts: Vec<i64> = sim
        .equity
        .iter()
        .map(|e| e["ts"].as_i64().unwrap())
        .collect();
    let start = eq[0];
    let total = eq[eq.len() - 1] / start - 1.0;
    let years = ((ts[ts.len() - 1] - ts[0]) as f64 / 86400.0 / 365.25).max(1e-9);
    let ann = if eq[eq.len() - 1] > 0.0 {
        (eq[eq.len() - 1] / start).powf(1.0 / years) - 1.0
    } else {
        -1.0
    };
    let mut peak = eq[0];
    let mut mdd: f64 = 0.0;
    for v in &eq {
        peak = peak.max(*v);
        mdd = mdd.min(v / peak - 1.0);
    }
    let rets: Vec<f64> = (1..eq.len()).map(|i| eq[i] / eq[i - 1] - 1.0).collect();
    let sd = stdev(&rets);
    let sharpe = if sd > 0.0 {
        (rets.iter().sum::<f64>() / rets.len() as f64) / sd * PERIODS_PER_YEAR.sqrt()
    } else {
        0.0
    };
    let rts = &sim.roundtrips;
    let wins = rts
        .iter()
        .filter(|r| r["pnl"].as_f64().unwrap_or(0.0) > 0.0)
        .count();
    let avg_eq = eq.iter().sum::<f64>() / eq.len() as f64;
    let win_rate = if rts.is_empty() {
        Value::Null
    } else {
        json!(wins as f64 / rts.len() as f64)
    };
    json!({
        "start_equity": start,
        "end_equity": eq[eq.len() - 1],
        "total_return": total,
        "annualized_return": ann,
        "max_drawdown": mdd,
        "sharpe": sharpe,
        "win_rate": win_rate,
        "round_trips": rts.len(),
        "trades": sim.trades.len(),
        "turnover_total": sim.totals["notional"] / avg_eq,
        "turnover_annual": sim.totals["notional"] / avg_eq / years,
        "avg_exposure": sim.equity.iter().map(|e| e["gross"].as_f64().unwrap()).sum::<f64>() / eq.iter().sum::<f64>(),
        "time_in_market": sim.equity.iter().filter(|e| e["gross"].as_f64().unwrap() > 0.0).count() as f64 / eq.len() as f64,
        "costs_total": sim.totals["commission"] + sim.totals["sell_fees"] + sim.totals["slippage"] + sim.totals["borrow"],
        "commission": sim.totals["commission"],
        "sell_fees": sim.totals["sell_fees"],
        "slippage": sim.totals["slippage"],
        "borrow": sim.totals["borrow"],
        "years": years,
        "bars": eq.len(),
    })
}

pub fn load_daily_ticks(source: &str, symbols: &[String]) -> Result<Vec<Tick>> {
    let feed = ReplayFeed::open(source, symbols)?;
    let ticks: Vec<Tick> = feed
        .ticks
        .into_iter()
        .filter(|t| symbols.iter().all(|s| t.contains_key(s)))
        .collect();
    if ticks.len() < 120 {
        return Err(Error::msg(
            "need at least 120 daily bars covering both SPY and QQQ",
        ));
    }
    let stamps: Vec<i64> = ticks.iter().map(tick_ts).collect();
    let mut gaps: Vec<i64> = stamps.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort();
    if gaps[gaps.len() / 2] < 18 * 3600 {
        return Err(Error::msg(
            "the backtest needs DAILY bars (this data is intraday)",
        ));
    }
    Ok(ticks)
}

pub fn signals(ticks: &[Tick], workspace: &Path) -> Result<Vec<Value>> {
    let mut pipe = StreamPipeline::open(workspace)?;
    if pipe.signal_sink_count() != 1 {
        return Err(Error::msg(
            "backtest workspace needs exactly one mbtsink glyph",
        ));
    }
    let mut sig = Vec::new();
    for bars in ticks {
        pipe.push(bars)?;
        sig.push(pipe.last_signal().unwrap_or(json!({})));
    }
    Ok(sig)
}

fn config_json(cfg: &BacktestConfig) -> Value {
    json!({
        "capital": cfg.capital,
        "band": cfg.band,
        "costs": {
            "commission_per_share": cfg.costs.commission_per_share,
            "min_commission": cfg.costs.min_commission,
            "slippage_bps": cfg.costs.slippage_bps,
            "sell_fee_bps": cfg.costs.sell_fee_bps,
            "borrow_bps_annual": cfg.costs.borrow_bps_annual,
            "cash_rate_annual": cfg.costs.cash_rate_annual,
        },
        "strategy": cfg.strategy,
    })
}

pub fn run_backtest(
    ticks: &[Tick],
    config: &BacktestConfig,
    data_label: &str,
    synthetic: bool,
    workspace: Option<&Path>,
) -> Result<Value> {
    config.validate()?;
    let ws = match workspace {
        Some(p) => p.to_path_buf(),
        None => backtest_workspace()?,
    };
    let symbols = ["SPY", "QQQ"];
    let sigs = signals(ticks, &ws)?;
    let mut sims: HashMap<String, SimResult> = HashMap::new();
    for name in STRATEGIES {
        let sim = simulate(
            ticks,
            &symbols,
            |i, _b| {
                let s = &sigs[i];
                if s.as_object().map(|o| o.is_empty()).unwrap_or(true) && !s.is_object() {
                    None
                } else {
                    s.get(name).map(weights_from_value)
                }
            },
            &config.costs,
            config.capital,
            config.band,
            false,
            None,
            None,
        )?;
        sims.insert(name.to_string(), sim);
    }
    let base = [
        ("bh", "Buy & hold 50/50", json!({"SPY": 0.5, "QQQ": 0.5})),
        ("spy", "Buy & hold SPY", json!({"SPY": 1.0})),
        ("qqq", "Buy & hold QQQ", json!({"QQQ": 1.0})),
    ];
    for (key, _label, w) in &base {
        let ww = weights_from_value(w);
        let sim = simulate(
            ticks,
            &symbols,
            |i, _b| {
                if i == 0 {
                    Some(ww.clone())
                } else {
                    None
                }
            },
            &config.costs,
            config.capital,
            config.band,
            true,
            None,
            None,
        )?;
        sims.insert((*key).to_string(), sim);
    }
    let mut stats = Map::new();
    for (k, v) in &sims {
        stats.insert(k.clone(), compute_stats(v));
    }
    let n = ticks.len();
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
    Ok(json!({
        "config": config_json(config),
        "data_label": data_label,
        "synthetic": synthetic,
        "disclaimer": DISCLAIMER,
        "lookahead_note": LOOKAHEAD_NOTE,
        "synthetic_note": if synthetic { json!(SYNTHETIC_NOTE) } else { Value::Null },
        "default": config.strategy,
        "labels": strategy_labels(),
        "first_ts": tick_ts(&ticks[0]),
        "last_ts": tick_ts(&ticks[ticks.len()-1]),
        "stats": stats,
        "baselines": {
            "bh": "Buy & hold 50/50",
            "spy": "Buy & hold SPY",
            "qqq": "Buy & hold QQQ",
        },
        "equity": equity,
        "trades": trades,
        "roundtrips": roundtrips,
        "signals_computed": sigs.iter().filter(|s| s.as_object().map(|o| !o.is_empty()).unwrap_or(false)).count(),
    }))
}

fn pct(v: Option<f64>) -> String {
    match v {
        None => "n/a".into(),
        Some(v) => format!("{:+.2}%", v * 100.0),
    }
}

pub fn format_report(result: &Value, strategy: Option<&str>) -> String {
    let strategy = strategy.unwrap_or_else(|| result["default"].as_str().unwrap_or("combo"));
    let d = |t: i64| {
        Utc.timestamp_opt(t, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    };
    let labels = &result["labels"];
    let cols = [
        (strategy, labels[strategy].as_str().unwrap_or(strategy)),
        ("bh", "Buy & hold 50/50"),
        ("spy", "B&H SPY"),
        ("qqq", "B&H QQQ"),
    ];
    let st = &result["stats"];
    type RowFn = Box<dyn Fn(&Value) -> String>;
    let rows: Vec<(&str, RowFn)> = vec![
        (
            "Total return",
            Box::new(|s| pct(s["total_return"].as_f64())),
        ),
        (
            "Annualized return",
            Box::new(|s| pct(s["annualized_return"].as_f64())),
        ),
        (
            "Max drawdown",
            Box::new(|s| pct(s["max_drawdown"].as_f64())),
        ),
        (
            "Sharpe (rf=0, daily)",
            Box::new(|s| format!("{:.2}", s["sharpe"].as_f64().unwrap_or(0.0))),
        ),
        (
            "Win rate (round trips)",
            Box::new(|s| {
                if s["win_rate"].is_null() {
                    "n/a".into()
                } else {
                    format!("{:.1}%", s["win_rate"].as_f64().unwrap() * 100.0)
                }
            }),
        ),
        (
            "Round trips",
            Box::new(|s| s["round_trips"].as_i64().unwrap_or(0).to_string()),
        ),
        (
            "Trades (fills)",
            Box::new(|s| s["trades"].as_i64().unwrap_or(0).to_string()),
        ),
        (
            "Turnover / yr (x equity)",
            Box::new(|s| format!("{:.2}x", s["turnover_annual"].as_f64().unwrap_or(0.0))),
        ),
        (
            "Avg exposure",
            Box::new(|s| format!("{:.0}%", s["avg_exposure"].as_f64().unwrap_or(0.0) * 100.0)),
        ),
        (
            "Time in market",
            Box::new(|s| {
                format!(
                    "{:.0}%",
                    s["time_in_market"].as_f64().unwrap_or(0.0) * 100.0
                )
            }),
        ),
        (
            "Costs paid (USD)",
            Box::new(|s| format_commas(s["costs_total"].as_f64().unwrap_or(0.0))),
        ),
        (
            "End equity (USD)",
            Box::new(|s| format_commas(s["end_equity"].as_f64().unwrap_or(0.0))),
        ),
    ];
    let w0 = rows.iter().map(|r| r.0.len()).max().unwrap_or(0) + 2;
    let bars = st[strategy]["bars"].as_i64().unwrap_or(0);
    let years = st[strategy]["years"].as_f64().unwrap_or(0.0);
    let mut lines = vec![
        format!(
            "Backtest {} to {}  ({} daily bars, {:.1} yrs)",
            d(result["first_ts"].as_i64().unwrap_or(0)),
            d(result["last_ts"].as_i64().unwrap_or(0)),
            bars,
            years
        ),
        format!("Data: {}", result["data_label"].as_str().unwrap_or("")),
        String::new(),
        result["synthetic_note"].as_str().unwrap_or("").to_string(),
        result["lookahead_note"].as_str().unwrap_or("").to_string(),
        String::new(),
        format!(
            "{}{}",
            " ".repeat(w0),
            cols.iter()
                .map(|c| format!("{:>32}", c.1.chars().take(30).collect::<String>()))
                .collect::<String>()
        ),
    ];
    for (name, f) in &rows {
        let mut line = format!("{name:<w0$}");
        for (k, _) in &cols {
            line.push_str(&format!("{:>32}", f(&st[*k])));
        }
        lines.push(line);
    }
    let c = &result["config"]["costs"];
    lines.push(String::new());
    lines.push(format!(
        "Costs: ${}/share (min ${}/order), {} bp adverse slippage per fill, {} bp sell fees, {} bp/yr borrow on shorts, cash earns {}%. Whole shares; rebalances under {:.0}% of equity are skipped.",
        py_num(c["commission_per_share"].as_f64().unwrap_or(0.0)),
        py_num(c["min_commission"].as_f64().unwrap_or(0.0)),
        py_num(c["slippage_bps"].as_f64().unwrap_or(0.0)),
        py_num(c["sell_fee_bps"].as_f64().unwrap_or(0.0)),
        py_num(c["borrow_bps_annual"].as_f64().unwrap_or(0.0)),
        py_num(c["cash_rate_annual"].as_f64().unwrap_or(0.0)),
        result["config"]["band"].as_f64().unwrap_or(0.0) * 100.0
    ));
    lines.push("Turnover = total traded notional (buys + sells) / average equity / years.".into());
    lines.push("Analysis only. This tool never places orders.".into());
    lines.push(String::new());
    lines.push(
        result["disclaimer"]
            .as_str()
            .unwrap_or(DISCLAIMER)
            .to_string(),
    );
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if !l.is_empty() || i == 0 || !lines[i - 1].is_empty() {
            out.push(l.clone());
        }
    }
    out.join("\n")
}

fn py_num(v: f64) -> String {
    // Match Python's default float formatting in f-strings (`{1.0}` -> `1.0`).
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        let s = format!("{v}");
        s
    }
}

pub fn format_commas_pub(v: f64) -> String {
    format_commas(v)
}

fn format_commas(v: f64) -> String {
    let n = python_round(v, 0) as i64;
    let sign = if n < 0 { "-" } else { "" };
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{}", out.chars().rev().collect::<String>())
}

pub fn default_workspace() -> Result<PathBuf> {
    backtest_workspace()
}
