// Copyright 2026 Roy Woods
use market_demo::feeds::{default_symbols, ReplayFeed};
use market_demo::paths::{market_workspace, repo_root};
use market_demo::server::start_server;
use market_demo::workspace::{parse_workspace, StreamPipeline};
use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;

fn run_sample() -> StreamPipeline {
    let feed = ReplayFeed::open("sample", &default_symbols()).unwrap();
    let mut p = StreamPipeline::open(&market_workspace().unwrap()).unwrap();
    p.run_replay(&feed.ticks, 0.0, None, |_| {}, || false)
        .unwrap();
    p
}

#[test]
fn test_replay_is_deterministic() {
    let a = run_sample().chart_snapshot();
    let b = run_sample().chart_snapshot();
    assert_eq!(a, b);
    assert_eq!(a["points"].as_array().unwrap().len(), 390);
    let kinds: std::collections::BTreeSet<_> = a["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["kind"].as_str().unwrap().to_string())
        .collect();
    assert!(kinds.contains("ma_cross_up"));
    assert!(kinds.contains("ma_cross_down"));
    assert!(kinds.contains("vol_spike"));
    let corr = a["points"].as_array().unwrap().last().unwrap()["corr"]
        .as_f64()
        .unwrap();
    assert!((-1.0..=1.0).contains(&corr) && corr > 0.8);
}

#[test]
fn test_workspace_wiring_matches_direct_glyph_math() {
    let feed = ReplayFeed::open("sample", &default_symbols()).unwrap();
    let p = run_sample();
    let (f, s) = market_demo::workspace::replay_direct_ma(&feed.ticks, 12, 30).unwrap();
    let last = p.chart_snapshot()["points"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["fast"], f);
    assert_eq!(last["slow"], s);
}

#[test]
fn test_replay_speed_and_max_ticks() {
    let feed = ReplayFeed::open("sample", &default_symbols()).unwrap();
    let mut sleeps = Vec::new();
    let mut p = StreamPipeline::open(&market_workspace().unwrap()).unwrap();
    let n = p
        .run_replay(&feed.ticks, 4.0, Some(5), |s| sleeps.push(s), || false)
        .unwrap();
    assert_eq!(n, 5);
    assert_eq!(sleeps, vec![0.25; 5]);
}

#[test]
fn test_replay_rejects_bad_csv() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("x.csv");
    fs::write(
        &bad,
        "timestamp,symbol,open,high,low,close,volume\n1,TSLA,1,1,1,1,1\n",
    )
    .unwrap();
    assert!(ReplayFeed::open(bad.to_str().unwrap(), &default_symbols()).is_err());
    fs::write(&bad, "a,b\n1,2\n").unwrap();
    assert!(ReplayFeed::open(bad.to_str().unwrap(), &default_symbols()).is_err());
    assert!(ReplayFeed::open(
        dir.path().join("missing.csv").to_str().unwrap(),
        &default_symbols()
    )
    .is_err());
    assert!(ReplayFeed::open("sample", &["AAPL".into()]).is_err());
}

#[test]
fn test_workspace_rejects_foreign_glyphs() {
    let dir = tempfile::tempdir().unwrap();
    let wk = dir.path().join("w.wk");
    let mut text = fs::read_to_string(market_workspace().unwrap()).unwrap();
    text.push_str("\nGlyph:DATAMANIP:kadd:9:0:0::kadd\n");
    fs::write(&wk, text).unwrap();
    assert!(StreamPipeline::open(&wk).is_err());
    let _ = parse_workspace(&wk).unwrap();
}

#[test]
fn test_chart_server_localhost_only() {
    let p = run_sample();
    let snap = p.chart_snapshot();
    let srv = start_server(Box::new(move || snap.clone()), 0, "replay", None).unwrap();
    assert_eq!(srv.addr.ip().to_string(), "127.0.0.1");
    let body = http_get(srv.addr.port(), "/api/state");
    let data: Value = serde_json::from_str(&body.1).unwrap();
    assert_eq!(data["points"].as_array().unwrap().len(), 390);
    assert!(body.0.contains("default-src 'self'"));
    let html = http_get(srv.addr.port(), "/");
    assert!(html.1.contains("app.js"));
    let trav = http_get_status(srv.addr.port(), "/../../etc/passwd");
    assert_eq!(trav, 404);
    srv.shutdown();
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

fn http_get_status(port: u16, path: &str) -> u16 {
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

#[test]
fn test_cli_replay() {
    let code = market_demo::cli::run_from([
        "market_demo",
        "--replay",
        "sample",
        "--speed",
        "0",
        "--no-server",
    ])
    .unwrap();
    assert_eq!(code, 0);
}

#[test]
fn test_cli_rejects_symbol() {
    assert!(market_demo::cli::run_from([
        "market_demo",
        "--replay",
        "sample",
        "--symbols",
        "SPY,GME",
        "--no-server"
    ])
    .is_err());
}

#[test]
fn test_no_order_or_trading_code() {
    let root = repo_root().unwrap();
    let mut src = String::new();
    for entry in walk(&root.join("rust/crates/market_demo/src")) {
        if entry.extension().and_then(|s| s.to_str()) == Some("rs") {
            src.push_str(&fs::read_to_string(entry).unwrap().to_lowercase());
        }
    }
    for word in [
        "/v2/orders",
        "submit_order",
        "place_order",
        "paper-api",
        "api.alpaca.markets",
    ] {
        assert!(!src.contains(word), "{word}");
    }
}

fn walk(dir: &PathBuf) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}
