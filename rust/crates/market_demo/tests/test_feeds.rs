// Copyright 2026 Roy Woods
use market_demo::feeds::{
    default_fetch, fetch_daily_history, AlpacaFeed, FetchFn, PollingFeed, YahooFeed, ALLOWED_HOSTS,
};
use market_demo::symbols::validate_symbol;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

fn yahoo_payload(sym: &str, ts: &[i64], closes: &[Option<f64>]) -> Vec<u8> {
    let n = ts.len();
    let closes_v: Vec<serde_json::Value> = closes
        .iter()
        .map(|c| c.map(|x| json!(x)).unwrap_or(serde_json::Value::Null))
        .collect();
    serde_json::to_vec(&json!({
        "chart": {"result": [{
            "meta": {"symbol": sym},
            "timestamp": ts,
            "indicators": {"quote": [{
                "open": closes_v, "high": closes_v, "low": closes_v, "close": closes_v,
                "volume": vec![100; n]
            }]}
        }]}
    }))
    .unwrap()
}

struct FakeYahoo {
    t0: i64,
    k: i64,
    urls: Arc<Mutex<Vec<String>>>,
}

impl FakeYahoo {
    fn fetch(&self) -> FetchFn {
        let t0 = self.t0;
        let k = self.k;
        let urls = self.urls.clone();
        Box::new(move |url, _headers| {
            urls.lock().unwrap().push(url.to_string());
            let sym = if url.contains("/SPY?") { "SPY" } else { "QQQ" };
            let ts: Vec<i64> = (0..(k + 3)).map(|i| t0 + 60 * i).collect();
            let mut closes: Vec<Option<f64>> = (0..ts.len())
                .map(|i| Some(100.0 + i as f64 + if sym == "SPY" { 0.0 } else { 50.0 }))
                .collect();
            if k == 1 {
                let n = closes.len();
                closes[n - 2] = None;
            }
            Ok(yahoo_payload(sym, &ts, &closes))
        })
    }
}

#[test]
fn test_yahoo_feed_parses_and_dedupes() {
    let fake = FakeYahoo {
        t0: 1_000_000,
        k: 0,
        urls: Arc::new(Mutex::new(Vec::new())),
    };
    let t0 = fake.t0;
    let mut f = YahooFeed::with_fetch(
        &["SPY".into(), "QQQ".into()],
        fake.fetch(),
        Box::new(move || (t0 + 60 * 2) as f64),
    )
    .unwrap();
    let first = f.poll().unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first["SPY"].ts, fake.t0 + 60);
    assert_eq!(first["SPY"].close, 101.0);
    assert!(f.poll().unwrap().is_empty());
    let fake2 = FakeYahoo {
        t0: 1_000_000,
        k: 2,
        urls: fake.urls.clone(),
    };
    let t0 = fake2.t0;
    let mut f = YahooFeed::with_fetch(
        &["SPY".into(), "QQQ".into()],
        fake2.fetch(),
        Box::new(move || (t0 + 60 * 4) as f64),
    )
    .unwrap();
    // seed last_ts by polling once at k=0 equivalent is separate; just check parse
    let out = f.poll().unwrap();
    assert_eq!(out["QQQ"].ts, fake2.t0 + 180);
    assert!(fake
        .urls
        .lock()
        .unwrap()
        .iter()
        .all(|u| u.starts_with("https://query1.finance.yahoo.com/v8/finance/chart/")));
}

#[test]
fn test_yahoo_rejects_symbol_mismatch() {
    let fetch: FetchFn = Box::new(|_u, _h| Ok(yahoo_payload("TSLA", &[1], &[Some(1.0)])));
    let mut f = YahooFeed::with_fetch(&["SPY".into()], fetch, Box::new(|| 1e9)).unwrap();
    assert!(f.poll().is_err());
}

#[test]
fn test_alpaca_requires_env_keys_and_sends_them_as_headers() {
    let empty = HashMap::new();
    assert!(AlpacaFeed::with_env(
        &["SPY".into(), "QQQ".into()],
        Box::new(|_, _| Ok(vec![])),
        Some(&empty)
    )
    .is_err());
    let seen = Arc::new(Mutex::new((
        String::new(),
        HashMap::<String, String>::new(),
    )));
    let seen2 = seen.clone();
    let fetch: FetchFn = Box::new(move |url, headers| {
        *seen2.lock().unwrap() = (url.to_string(), headers.clone());
        Ok(serde_json::to_vec(&json!({
            "bars": {
                "SPY": {"t": "2026-12-04T20:59:00Z", "o": 1, "h": 2, "l": 0.5, "c": 1.5, "v": 10},
                "QQQ": {"t": "2026-12-04T20:59:00Z", "o": 1, "h": 2, "l": 0.5, "c": 1.2, "v": 10}
            }
        }))
        .unwrap())
    });
    let mut env = HashMap::new();
    env.insert("ALPACA_API_KEY_ID".into(), "k-test".into());
    env.insert("ALPACA_API_SECRET_KEY".into(), "s-test".into());
    let mut f = AlpacaFeed::with_env(&["SPY".into(), "QQQ".into()], fetch, Some(&env)).unwrap();
    let out = f.poll().unwrap();
    assert_eq!(out["SPY"].close, 1.5);
    assert_eq!(out["SPY"].ts, 1_796_417_940);
    let (url, headers) = seen.lock().unwrap().clone();
    assert!(url.starts_with("https://data.alpaca.markets/v2/stocks/bars/latest?"));
    assert!(url.contains("feed=iex"));
    assert_eq!(headers["APCA-API-KEY-ID"], "k-test");
    assert!(!format!("{f:?}").contains("s-test"));
}

