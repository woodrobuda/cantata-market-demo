// Copyright 2026 Roy Woods
//! Stateful analysis glyphs for the market demo.
//!
//! Analysis and alerts only: nothing here places, routes or simulates orders.

use crate::error::{Error, Result};
use crate::feeds::{Bar, Tick};
use crate::symbols::validate_symbol;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};

pub const MAX_WINDOW: i64 = 5000;
pub const MINUTES_PER_YEAR: f64 = 252.0 * 390.0;

#[derive(Clone, Debug)]
pub enum Param {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
}

pub type Params = HashMap<String, Param>;

fn as_f64(p: &Param) -> Option<f64> {
    match p {
        Param::Int(i) => Some(*i as f64),
        Param::Float(f) => Some(*f),
        Param::Bool(_) | Param::Str(_) => None,
    }
}

pub fn int_param(params: &Params, key: &str, default: i64, lo: i64, hi: i64) -> Result<i64> {
    let v = match params.get(key) {
        None => default,
        Some(Param::Bool(_)) => {
            return Err(Error::msg(format!("-{key} must be an integer")));
        }
        Some(p) => {
            let f = as_f64(p).ok_or_else(|| Error::msg(format!("-{key} must be an integer")))?;
            if !f.is_finite() || f.fract() != 0.0 {
                return Err(Error::msg(format!("-{key} must be an integer")));
            }
            f as i64
        }
    };
    if v < lo || v > hi {
        return Err(Error::msg(format!("-{key} must be between {lo} and {hi}")));
    }
    Ok(v)
}

pub fn float_param(params: &Params, key: &str, default: f64, lo: f64, hi: f64) -> Result<f64> {
    let v = match params.get(key) {
        None => default,
        Some(Param::Bool(_)) => {
            return Err(Error::msg(format!("-{key} must be a number")));
        }
        Some(p) => {
            let f = as_f64(p).ok_or_else(|| Error::msg(format!("-{key} must be a number")))?;
            if !f.is_finite() {
                return Err(Error::msg(format!("-{key} must be a number")));
            }
            f
        }
    };
    if v < lo || v > hi {
        return Err(Error::msg(format!("-{key} must be between {lo} and {hi}")));
    }
    Ok(v)
}

pub fn str_param(params: &Params, key: &str, default: &str) -> String {
    match params.get(key) {
        Some(Param::Str(s)) => s.clone(),
        Some(Param::Int(i)) => i.to_string(),
        Some(Param::Float(f)) => f.to_string(),
        _ => default.to_string(),
    }
}

fn closes_from_value(v: Option<&Value>) -> Result<HashMap<String, f64>> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = v else {
        return Ok(out);
    };
    for (sym, bar) in map {
        let c = bar
            .get("close")
            .and_then(|x| x.as_f64())
            .ok_or_else(|| Error::msg(format!("invalid close for {sym}")))?;
        if !c.is_finite() || c <= 0.0 {
            return Err(Error::msg(format!("invalid close for {sym}")));
        }
        out.insert(validate_symbol(sym)?, c);
    }
    Ok(out)
}

pub fn tick_to_value(tick: &Tick) -> Value {
    let mut map = Map::new();
    for (sym, bar) in tick {
        map.insert(
            sym.clone(),
            json!({
                "ts": bar.ts,
                "open": bar.open,
                "high": bar.high,
                "low": bar.low,
                "close": bar.close,
                "volume": bar.volume,
            }),
        );
    }
    Value::Object(map)
}

pub fn value_to_tick(v: &Value) -> Result<Tick> {
    let mut tick = Tick::new();
    let Some(map) = v.as_object() else {
        return Ok(tick);
    };
    for (sym, bar) in map {
        tick.insert(
            validate_symbol(sym)?,
            Bar {
                ts: bar.get("ts").and_then(|x| x.as_i64()).unwrap_or(0),
                open: bar.get("open").and_then(|x| x.as_f64()).unwrap_or(0.0),
                high: bar.get("high").and_then(|x| x.as_f64()).unwrap_or(0.0),
                low: bar.get("low").and_then(|x| x.as_f64()).unwrap_or(0.0),
                close: bar.get("close").and_then(|x| x.as_f64()).unwrap_or(0.0),
                volume: bar.get("volume").and_then(|x| x.as_f64()).unwrap_or(0.0),
            },
        );
    }
    Ok(tick)
}

