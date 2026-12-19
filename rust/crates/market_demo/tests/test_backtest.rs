// Copyright 2026 Roy Woods
use market_demo::backtest::{
    compute_stats, format_report, load_daily_ticks, run_backtest, signals, simulate,
    BacktestConfig, CostModel, SimResult, DISCLAIMER,
};
use market_demo::feeds::{default_symbols, ReplayFeed, FIELDS};
use market_demo::glyphs::{Glyph, Param, Params, Strategy};
use market_demo::server::start_server;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;

const DAY: i64 = 86400;

fn mk_ticks(n: usize, open_step: f64) -> Vec<market_demo::feeds::Tick> {
    (0..n)
        .map(|i| {
            let ts = 1_600_000_000 + i as i64 * DAY;
            let mut t = market_demo::feeds::Tick::new();
            for s in ["SPY", "QQQ"] {
                let bump = if s == "QQQ" { 10.0 } else { 0.0 };
                t.insert(
                    s.into(),
                    market_demo::feeds::Bar {
                        ts,
                        open: 100.0 + i as f64 * open_step + bump,
                        high: 200.0,
                        low: 1.0,
                        close: 100.5 + i as f64 * open_step + bump,
                        volume: 1.0,
                    },
                );
            }
            t
        })
        .collect()
}

fn sticky(
    schedule: HashMap<usize, HashMap<String, f64>>,
) -> impl FnMut(usize, &market_demo::feeds::Tick) -> Option<HashMap<String, f64>> {
    let mut cur = HashMap::new();
    move |i, _| {
        if let Some(v) = schedule.get(&i) {
            cur = v.clone();
        }
        Some(cur.clone())
    }
}

fn w(pairs: &[(&str, f64)]) -> HashMap<String, f64> {
    pairs.iter().map(|(k, v)| ((*k).to_string(), *v)).collect()
}

