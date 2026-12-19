// Copyright 2026 Roy Woods
//! Market data feeds: offline CSV replay plus read-only live polling.
//!
//! Live feeds call *market-data* endpoints only (GET, read-only). There is no
//! brokerage, account or order endpoint anywhere in this module.

use crate::error::{Error, Result};
use crate::paths::{named_dataset, resolve_csv};
use crate::symbols::{validate_symbol, validate_symbols};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_CSV_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_ROWS: usize = 1_000_000;
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub const ALLOWED_HOSTS: &[&str] = &["query1.finance.yahoo.com", "data.alpaca.markets"];
pub const FIELDS: [&str; 7] = [
    "timestamp",
    "symbol",
    "open",
    "high",
    "low",
    "close",
    "volume",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Bar {
    pub ts: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

pub type Tick = BTreeMap<String, Bar>;

pub type FetchFn = Box<dyn Fn(&str, &HashMap<String, String>) -> Result<Vec<u8>> + Send + Sync>;

fn num(v: &str, what: &str) -> Result<f64> {
    let x: f64 = v
        .parse()
        .map_err(|_| Error::msg(format!("invalid {what}: {v:?}")))?;
    if !x.is_finite() || x < 0.0 {
        return Err(Error::msg(format!("invalid {what}: {v:?}")));
    }
    Ok(x)
}

fn num_f(v: f64, what: &str) -> Result<f64> {
    if !v.is_finite() || v < 0.0 {
        return Err(Error::msg(format!("invalid {what}: {v:?}")));
    }
    Ok(v)
}

pub fn make_bar(ts: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> Result<Bar> {
    let bar = Bar {
        ts,
        open: num_f(o, "open")?,
        high: num_f(h, "high")?,
        low: num_f(l, "low")?,
        close: num_f(c, "close")?,
        volume: num_f(v, "volume")?,
    };
    if bar.close <= 0.0 {
        return Err(Error::msg("close must be positive"));
    }
    Ok(bar)
}

fn make_bar_str(ts: &str, o: &str, h: &str, l: &str, c: &str, v: &str) -> Result<Bar> {
    let ts: i64 = ts
        .parse::<f64>()
        .map_err(|_| Error::msg(format!("invalid timestamp: {ts:?}")))? as i64;
    make_bar(
        ts,
        num(o, "open")?,
        num(h, "high")?,
        num(l, "low")?,
        num(c, "close")?,
        num(v, "volume")?,
    )
}

/// Plays an OHLCV CSV one timestamp group per tick.
#[derive(Clone, Debug)]
pub struct ReplayFeed {
    pub symbols: Vec<String>,
    pub ticks: Vec<Tick>,
}

impl ReplayFeed {
    pub fn open(source: &str, symbols: &[String]) -> Result<Self> {
        let symbols = validate_symbols(symbols.iter().map(|s| s.as_str()))?;
        let path = if named_dataset(source)?.is_some() {
            named_dataset(source)?.unwrap()
        } else {
            resolve_csv(source)?
        };
        Self::from_path(&path, &symbols)
    }

    pub fn from_path(path: &Path, symbols: &[String]) -> Result<Self> {
        let symbols = validate_symbols(symbols.iter().map(|s| s.as_str()))?;
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if !path.is_file()
            || path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("csv"))
                != Some(true)
        {
            return Err(Error::msg(
                "replay source must be a named dataset or an existing .csv file",
            ));
        }
        let meta = fs::metadata(&path)?;
        if meta.len() > MAX_CSV_BYTES {
            return Err(Error::msg("replay CSV is too large"));
        }
        let mut rdr = csv::ReaderBuilder::new()
            .has_headers(true)
            .from_path(&path)?;
        let headers: Vec<String> = rdr.headers()?.iter().map(|s| s.to_string()).collect();
        if headers != FIELDS {
            return Err(Error::msg(format!(
                "CSV header must be {}",
                FIELDS.join(",")
            )));
        }
        let mut groups: BTreeMap<i64, Tick> = BTreeMap::new();
        for (n, rec) in rdr.records().enumerate() {
            if n >= MAX_ROWS {
                return Err(Error::msg("replay CSV has too many rows"));
            }
            let rec = rec?;
            let sym = validate_symbol(rec.get(1).unwrap_or(""))?;
            if !symbols.iter().any(|s| s == &sym) {
                continue;
            }
            let bar = make_bar_str(
                rec.get(0).unwrap_or(""),
                rec.get(2).unwrap_or(""),
                rec.get(3).unwrap_or(""),
                rec.get(4).unwrap_or(""),
                rec.get(5).unwrap_or(""),
                rec.get(6).unwrap_or(""),
            )?;
            groups.entry(bar.ts).or_default().insert(sym, bar);
        }
        Ok(Self {
            symbols,
            ticks: groups.into_values().collect(),
        })
    }
}

pub fn host_allowed(url: &str) -> Result<()> {
    let parsed = url::Url::parse(url)
        .map_err(|_| Error::msg("refusing to fetch from a non-allowlisted URL"))?;
    if parsed.scheme() != "https" {
        return Err(Error::msg("refusing to fetch from a non-allowlisted URL"));
    }
    let host = parsed.host_str().unwrap_or("");
    if !ALLOWED_HOSTS.contains(&host) {
        return Err(Error::msg("refusing to fetch from a non-allowlisted URL"));
    }
    Ok(())
}

pub fn default_fetch(url: &str, headers: &HashMap<String, String>) -> Result<Vec<u8>> {
    host_allowed(url)?;
    let req = ureq_get(url, headers)?;
    if req.len() > MAX_RESPONSE_BYTES {
        return Err(Error::msg("response too large"));
    }
    Ok(req)
}

fn ureq_get(url: &str, headers: &HashMap<String, String>) -> Result<Vec<u8>> {
    // Blocking GET via reqwest so live polling stays read-only HTTPS.
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| Error::msg(e.to_string()))?;
    let mut builder = client.get(url);
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    let resp = builder.send().map_err(|e| Error::msg(e.to_string()))?;
    let bytes = resp.bytes().map_err(|e| Error::msg(e.to_string()))?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(Error::msg("response too large"));
    }
    Ok(bytes.to_vec())
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub trait PollingFeed {
    fn poll(&mut self) -> Result<Tick>;
}

pub struct YahooFeed {
    pub symbols: Vec<String>,
    fetch: FetchFn,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    last_ts: HashMap<String, i64>,
}

impl YahooFeed {
    pub const URL: &'static str =
        "https://query1.finance.yahoo.com/v8/finance/chart/{sym}?interval=1m&range=1d";

    pub fn headers() -> HashMap<String, String> {
        let mut h = HashMap::new();
        h.insert(
            "User-Agent".into(),
            "Mozilla/5.0 (cantata-market-demo; personal use)".into(),
        );
        h.insert("Accept".into(), "application/json".into());
        h
    }

    pub fn new(symbols: &[String]) -> Result<Self> {
        Self::with_fetch(symbols, Box::new(default_fetch), Box::new(now_secs))
    }

    pub fn with_fetch(
        symbols: &[String],
        fetch: FetchFn,
        clock: Box<dyn Fn() -> f64 + Send + Sync>,
    ) -> Result<Self> {
        Ok(Self {
            symbols: validate_symbols(symbols.iter().map(|s| s.as_str()))?,
            fetch,
            clock,
            last_ts: HashMap::new(),
        })
    }

    fn latest(&self) -> Result<Tick> {
        let mut out = Tick::new();
        for sym in &self.symbols {
            let url = Self::URL.replace("{sym}", &urlencoding_sym(sym));
            let raw = (self.fetch)(&url, &Self::headers())?;
            let v: serde_json::Value = serde_json::from_slice(&raw)?;
            let res = &v["chart"]["result"][0];
            let meta_sym = res["meta"]["symbol"].as_str().unwrap_or("");
            if validate_symbol(meta_sym)? != *sym {
                return Err(Error::msg("feed returned a different symbol"));
            }
            let ts_arr = res["timestamp"].as_array().cloned().unwrap_or_default();
            let q = &res["indicators"]["quote"][0];
            let now = (self.clock)();
            for i in (0..ts_arr.len()).rev() {
                let ts = ts_arr[i]
                    .as_i64()
                    .or_else(|| ts_arr[i].as_f64().map(|x| x as i64))
                    .unwrap_or(0);
                let close = q["close"].get(i).and_then(|x| x.as_f64());
                if close.is_none() || (ts as f64) + 60.0 > now {
                    continue;
                }
                let o = q["open"].get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
                let h = q["high"].get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
                let l = q["low"].get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
                let c = close.unwrap();
                let vol = q["volume"].get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
                out.insert(sym.clone(), make_bar(ts, o, h, l, c, vol)?);
                break;
            }
        }
        Ok(out)
    }
}

impl PollingFeed for YahooFeed {
    fn poll(&mut self) -> Result<Tick> {
        let mut out = Tick::new();
        for (sym, bar) in self.latest()? {
            if bar.ts > *self.last_ts.get(&sym).unwrap_or(&-1) {
                self.last_ts.insert(sym.clone(), bar.ts);
                out.insert(sym, bar);
            }
        }
        Ok(out)
    }
}

pub struct AlpacaFeed {
    pub symbols: Vec<String>,
    fetch: FetchFn,
    last_ts: HashMap<String, i64>,
    key: String,
    secret: String,
}

impl AlpacaFeed {
    pub const URL: &'static str =
        "https://data.alpaca.markets/v2/stocks/bars/latest?symbols={syms}&feed=iex";

    pub fn new(symbols: &[String]) -> Result<Self> {
        Self::with_env(symbols, Box::new(default_fetch), None)
    }

    pub fn with_env(
        symbols: &[String],
        fetch: FetchFn,
        env: Option<&HashMap<String, String>>,
    ) -> Result<Self> {
        let key = env
            .and_then(|e| e.get("ALPACA_API_KEY_ID").cloned())
            .or_else(|| std::env::var("ALPACA_API_KEY_ID").ok())
            .unwrap_or_default();
        let secret = env
            .and_then(|e| e.get("ALPACA_API_SECRET_KEY").cloned())
            .or_else(|| std::env::var("ALPACA_API_SECRET_KEY").ok())
            .unwrap_or_default();
        if env.is_some() {
            // tests pass an explicit map
        }
        let key = if let Some(e) = env {
            e.get("ALPACA_API_KEY_ID").cloned().unwrap_or_default()
        } else {
            key
        };
        let secret = if let Some(e) = env {
            e.get("ALPACA_API_SECRET_KEY").cloned().unwrap_or_default()
        } else {
            secret
        };
        if key.is_empty() || secret.is_empty() {
            return Err(Error::msg(
                "set ALPACA_API_KEY_ID and ALPACA_API_SECRET_KEY to use --feed alpaca",
            ));
        }
        Ok(Self {
            symbols: validate_symbols(symbols.iter().map(|s| s.as_str()))?,
            fetch,
            last_ts: HashMap::new(),
            key,
            secret,
        })
    }

    fn latest(&self) -> Result<Tick> {
        let joined = self.symbols.join(",");
        let url = Self::URL.replace("{syms}", &urlencoding_sym(&joined));
        let mut headers = HashMap::new();
        headers.insert("APCA-API-KEY-ID".into(), self.key.clone());
        headers.insert("APCA-API-SECRET-KEY".into(), self.secret.clone());
        headers.insert("Accept".into(), "application/json".into());
        let raw = (self.fetch)(&url, &headers)?;
        let v: serde_json::Value = serde_json::from_slice(&raw)?;
        let mut out = Tick::new();
        if let Some(bars) = v.get("bars").and_then(|b| b.as_object()) {
            for (sym, b) in bars {
                let sym = validate_symbol(sym)?;
                if !self.symbols.iter().any(|s| s == &sym) {
                    continue;
                }
                let t = b["t"].as_str().unwrap_or("");
                let ts = parse_rfc3339(t)?;
                out.insert(
                    sym,
                    make_bar(
                        ts,
                        json_num(&b["o"])?,
                        json_num(&b["h"])?,
                        json_num(&b["l"])?,
                        json_num(&b["c"])?,
                        json_num(&b["v"])?,
                    )?,
                );
            }
        }
        Ok(out)
    }
}

impl std::fmt::Debug for AlpacaFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlpacaFeed")
            .field("symbols", &self.symbols)
            .finish()
    }
}