fn stdev(xs: &[f64]) -> f64 {
    let n = xs.len() as f64;
    let m = xs.iter().sum::<f64>() / n;
    (xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0)).sqrt()
}

fn opt_map(map: &HashMap<String, Option<f64>>) -> Value {
    let mut o = Map::new();
    for (k, v) in map {
        o.insert(k.clone(), v.map(Value::from).unwrap_or(Value::Null));
    }
    Value::Object(o)
}

fn f64_map(map: &HashMap<String, f64>) -> Value {
    let mut o = Map::new();
    for (k, v) in map {
        o.insert(k.clone(), json!(*v));
    }
    Value::Object(o)
}

pub trait Glyph: Send {
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>>;
    fn snapshot(&self) -> Option<Value> {
        None
    }
    fn signals(&self) -> Option<&VecDeque<Value>> {
        None
    }
    fn set_current(&mut self, _tick: Tick) {}
    fn kind(&self) -> &'static str;
}

pub struct Source {
    pub current: Option<Tick>,
}

impl Source {
    pub fn new(_params: &Params) -> Result<Self> {
        Ok(Self { current: None })
    }
}

impl Glyph for Source {
    fn kind(&self) -> &'static str {
        "msource"
    }
    fn set_current(&mut self, tick: Tick) {
        self.current = Some(tick);
    }
    fn step(&mut self, _inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        let cur = self
            .current
            .as_ref()
            .ok_or_else(|| Error::msg("source has no tick loaded"))?;
        let mut out = HashMap::new();
        out.insert("o".into(), tick_to_value(cur));
        Ok(out)
    }
}

pub struct Sma {
    n: usize,
    buf: HashMap<String, VecDeque<f64>>,
    last: HashMap<String, Option<f64>>,
}

impl Sma {
    pub fn new(params: &Params) -> Result<Self> {
        Ok(Self {
            n: int_param(params, "n", 20, 1, MAX_WINDOW)? as usize,
            buf: HashMap::new(),
            last: HashMap::new(),
        })
    }
}

impl Glyph for Sma {
    fn kind(&self) -> &'static str {
        "msma"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        for (sym, c) in closes_from_value(inputs.get("i"))? {
            let b = self.buf.entry(sym.clone()).or_default();
            b.push_back(c);
            if b.len() > self.n {
                b.pop_front();
            }
            self.last.insert(
                sym,
                if b.len() == self.n {
                    Some(b.iter().sum::<f64>() / self.n as f64)
                } else {
                    None
                },
            );
        }
        let mut out = HashMap::new();
        out.insert("o".into(), opt_map(&self.last));
        Ok(out)
    }
}

pub struct Ema {
    alpha: f64,
    last: HashMap<String, f64>,
}

impl Ema {
    pub fn new(params: &Params) -> Result<Self> {
        let n = int_param(params, "n", 50, 1, MAX_WINDOW)?;
        Ok(Self {
            alpha: 2.0 / (n as f64 + 1.0),
            last: HashMap::new(),
        })
    }
}

impl Glyph for Ema {
    fn kind(&self) -> &'static str {
        "mema"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        for (sym, c) in closes_from_value(inputs.get("i"))? {
            let next = match self.last.get(&sym) {
                None => c,
                Some(prev) => prev + self.alpha * (c - prev),
            };
            self.last.insert(sym, next);
        }
        let mut out = HashMap::new();
        out.insert("o".into(), f64_map(&self.last));
        Ok(out)
    }
}

pub struct LogReturn {
    prev: HashMap<String, f64>,
}

impl LogReturn {
    pub fn new(_params: &Params) -> Result<Self> {
        Ok(Self {
            prev: HashMap::new(),
        })
    }
}

impl Glyph for LogReturn {
    fn kind(&self) -> &'static str {
        "mlogret"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        let mut emitted = HashMap::new();
        for (sym, c) in closes_from_value(inputs.get("i"))? {
            if let Some(p) = self.prev.get(&sym) {
                emitted.insert(sym.clone(), (c / p).ln());
            }
            self.prev.insert(sym, c);
        }
        let mut out = HashMap::new();
        out.insert("o".into(), f64_map(&emitted));
        Ok(out)
    }
}