#[test]
fn test_signal_on_bar_close_fills_at_next_bar_open() {
    let ticks = mk_ticks(10, 1.0);
    let mut seen = Vec::new();
    let mut sticky_fn = sticky(HashMap::from([
        (3, w(&[("SPY", 0.5)])),
        (6, HashMap::new()),
    ]));
    let sim = simulate(
        &ticks,
        &["SPY", "QQQ"],
        |i, bars| {
            seen.push((i, bars["SPY"].close));
            sticky_fn(i, bars)
        },
        &CostModel {
            slippage_bps: 10.0,
            ..CostModel::default()
        },
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    assert_eq!(sim.trades.len(), 2);
    let buy = &sim.trades[0];
    let sell = &sim.trades[1];
    assert_eq!(buy["side"], "buy");
    assert_eq!(sell["side"], "sell");
    assert_eq!(buy["ts"], ticks[4]["SPY"].ts);
    assert_eq!(buy["signal_ts"], ticks[3]["SPY"].ts);
    assert_eq!(buy["open"].as_f64().unwrap(), 104.0);
    assert!((buy["price"].as_f64().unwrap() - 104.0 * 1.001).abs() < 1e-9);
    assert_eq!(sell["ts"], ticks[7]["SPY"].ts);
    assert!((sell["price"].as_f64().unwrap() - 107.0 * 0.999).abs() < 1e-9);
    assert!(sim
        .trades
        .iter()
        .all(|t| t["ts"].as_i64() > t["signal_ts"].as_i64()));
    assert_eq!(
        seen.iter().map(|x| x.0).collect::<Vec<_>>(),
        (0..10).collect::<Vec<_>>()
    );
}

#[test]
fn test_final_bar_signal_is_never_traded() {
    let ticks = mk_ticks(10, 1.0);
    let sim = simulate(
        &ticks,
        &["SPY", "QQQ"],
        |i, _| {
            if i == 9 {
                Some(w(&[("SPY", 1.0)]))
            } else {
                Some(HashMap::new())
            }
        },
        &CostModel::zero(),
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    assert!(sim.trades.is_empty());
    assert_eq!(sim.last_signal_unexecuted["SPY"], 1.0);
}

#[test]
fn test_strategy_signals_use_no_future_data() {
    let ticks = load_daily_ticks("sample_1d", &default_symbols()).unwrap();
    let full = signals(&ticks, &market_demo::paths::backtest_workspace().unwrap()).unwrap();
    let cut = 700;
    let trunc = signals(
        &ticks[..cut],
        &market_demo::paths::backtest_workspace().unwrap(),
    )
    .unwrap();
    assert_eq!(trunc, full[..cut]);
    let mut poisoned = ticks.clone();
    for tick in poisoned.iter_mut().skip(cut) {
        for b in tick.values_mut() {
            b.open *= 3.0;
            b.close *= 0.2;
            b.high *= 3.0;
        }
    }
    let p = signals(
        &poisoned,
        &market_demo::paths::backtest_workspace().unwrap(),
    )
    .unwrap();
    assert_eq!(&p[..cut], &full[..cut]);
}

#[test]
fn test_cost_model_pieces() {
    let c = CostModel {
        commission_per_share: 0.01,
        min_commission: 1.0,
        slippage_bps: 5.0,
        sell_fee_bps: 1.0,
        borrow_bps_annual: 25.0,
        cash_rate_annual: 0.0,
    };
    assert!((c.fill_price(100.0, 10) - 100.05).abs() < 1e-12);
    assert!((c.fill_price(100.0, -10) - 99.95).abs() < 1e-12);
    assert_eq!(c.fees(50, 100.0), 1.0);
    assert!((c.fees(500, 100.0) - 5.0).abs() < 1e-12);
    assert!((c.fees(-500, 100.0) - (5.0 + 0.0001 * 100.0 * 500.0)).abs() < 1e-9);
    let bad = CostModel {
        slippage_bps: -1.0,
        ..CostModel::default()
    };
    assert!(bad.validate().is_err());
    let bad = CostModel {
        commission_per_share: f64::NAN,
        ..CostModel::default()
    };
    assert!(bad.validate().is_err());
}

#[test]
fn test_costs_reduce_final_equity_and_are_accounted() {
    let ticks = mk_ticks(30, 1.0);
    let sched = HashMap::from([(2, w(&[("SPY", 0.5), ("QQQ", 0.5)])), (20, HashMap::new())]);
    let free = simulate(
        &ticks,
        &["SPY", "QQQ"],
        sticky(sched.clone()),
        &CostModel::zero(),
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    let paid = simulate(
        &ticks,
        &["SPY", "QQQ"],
        sticky(sched),
        &CostModel::default(),
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    assert!(
        paid.equity.last().unwrap()["equity"].as_f64().unwrap()
            < free.equity.last().unwrap()["equity"].as_f64().unwrap()
    );
    let t = &paid.totals;
    assert!(t["commission"] >= 4.0 && t["slippage"] > 0.0 && t["sell_fees"] > 0.0);
}

#[test]
fn test_borrow_charged_on_shorts_only() {
    let ticks = mk_ticks(30, 1.0);
    let costs = CostModel {
        commission_per_share: 0.0,
        min_commission: 0.0,
        slippage_bps: 0.0,
        sell_fee_bps: 0.0,
        borrow_bps_annual: 100.0,
        cash_rate_annual: 0.0,
    };
    let sim = simulate(
        &ticks,
        &["SPY", "QQQ"],
        sticky(HashMap::from([(1, w(&[("SPY", -0.5)]))])),
        &costs,
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    assert!(sim.totals["borrow"] > 0.0);
    let flat = simulate(
        &ticks,
        &["SPY", "QQQ"],
        sticky(HashMap::from([(1, w(&[("SPY", 0.5)]))])),
        &costs,
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    assert_eq!(flat.totals["borrow"], 0.0);
}

#[test]
fn test_rebalance_band_skips_small_trades_but_exits_always_trade() {
    let ticks = mk_ticks(12, 1.0);
    let sim = simulate(
        &ticks,
        &["SPY", "QQQ"],
        sticky(HashMap::from([
            (0, w(&[("SPY", 0.5)])),
            (3, w(&[("SPY", 0.51)])),
            (6, w(&[("SPY", 0.0)])),
        ])),
        &CostModel::zero(),
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    let sides: Vec<_> = sim
        .trades
        .iter()
        .map(|t| t["side"].as_str().unwrap())
        .collect();
    assert_eq!(sides, vec!["buy", "sell"]);
    assert_eq!(sim.final_positions["SPY"], 0);
}

#[test]
fn test_buy_and_hold_never_rebalances_and_whole_shares() {
    let ticks = mk_ticks(20, 1.0);
    let sim = simulate(
        &ticks,
        &["SPY", "QQQ"],
        |_, _| Some(w(&[("SPY", 1.0)])),
        &CostModel::default(),
        100_000.0,
        0.05,
        true,
        None,
        None,
    )
    .unwrap();
    assert_eq!(sim.trades.len(), 1);
    assert!(sim.trades[0]["shares"].as_i64().is_some());
    assert_eq!(sim.trades[0]["ts"], ticks[1]["SPY"].ts);
}

#[test]
fn test_stats_on_a_known_curve() {
    let eq = [100.0, 110.0, 99.0, 108.9];
    let sim = SimResult {
        equity: eq
            .iter()
            .enumerate()
            .map(|(i, v)| json!({"ts": 1_600_000_000 + i as i64 * (DAY as f64 * 91.3125) as i64, "equity": v, "gross": v}))
            .collect(),
        trades: vec![json!(1), json!(2), json!(3)],
        roundtrips: vec![json!({"pnl": 5}), json!({"pnl": -1}), json!({"pnl": 2}), json!({"pnl": 0})],
        totals: HashMap::from([
            ("notional".into(), 300.0),
            ("commission".into(), 1.0),
            ("sell_fees".into(), 0.0),
            ("slippage".into(), 0.0),
            ("borrow".into(), 0.0),
            ("interest".into(), 0.0),
        ]),
        final_positions: HashMap::new(),
        last_signal_unexecuted: json!({}),
    };
    // timestamps must match Python: 1600000000 + i * DAY * 91.3125
    let sim = SimResult {
        equity: eq
            .iter()
            .enumerate()
            .map(|(i, v)| {
                json!({"ts": 1_600_000_000i64 + ((i as f64) * DAY as f64 * 91.3125) as i64, "equity": v, "gross": v})
            })
            .collect(),
        ..sim
    };
    let s = compute_stats(&sim);
    assert!((s["total_return"].as_f64().unwrap() - 0.089).abs() < 1e-12);
    assert!((s["max_drawdown"].as_f64().unwrap() - (99.0 / 110.0 - 1.0)).abs() < 1e-12);
    assert!((s["win_rate"].as_f64().unwrap() - 0.5).abs() < 1e-12);
    assert_eq!(s["round_trips"], 4);
    assert_eq!(s["trades"], 3);
}

#[test]
fn test_round_trips_and_flip_pnl() {
    let ticks = mk_ticks(10, 1.0);
    let sim = simulate(
        &ticks,
        &["SPY", "QQQ"],
        sticky(HashMap::from([
            (0, w(&[("SPY", 0.5)])),
            (2, w(&[("SPY", -0.5)])),
            (5, HashMap::new()),
        ])),
        &CostModel::zero(),
        100_000.0,
        0.05,
        false,
        None,
        None,
    )
    .unwrap();
    let sides: Vec<_> = sim
        .trades
        .iter()
        .map(|t| t["side"].as_str().unwrap())
        .collect();
    assert_eq!(sides, vec!["buy", "sell", "buy"]);
    let rs: Vec<_> = sim
        .roundtrips
        .iter()
        .map(|r| r["side"].as_str().unwrap())
        .collect();
    assert_eq!(rs, vec!["long", "short"]);
    assert!(sim.trades[1]["position_after"].as_i64().unwrap() < 0);
    assert!(sim.roundtrips[0]["pnl"].as_f64().unwrap() > 0.0);
    assert!(sim.roundtrips[1]["pnl"].as_f64().unwrap() < 0.0);
}

fn bar(ts: i64, c: f64) -> Value {
    json!({"ts": ts, "open": c, "high": c, "low": c, "close": c, "volume": 1})
}

#[test]
fn test_ma_weights_are_vol_sized_and_capped() {
    let mut p = Params::new();
    p.insert("tvol".into(), Param::Float(0.15));
    p.insert("cap".into(), Param::Float(1.0));
    let mut g = Strategy::new(&p).unwrap();
    let bars = json!({"SPY": bar(1, 100.0), "QQQ": bar(1, 100.0)});
    let mut inp = HashMap::new();
    inp.insert("bars".into(), bars.clone());
    inp.insert("fast".into(), json!({"SPY": 2, "QQQ": 2}));
    inp.insert("slow".into(), json!({"SPY": 1, "QQQ": 3}));
    inp.insert("vol".into(), json!({"SPY": 0.30, "QQQ": 0.30}));
    inp.insert("z".into(), Value::Null);
    let out = g.step(&inp).unwrap()["o"].clone();
    assert!((out["ma"]["SPY"].as_f64().unwrap() - 0.25).abs() < 1e-12);
    assert_eq!(out["ma"]["QQQ"], 0.0);
}

#[test]
fn test_pairs_state_machine() {
    let mut p = Params::new();
    p.insert("entry".into(), Param::Float(2.0));
    p.insert("exit".into(), Param::Float(0.5));
    p.insert("stop".into(), Param::Float(4.0));
    p.insert("pw".into(), Param::Float(0.5));
    let mut g = Strategy::new(&p).unwrap();
    let z = |g: &mut Strategy, v: Value| {
        let mut inp = HashMap::new();
        inp.insert(
            "bars".into(),
            json!({"SPY": bar(1, 1.0), "QQQ": bar(1, 1.0)}),
        );
        inp.insert("z".into(), v);
        g.step(&inp).unwrap()["o"]["pairs"].clone()
    };
    assert_eq!(z(&mut g, Value::Null), json!({"SPY": 0.0, "QQQ": 0.0}));
    assert_eq!(z(&mut g, json!(1.0)), json!({"SPY": 0.0, "QQQ": 0.0}));
    assert_eq!(z(&mut g, json!(-2.5)), json!({"SPY": 0.5, "QQQ": -0.5}));
    assert_eq!(z(&mut g, json!(-1.0))["SPY"], 0.5);
    assert_eq!(z(&mut g, json!(-0.2)), json!({"SPY": 0.0, "QQQ": 0.0}));
    assert_eq!(z(&mut g, json!(2.5)), json!({"SPY": -0.5, "QQQ": 0.5}));
    assert_eq!(z(&mut g, json!(4.5)), json!({"SPY": 0.0, "QQQ": 0.0}));
    assert_eq!(z(&mut g, json!(3.0)), json!({"SPY": 0.0, "QQQ": 0.0}));
    assert_eq!(z(&mut g, json!(1.0)), json!({"SPY": 0.0, "QQQ": 0.0}));
    assert_eq!(z(&mut g, json!(-2.2))["SPY"], 0.5);
}

#[test]
fn test_strategy_param_validation() {
    let mut p = Params::new();
    p.insert("entry".into(), Param::Float(1.0));
    p.insert("exit".into(), Param::Float(1.5));
    assert!(Strategy::new(&p).is_err());
    let mut p = Params::new();
    p.insert("cap".into(), Param::Float(2.0));
    assert!(Strategy::new(&p).is_err());
}

#[test]
fn test_sample_backtest_is_offline_deterministic_and_labelled() {
    let ticks = load_daily_ticks("sample_1d", &default_symbols()).unwrap();
    assert_eq!(ticks.len(), 2000);
    let a = run_backtest(&ticks, &BacktestConfig::default(), "s", true, None).unwrap();
    let b = run_backtest(&ticks, &BacktestConfig::default(), "s", true, None).unwrap();
    assert_eq!(a, b);
    assert_eq!(a["synthetic"], true);
    assert!(a["synthetic_note"].as_str().unwrap().contains("SYNTHETIC"));
    assert_eq!(a["disclaimer"], DISCLAIMER);
    for k in ["ma", "pairs", "combo", "bh", "spy", "qqq"] {
        let s = &a["stats"][k];
        let dd = s["max_drawdown"].as_f64().unwrap();
        assert!(dd > -1.0 && dd <= 0.0);
        assert_eq!(s["bars"], 2000);
    }
    assert_eq!(a["stats"]["bh"]["trades"], 2);
    assert_eq!(a["stats"]["spy"]["trades"], 1);
    assert_eq!(a["equity"].as_array().unwrap().len(), 2000);
}

#[test]
fn test_cli_backtest_sample_prints_report_and_writes_files() {
    let dir = tempfile::tempdir().unwrap();
    let code = market_demo::cli::run_from([
        "market_demo",
        "--backtest",
        "sample",
        "--no-server",
        "--report",
        dir.path().to_str().unwrap(),
        "--strategy",
        "ma",
    ])
    .unwrap();
    assert_eq!(code, 0);
    let report = fs::read_to_string(dir.path().join("report.txt")).unwrap();
    assert_eq!(report.matches(DISCLAIMER).count(), 1);
    assert!(fs::read_to_string(dir.path().join("equity.csv"))
        .unwrap()
        .starts_with("ts,"));
    assert!(fs::read_to_string(dir.path().join("trades_ma.csv"))
        .unwrap()
        .starts_with("ts,symbol,side"));
    let res: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("result.json")).unwrap()).unwrap();
    assert_eq!(res["default"], "ma");
}

#[test]
fn test_cli_rejects_bad_input() {
    assert!(market_demo::cli::run_from([
        "market_demo",
        "--backtest",
        "sample",
        "--no-server",
        "--symbols",
        "SPY"
    ])
    .is_err());
    assert!(market_demo::cli::run_from([
        "market_demo",
        "--backtest",
        "/etc/passwd",
        "--no-server"
    ])
    .is_err());
    assert!(market_demo::cli::run_from([
        "market_demo",
        "--backtest",
        "sample",
        "--no-server",
        "--capital",
        "5"
    ])
    .is_err());
}

#[test]
fn test_backtest_server_serves_result_page_and_disclaimer() {
    let res = run_backtest(
        &load_daily_ticks("sample_1d", &default_symbols()).unwrap(),
        &BacktestConfig::default(),
        "s",
        true,
        None,
    )
    .unwrap();
    let srv = start_server(Box::new(|| json!({})), 0, "backtest", Some(res)).unwrap();
    let (head, body) = http_get(srv.addr.port(), "/api/backtest");
    let data: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(data["disclaimer"], DISCLAIMER);
    assert!(
        head.contains("Content-Security-Policy")
            || head.to_lowercase().contains("content-security-policy")
    );
    let html = http_get(srv.addr.port(), "/").1;
    assert!(html.contains("backtest.js"));
    assert!(html.contains("Analysis only"));
    assert!(http_get(srv.addr.port(), "/backtest.js")
        .1
        .contains("/api/backtest"));
    assert_eq!(http_status(srv.addr.port(), "/api/state"), 404);
    assert_eq!(srv.addr.ip().to_string(), "127.0.0.1");
    srv.shutdown();
}

#[test]
fn test_fetched_rows_replay_through_the_backtest() {
    let ticks = load_daily_ticks("sample_1d", &default_symbols()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.csv");
    let mut w = csv::Writer::from_path(&path).unwrap();
    w.write_record(FIELDS).unwrap();
    for t in ticks.iter().take(300) {
        for s in ["SPY", "QQQ"] {
            let b = &t[s];
            w.write_record([
                b.ts.to_string(),
                s.into(),
                b.open.to_string(),
                b.high.to_string(),
                b.low.to_string(),
                b.close.to_string(),
                (b.volume as i64).to_string(),
            ])
            .unwrap();
        }
    }
    w.flush().unwrap();
    let cfg = BacktestConfig {
        strategy: "ma".into(),
        ..BacktestConfig::default()
    };
    let res = run_backtest(
        &load_daily_ticks(path.to_str().unwrap(), &default_symbols()).unwrap(),
        &cfg,
        "csv",
        false,
        None,
    )
    .unwrap();
    assert_eq!(res["default"], "ma");
    assert_eq!(res["equity"].as_array().unwrap().len(), 300);
    assert!(load_daily_ticks("sample", &default_symbols()).is_err());
    let _ = format_report(&res, Some("ma"));
    let _ = ReplayFeed::open("sample", &default_symbols()).unwrap();
}

fn http_get(port: u16, path: &str) -> (String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    let (head, body) = buf.split_once("\r\n\r\n").unwrap();
    (head.to_string(), body.to_string())
}

fn http_status(port: u16, path: &str) -> u16 {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    buf.split_whitespace().nth(1).unwrap().parse().unwrap()
}