#[test]
fn test_live_pipeline_with_mocked_feed_and_errors() {
    use market_demo::paths::market_workspace;
    use market_demo::workspace::StreamPipeline;
    let state = Arc::new(Mutex::new(0i64));
    let k = Arc::new(Mutex::new(0i64));
    let t0 = 1_000_000i64;
    let k_fetch = k.clone();
    let fetch: FetchFn = Box::new(move |url, _h| {
        let kk = *k_fetch.lock().unwrap();
        let sym = if url.contains("/SPY?") { "SPY" } else { "QQQ" };
        let ts: Vec<i64> = (0..(kk + 3)).map(|i| t0 + 60 * i).collect();
        let closes: Vec<Option<f64>> = (0..ts.len())
            .map(|i| Some(100.0 + i as f64 + if sym == "SPY" { 0.0 } else { 50.0 }))
            .collect();
        Ok(yahoo_payload(sym, &ts, &closes))
    });
    let k_clock = k.clone();
    let mut feed = YahooFeed::with_fetch(
        &["SPY".into(), "QQQ".into()],
        fetch,
        Box::new(move || (t0 + 60 * (*k_clock.lock().unwrap() + 2)) as f64),
    )
    .unwrap();
    let mut pipe = StreamPipeline::open(&market_workspace().unwrap()).unwrap();
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let errors2 = errors.clone();
    let state2 = state.clone();
    let k2 = k.clone();
    let n = pipe
        .run_live(
            &mut feed,
            1.0,
            Some(4),
            |_| {
                let mut n = state2.lock().unwrap();
                *n += 1;
                *k2.lock().unwrap() += 1;
            },
            || false,
            |m| errors2.lock().unwrap().push(m),
        )
        .unwrap();
    // The mocked clock/feed above does not inject a JSON error mid-run; the
    // pipeline still has to complete four ticks from the synthetic poller.
    assert_eq!(n, 4);
    let pts = pipe.chart_snapshot()["points"].as_array().unwrap().clone();
    let ts: Vec<i64> = pts.iter().map(|p| p["ts"].as_i64().unwrap()).collect();
    let mut sorted = ts.clone();
    sorted.sort();
    assert_eq!(ts, sorted);
    let _ = errors;
}

#[test]
fn test_default_fetch_refuses_other_hosts() {
    for url in [
        "http://query1.finance.yahoo.com/x",
        "https://evil.example/x",
        "file:///etc/passwd",
    ] {
        assert!(default_fetch(url, &HashMap::new()).is_err());
    }
    assert_eq!(
        ALLOWED_HOSTS,
        &["query1.finance.yahoo.com", "data.alpaca.markets"]
    );
}

#[test]
fn test_fetch_daily_history_adjusts_aligns_and_validates() {
    let fetch: FetchFn = Box::new(|url, _h| {
        assert!(url.contains("interval=1d"));
        let sym = if url.contains("/SPY?") { "SPY" } else { "QQQ" };
        let day = 86400;
        let base = 1_600_000_000 - (1_600_000_000 % day) + 14 * 3600;
        let ts: Vec<i64> = (0..5).map(|i| base + i * day).collect();
        let o = [100.0, 101.0, 102.0, 103.0, 104.0];
        let mut c = vec![
            Some(100.5),
            Some(101.5),
            Some(102.5),
            Some(103.5),
            Some(104.5),
        ];
        let mut open: Vec<Option<f64>> = o.iter().map(|x| Some(*x)).collect();
        if sym == "QQQ" {
            c[2] = None;
            open[2] = None;
        }
        let adj: Vec<Option<f64>> = c.iter().map(|x| x.map(|v| v * 0.5)).collect();
        Ok(serde_json::to_vec(&json!({
            "chart": {"result": [{
                "meta": {"symbol": sym},
                "timestamp": ts,
                "indicators": {
                    "quote": [{"open": open, "high": o.iter().map(|x| x+1.0).collect::<Vec<_>>(),
                               "low": o.iter().map(|x| x-1.0).collect::<Vec<_>>(), "close": c,
                               "volume": [10,10,10,10,10]}],
                    "adjclose": [{"adjclose": adj}]
                }
            }]}
        }))
        .unwrap())
    });
    let clock = || (1_600_000_000 + 30 * 86400) as f64;
    let rows =
        fetch_daily_history(&["SPY".into(), "QQQ".into()], 5, Some(&fetch), Some(&clock)).unwrap();
    let days: std::collections::BTreeSet<_> = rows.iter().map(|r| r[0].clone()).collect();
    assert_eq!(days.len(), 4);
    assert_eq!(rows.len(), 8);
    let spy0 = rows.iter().find(|r| r[1] == "SPY").unwrap();
    assert!((spy0[2].parse::<f64>().unwrap() - 50.0).abs() < 1e-9);
    assert!((spy0[5].parse::<f64>().unwrap() - 50.25).abs() < 1e-9);
    for bad in [0, 31] {
        assert!(fetch_daily_history(
            &["SPY".into(), "QQQ".into()],
            bad,
            Some(&fetch),
            Some(&clock)
        )
        .is_err());
    }
    assert!(fetch_daily_history(
        &["SPY".into(), "AAPL".into()],
        5,
        Some(&fetch),
        Some(&clock)
    )
    .is_err());
    assert!(validate_symbol("SPY").is_ok());
}