pub struct RollingVol {
    window: usize,
    ppy: f64,
    buf: HashMap<String, VecDeque<f64>>,
    last: HashMap<String, Option<f64>>,
}

impl RollingVol {
    pub fn new(params: &Params) -> Result<Self> {
        Ok(Self {
            window: int_param(params, "window", 30, 2, MAX_WINDOW)? as usize,
            ppy: float_param(params, "ppy", MINUTES_PER_YEAR, 1.0, 1e9)?,
            buf: HashMap::new(),
            last: HashMap::new(),
        })
    }
}

impl Glyph for RollingVol {
    fn kind(&self) -> &'static str {
        "mvol"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        if let Some(Value::Object(map)) = inputs.get("i") {
            for (sym, r) in map {
                let sym = validate_symbol(sym)?;
                let r = r.as_f64().unwrap_or(0.0);
                let b = self.buf.entry(sym.clone()).or_default();
                b.push_back(r);
                if b.len() > self.window {
                    b.pop_front();
                }
                let xs: Vec<f64> = b.iter().copied().collect();
                self.last.insert(
                    sym,
                    if b.len() == self.window {
                        Some(stdev(&xs) * self.ppy.sqrt())
                    } else {
                        None
                    },
                );
            }
        }
        let mut out = HashMap::new();
        out.insert("o".into(), opt_map(&self.last));
        Ok(out)
    }
}

pub struct RollingCorr {
    window: usize,
    a: String,
    b: String,
    xa: VecDeque<f64>,
    xb: VecDeque<f64>,
    last: Option<f64>,
}

impl RollingCorr {
    pub fn new(params: &Params) -> Result<Self> {
        let a = validate_symbol(&str_param(params, "a", "SPY"))?;
        let b = validate_symbol(&str_param(params, "b", "QQQ"))?;
        if a == b {
            return Err(Error::msg("-a and -b must differ"));
        }
        Ok(Self {
            window: int_param(params, "window", 30, 3, MAX_WINDOW)? as usize,
            a,
            b,
            xa: VecDeque::new(),
            xb: VecDeque::new(),
            last: None,
        })
    }
}

impl Glyph for RollingCorr {
    fn kind(&self) -> &'static str {
        "mcorr"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        if let Some(Value::Object(map)) = inputs.get("i") {
            if let (Some(ra), Some(rb)) = (map.get(&self.a), map.get(&self.b)) {
                if let (Some(a), Some(b)) = (ra.as_f64(), rb.as_f64()) {
                    self.xa.push_back(a);
                    self.xb.push_back(b);
                    if self.xa.len() > self.window {
                        self.xa.pop_front();
                        self.xb.pop_front();
                    }
                    if self.xa.len() == self.window {
                        let ma = self.xa.iter().sum::<f64>() / self.window as f64;
                        let mb = self.xb.iter().sum::<f64>() / self.window as f64;
                        let cov: f64 = self
                            .xa
                            .iter()
                            .zip(self.xb.iter())
                            .map(|(x, y)| (x - ma) * (y - mb))
                            .sum();
                        let va: f64 = self.xa.iter().map(|x| (x - ma).powi(2)).sum();
                        let vb: f64 = self.xb.iter().map(|y| (y - mb).powi(2)).sum();
                        self.last = if va > 0.0 && vb > 0.0 {
                            Some(cov / (va * vb).sqrt())
                        } else {
                            None
                        };
                    }
                }
            }
        }
        let mut out = HashMap::new();
        out.insert(
            "o".into(),
            self.last.map(Value::from).unwrap_or(Value::Null),
        );
        Ok(out)
    }
}

pub struct Alerts {
    volthresh: f64,
    prev_diff: HashMap<String, f64>,
    vol_high: HashMap<String, bool>,
}

impl Alerts {
    pub fn new(params: &Params) -> Result<Self> {
        Ok(Self {
            volthresh: float_param(params, "volthresh", 0.25, 0.0, 100.0)?,
            prev_diff: HashMap::new(),
            vol_high: HashMap::new(),
        })
    }
}

fn py_pct(v: f64, digits: usize) -> String {
    format!("{:.digits$}%", v * 100.0)
}