impl PollingFeed for AlpacaFeed {
    fn poll(&mut self) -> Result<Tick> {
        let mut out = Tick::new();
        for (sym, bar) in self.latest()? {
            if bar.ts > *self.last_ts.get(&sym).unwrap_or(&-1) {
                self.last_ts.insert(sym.clone(), bar.ts);
                out.insert(sym, bar);
            }
        }
        Ok(out)
    }
}

fn json_num(v: &serde_json::Value) -> Result<f64> {
    v.as_f64()
        .or_else(|| v.as_i64().map(|i| i as f64))
        .ok_or_else(|| Error::msg(format!("invalid number: {v}")))
}

fn parse_rfc3339(t: &str) -> Result<i64> {
    let t = t.replace('Z', "+00:00");
    DateTime::parse_from_rfc3339(&t)
        .or_else(|_| DateTime::parse_from_str(&t, "%Y-%m-%dT%H:%M:%S%z"))
        .map(|d| d.timestamp())
        .map_err(|_| Error::msg(format!("invalid timestamp: {t}")))
}

fn urlencoding_sym(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

pub const DAILY_URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart/{sym}?interval=1d&period1={p1}&period2={p2}&events=div%2Csplit";

pub fn fetch_daily_history(
    symbols: &[String],
    years: i64,
    fetch: Option<&FetchFn>,
    clock: Option<&dyn Fn() -> f64>,
) -> Result<Vec<Vec<String>>> {
    let symbols = validate_symbols(symbols.iter().map(|s| s.as_str()))?;
    if !(1..=30).contains(&years) {
        return Err(Error::msg("years must be an integer between 1 and 30"));
    }
    let default_fetch_fn: FetchFn = Box::new(default_fetch);
    let fetch = fetch.unwrap_or(&default_fetch_fn);
    let now = clock.map(|c| c()).unwrap_or_else(now_secs) as i64;
    let mut per_sym: HashMap<String, HashMap<i64, Bar>> = HashMap::new();
    for sym in &symbols {
        let url = DAILY_URL
            .replace("{sym}", &urlencoding_sym(sym))
            .replace("{p1}", &(now - years * 366 * 86400).to_string())
            .replace("{p2}", &now.to_string());
        let raw = fetch(&url, &YahooFeed::headers())?;
        let v: serde_json::Value = serde_json::from_slice(&raw)?;
        let res = &v["chart"]["result"][0];
        let meta_sym = res["meta"]["symbol"].as_str().unwrap_or("");
        if validate_symbol(meta_sym)? != *sym {
            return Err(Error::msg("feed returned a different symbol"));
        }
        let ts_arr = res["timestamp"].as_array().cloned().unwrap_or_default();
        let q = &res["indicators"]["quote"][0];
        let adj = res["indicators"]["adjclose"]
            .get(0)
            .and_then(|x| x.get("adjclose"))
            .and_then(|x| x.as_array())
            .cloned();
        let mut bars = HashMap::new();
        for (i, ts_v) in ts_arr.iter().enumerate() {
            let ts = ts_v
                .as_i64()
                .or_else(|| ts_v.as_f64().map(|x| x as i64))
                .unwrap_or(0);
            let o = q["open"].get(i).and_then(|x| x.as_f64());
            let h = q["high"].get(i).and_then(|x| x.as_f64());
            let l = q["low"].get(i).and_then(|x| x.as_f64());
            let c = q["close"].get(i).and_then(|x| x.as_f64());
            if o.is_none() || h.is_none() || l.is_none() || c.is_none() || ts + 86400 > now {
                continue;
            }
            let c = c.unwrap();
            let f = match adj.as_ref().and_then(|a| a.get(i)).and_then(|x| x.as_f64()) {
                Some(a) if c != 0.0 => a / c,
                _ => 1.0,
            };
            let vol = q["volume"].get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
            bars.insert(
                ts,
                make_bar(
                    ts,
                    o.unwrap() * f,
                    h.unwrap() * f,
                    l.unwrap() * f,
                    c * f,
                    vol,
                )?,
            );
        }
        per_sym.insert(sym.clone(), bars);
    }
    let day = |t: i64| t / 86400;
    let by_day: HashMap<String, HashMap<i64, Bar>> = per_sym
        .into_iter()
        .map(|(sym, bars)| (sym, bars.into_iter().map(|(t, b)| (day(t), b)).collect()))
        .collect();
    let mut common: Option<std::collections::BTreeSet<i64>> = None;
    for bars in by_day.values() {
        let set: std::collections::BTreeSet<i64> = bars.keys().copied().collect();
        common = Some(match common {
            None => set,
            Some(c) => c.intersection(&set).copied().collect(),
        });
    }
    let common = common.unwrap_or_default();
    let mut rows = Vec::new();
    for d in common {
        for sym in &symbols {
            let b = &by_day[sym][&d];
            rows.push(vec![
                b.ts.to_string(),
                sym.clone(),
                format!("{:.4}", b.open),
                format!("{:.4}", b.high),
                format!("{:.4}", b.low),
                format!("{:.4}", b.close),
                (b.volume as i64).to_string(),
            ]);
        }
    }
    if rows.is_empty() {
        return Err(Error::msg("no overlapping daily bars returned"));
    }
    Ok(rows)
}

pub fn default_symbols() -> Vec<String> {
    vec!["SPY".into(), "QQQ".into()]
}

pub fn write_csv(path: &Path, rows: &[Vec<String>]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut w = csv::Writer::from_path(path)?;
    w.write_record(FIELDS)?;
    for r in rows {
        w.write_record(r)?;
    }
    w.flush()?;
    Ok(())
}

pub fn cache_path(cache_dir: &Path, years: i64) -> PathBuf {
    cache_dir.join(format!("yfinance_daily_SPY_QQQ_{years}y.csv"))
}