impl Glyph for Alerts {
    fn kind(&self) -> &'static str {
        "malert"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        let mut alerts = Vec::new();
        let bars = inputs.get("bars").and_then(|v| v.as_object());
        let fast = inputs.get("fast").and_then(|v| v.as_object());
        let slow = inputs.get("slow").and_then(|v| v.as_object());
        let vol = inputs.get("vol").and_then(|v| v.as_object());
        if let Some(bars) = bars {
            let mut syms: Vec<_> = bars.keys().cloned().collect();
            syms.sort();
            for sym in syms {
                let ts = bars[&sym].get("ts").and_then(|x| x.as_i64()).unwrap_or(0);
                let f = fast.and_then(|m| m.get(&sym)).and_then(|x| x.as_f64());
                let s = slow.and_then(|m| m.get(&sym)).and_then(|x| x.as_f64());
                if let (Some(f), Some(s)) = (f, s) {
                    let d = f - s;
                    if let Some(p) = self.prev_diff.get(&sym).copied() {
                        if p <= 0.0 && d > 0.0 {
                            alerts.push(json!({"ts": ts, "symbol": sym, "kind": "ma_cross_up", "detail": format!("fast {f:.2} > slow {s:.2}")}));
                        } else if p >= 0.0 && d < 0.0 {
                            alerts.push(json!({"ts": ts, "symbol": sym, "kind": "ma_cross_down", "detail": format!("fast {f:.2} < slow {s:.2}")}));
                        }
                    }
                    self.prev_diff.insert(sym.clone(), d);
                }
                if let Some(v) = vol.and_then(|m| m.get(&sym)).and_then(|x| x.as_f64()) {
                    let high = v > self.volthresh;
                    if high && !*self.vol_high.get(&sym).unwrap_or(&false) {
                        alerts.push(json!({
                            "ts": ts,
                            "symbol": sym,
                            "kind": "vol_spike",
                            "detail": format!("ann. vol {} > {}", py_pct(v, 1), py_pct(self.volthresh, 0)),
                        }));
                    }
                    self.vol_high.insert(sym, high);
                }
            }
        }
        let mut out = HashMap::new();
        out.insert("o".into(), Value::Array(alerts));
        Ok(out)
    }
}

pub struct ChartSink {
    maxlen: usize,
    points: VecDeque<Value>,
    alerts: VecDeque<Value>,
}

impl ChartSink {
    pub fn new(params: &Params) -> Result<Self> {
        Ok(Self {
            maxlen: int_param(params, "maxlen", 500, 10, MAX_WINDOW)? as usize,
            points: VecDeque::new(),
            alerts: VecDeque::new(),
        })
    }
}

impl Glyph for ChartSink {
    fn kind(&self) -> &'static str {
        "mchart"
    }
    fn snapshot(&self) -> Option<Value> {
        Some(json!({
            "points": self.points.iter().cloned().collect::<Vec<_>>(),
            "alerts": self.alerts.iter().cloned().collect::<Vec<_>>(),
        }))
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        if let Some(bars) = inputs.get("bars").and_then(|v| v.as_object()) {
            if !bars.is_empty() {
                let ts = bars
                    .values()
                    .filter_map(|b| b.get("ts").and_then(|x| x.as_i64()))
                    .max()
                    .unwrap_or(0);
                let mut close = Map::new();
                for (s, b) in bars {
                    close.insert(
                        s.clone(),
                        json!(b.get("close").and_then(|x| x.as_f64()).unwrap_or(0.0)),
                    );
                }
                self.points.push_back(json!({
                    "ts": ts,
                    "close": close,
                    "fast": inputs.get("fast").cloned().unwrap_or(json!({})),
                    "slow": inputs.get("slow").cloned().unwrap_or(json!({})),
                    "vol": inputs.get("vol").cloned().unwrap_or(json!({})),
                    "corr": inputs.get("corr").cloned().unwrap_or(Value::Null),
                }));
                if self.points.len() > self.maxlen {
                    self.points.pop_front();
                }
            }
        }
        if let Some(Value::Array(als)) = inputs.get("alerts") {
            for a in als {
                self.alerts.push_back(a.clone());
                if self.alerts.len() > 200 {
                    self.alerts.pop_front();
                }
            }
        }
        Ok(HashMap::new())
    }
}

pub struct Spread {
    window: usize,
    a: String,
    b: String,
    buf: VecDeque<f64>,
    last: Option<f64>,
}

impl Spread {
    pub fn new(params: &Params) -> Result<Self> {
        let a = validate_symbol(&str_param(params, "a", "SPY"))?;
        let b = validate_symbol(&str_param(params, "b", "QQQ"))?;
        if a == b {
            return Err(Error::msg("-a and -b must differ"));
        }
        Ok(Self {
            window: int_param(params, "window", 60, 5, MAX_WINDOW)? as usize,
            a,
            b,
            buf: VecDeque::new(),
            last: None,
        })
    }
}

impl Glyph for Spread {
    fn kind(&self) -> &'static str {
        "mspread"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        let c = closes_from_value(inputs.get("i"))?;
        if let (Some(ca), Some(cb)) = (c.get(&self.a), c.get(&self.b)) {
            self.buf.push_back((ca / cb).ln());
            if self.buf.len() > self.window {
                self.buf.pop_front();
            }
            if self.buf.len() == self.window {
                let xs: Vec<f64> = self.buf.iter().copied().collect();
                let sd = stdev(&xs);
                let mean = xs.iter().sum::<f64>() / self.window as f64;
                self.last = if sd > 0.0 {
                    Some((xs[xs.len() - 1] - mean) / sd)
                } else {
                    None
                };
            }
        }
        let mut out = HashMap::new();
        out.insert(
            "o".into(),
            self.last.map(Value::from).unwrap_or(Value::Null),
        );
        Ok(out)
    }
}

pub struct Strategy {
    tvol: f64,
    cap: f64,
    entry: f64,
    exit: f64,
    stop: f64,
    pw: f64,
    pair_state: i32,
    locked: bool,
}

impl Strategy {
    pub fn new(params: &Params) -> Result<Self> {
        let entry = float_param(params, "entry", 2.0, 0.1, 10.0)?;
        let exit = float_param(params, "exit", 0.5, 0.0, 10.0)?;
        let stop = float_param(params, "stop", 4.0, 0.2, 20.0)?;
        if !(exit < entry && entry < stop) {
            return Err(Error::msg("need -exit < -entry < -stop"));
        }
        Ok(Self {
            tvol: float_param(params, "tvol", 0.15, 0.01, 5.0)?,
            cap: float_param(params, "cap", 1.0, 0.01, 1.0)?,
            entry,
            exit,
            stop,
            pw: float_param(params, "pw", 0.5, 0.0, 1.0)?,
            pair_state: 0,
            locked: false,
        })
    }

    fn pairs(&mut self, z: Option<f64>, syms: &[String]) -> HashMap<String, f64> {
        if z.is_none() || !syms.iter().any(|s| s == "SPY") || !syms.iter().any(|s| s == "QQQ") {
            return HashMap::new();
        }
        let z = z.unwrap();
        if z.abs() > self.stop {
            self.pair_state = 0;
            self.locked = true;
        } else if self.locked && z.abs() < self.entry {
            self.locked = false;
        }
        if !self.locked {
            if self.pair_state == 0 {
                if z < -self.entry {
                    self.pair_state = 1;
                } else if z > self.entry {
                    self.pair_state = -1;
                }
            } else if (self.pair_state == 1 && z > -self.exit)
                || (self.pair_state == -1 && z < self.exit)
            {
                self.pair_state = 0;
            }
        }
        let mut out = HashMap::new();
        out.insert("SPY".into(), self.pair_state as f64 * self.pw);
        out.insert("QQQ".into(), -(self.pair_state as f64) * self.pw);
        out
    }
}

impl Glyph for Strategy {
    fn kind(&self) -> &'static str {
        "mstrat"
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        let bars = inputs.get("bars").and_then(|v| v.as_object());
        let Some(bars) = bars.filter(|b| !b.is_empty()) else {
            let mut out = HashMap::new();
            out.insert("o".into(), Value::Null);
            return Ok(out);
        };
        let ts = bars
            .values()
            .filter_map(|b| b.get("ts").and_then(|x| x.as_i64()))
            .max()
            .unwrap_or(0);
        let mut syms: Vec<String> = bars.keys().cloned().collect();
        syms.sort();
        let fast = inputs.get("fast").and_then(|v| v.as_object());
        let slow = inputs.get("slow").and_then(|v| v.as_object());
        let vol = inputs.get("vol").and_then(|v| v.as_object());
        let mut ma = Map::new();
        for sym in &syms {
            let f = fast.and_then(|m| m.get(sym)).and_then(|x| x.as_f64());
            let sl = slow.and_then(|m| m.get(sym)).and_then(|x| x.as_f64());
            let v = vol.and_then(|m| m.get(sym)).and_then(|x| x.as_f64());
            let mut w = 0.0;
            if let (Some(f), Some(sl), Some(v)) = (f, sl, v) {
                if f > sl {
                    let sized = if v > 0.0 { self.tvol / v } else { self.cap };
                    w = self.cap.min(sized) / syms.len() as f64;
                }
            }
            ma.insert(sym.clone(), json!(w));
        }
        let z = inputs.get("z").and_then(|v| v.as_f64());
        let pairs_raw = self.pairs(z, &syms);
        let mut pairs = Map::new();
        let mut combo = Map::new();
        for s in &syms {
            let p = *pairs_raw.get(s).unwrap_or(&0.0);
            pairs.insert(s.clone(), json!(p));
            let m = ma.get(s).and_then(|x| x.as_f64()).unwrap_or(0.0);
            combo.insert(s.clone(), json!(0.5 * m + 0.5 * p));
        }
        let mut out = HashMap::new();
        out.insert(
            "o".into(),
            json!({"ts": ts, "ma": ma, "pairs": pairs, "combo": combo}),
        );
        Ok(out)
    }
}

pub struct SignalSink {
    maxlen: usize,
    pub signals: VecDeque<Value>,
}

impl SignalSink {
    pub fn new(params: &Params) -> Result<Self> {
        Ok(Self {
            maxlen: int_param(params, "maxlen", 5000, 10, MAX_WINDOW)? as usize,
            signals: VecDeque::new(),
        })
    }
}

impl Glyph for SignalSink {
    fn kind(&self) -> &'static str {
        "mbtsink"
    }
    fn signals(&self) -> Option<&VecDeque<Value>> {
        Some(&self.signals)
    }
    fn step(&mut self, inputs: &HashMap<String, Value>) -> Result<HashMap<String, Value>> {
        if let Some(sig) = inputs.get("i") {
            if !sig.is_null() && sig.as_object().map(|o| !o.is_empty()).unwrap_or(true) {
                // Python: `if sig:` — empty dict is falsy, None is falsy
                let truthy = match sig {
                    Value::Null => false,
                    Value::Object(o) => !o.is_empty(),
                    Value::Bool(b) => *b,
                    Value::Array(a) => !a.is_empty(),
                    Value::String(s) => !s.is_empty(),
                    Value::Number(n) => n.as_f64() != Some(0.0),
                };
                if truthy {
                    self.signals.push_back(sig.clone());
                    if self.signals.len() > self.maxlen {
                        self.signals.pop_front();
                    }
                }
            }
        }
        Ok(HashMap::new())
    }
}

pub fn make_glyph(oname: &str, params: &Params) -> Result<Box<dyn Glyph>> {
    Ok(match oname {
        "msource" => Box::new(Source::new(params)?),
        "msma" => Box::new(Sma::new(params)?),
        "mema" => Box::new(Ema::new(params)?),
        "mlogret" => Box::new(LogReturn::new(params)?),
        "mvol" => Box::new(RollingVol::new(params)?),
        "mcorr" => Box::new(RollingCorr::new(params)?),
        "malert" => Box::new(Alerts::new(params)?),
        "mchart" => Box::new(ChartSink::new(params)?),
        "mspread" => Box::new(Spread::new(params)?),
        "mstrat" => Box::new(Strategy::new(params)?),
        "mbtsink" => Box::new(SignalSink::new(params)?),
        other => return Err(Error::msg(format!("unsupported glyph: {other}"))),
    })
}

pub const GLYPH_NAMES: &[&str] = &[
    "msource", "msma", "mema", "mlogret", "mvol", "mcorr", "malert", "mchart", "mspread", "mstrat",
    "mbtsink",
];
