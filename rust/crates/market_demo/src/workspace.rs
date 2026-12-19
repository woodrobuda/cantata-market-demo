// Copyright 2026 Roy Woods
//! Parse a saved Cantata `.wk` workspace and run one dataflow pass per tick.
//!
//! This is a focused port of the pieces the Python demo uses from
//! khoros-cantata-python: HistoricalWorkspaceParser, parse_command, fan-out
//! connections, reset()+run() per tick, and per-glyph stateful instances.

use crate::error::{Error, Result};
use crate::feeds::Tick;
use crate::glyphs::{make_glyph, tick_to_value, Glyph, Param, Params, GLYPH_NAMES};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub const TOOLBOX: &str = "MARKET";

#[derive(Clone, Debug)]
pub struct HistoricalGlyph {
    pub toolbox: String,
    pub oname: String,
    pub ident: i64,
    pub command: String,
}

#[derive(Clone, Debug)]
pub struct HistoricalConnection {
    pub out_id: i64,
    pub out_port: String,
    pub in_id: i64,
    pub in_port: String,
}

#[derive(Clone, Debug, Default)]
pub struct HistoricalWorkspace {
    pub glyphs: Vec<HistoricalGlyph>,
    pub connections: Vec<HistoricalConnection>,
}

pub fn parse_workspace(path: &Path) -> Result<HistoricalWorkspace> {
    parse_workspace_text(&fs::read_to_string(path)?)
}

pub fn parse_workspace_text(text: &str) -> Result<HistoricalWorkspace> {
    let mut out = HistoricalWorkspace::default();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    let mut mode: Option<&str> = None;
    while i < lines.len() {
        let line = lines[i].trim();
        i += 1;
        if line.is_empty() {
            continue;
        }
        if line == "#GlyphBegin" || line == "#ConnectionBegin" {
            mode = Some(if line.contains("Glyph") {
                "glyph"
            } else {
                "connection"
            });
            continue;
        }
        if line == "#ConnectionEnd" || line == "#GlyphEnd" {
            mode = None;
            continue;
        }
        if line.starts_with('#')
            && !line.starts_with("#Annotations")
            && !line.starts_with("#Variables")
        {
            continue;
        }
        if line == "#AnnotationsBegin" {
            while i < lines.len() && lines[i].trim() != "#AnnotationsEnd" {
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            continue;
        }
        if line == "VariablesBegin:" {
            while i < lines.len() && lines[i].trim() != "VariablesEnd:" {
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            continue;
        }
        if line.starts_with("Glyph:") {
            if let Some(g) = parse_glyph_line(line) {
                out.glyphs.push(g);
            }
            continue;
        }
        if mode == Some("glyph")
            && !line.starts_with("Glyph:")
            && !line.starts_with("Conditional:")
            && line.contains(':')
        {
            let p: Vec<&str> = line.splitn(6, ':').collect();
            if p.len() >= 6 {
                if let (Ok(ident), Ok(_x), Ok(_y)) = (
                    p[2].parse::<i64>(),
                    p[3].parse::<i64>(),
                    p[4].parse::<i64>(),
                ) {
                    out.glyphs.push(HistoricalGlyph {
                        toolbox: p[0].into(),
                        oname: p[1].into(),
                        ident,
                        command: p[5].into(),
                    });
                }
            }
            continue;
        }
        if line.starts_with("Connection:")
            || (mode == Some("connection")
                && line
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_digit())
                    .unwrap_or(false))
        {
            let s = line.strip_prefix("Connection:").unwrap_or(line);
            let p: Vec<&str> = s.split(':').collect();
            if p.len() >= 4 {
                if let (Ok(out_id), Ok(in_id)) = (p[0].parse::<i64>(), p[2].parse::<i64>()) {
                    out.connections.push(HistoricalConnection {
                        out_id,
                        out_port: p[1].into(),
                        in_id,
                        in_port: p[3].into(),
                    });
                }
            }
            continue;
        }
        if line.starts_with("NodeConnection:") {
            let p: Vec<&str> = line.split(':').collect();
            if p.len() >= 5 {
                if let (Ok(out_id), Ok(in_id)) = (p[1].parse::<i64>(), p[3].parse::<i64>()) {
                    out.connections.push(HistoricalConnection {
                        out_id,
                        out_port: p[2].into(),
                        in_id,
                        in_port: p[4].into(),
                    });
                }
            }
        }
    }
    Ok(out)
}

fn parse_glyph_line(line: &str) -> Option<HistoricalGlyph> {
    // Glyph:TB:ONAME:ID:X:Y:VARS:COMMAND  (split into at most 9 parts)
    let p: Vec<&str> = line.splitn(9, ':').collect();
    if p.len() >= 8 {
        // Khoros 2.x form has a label in field 3; demo files use the explicit form.
        if p.len() >= 9
            && p[3].trim_start_matches('-').parse::<i64>().is_err()
            && p[4].trim_start_matches('-').parse::<i64>().is_ok()
        {
            if let (Ok(ident), Ok(_x), Ok(_y)) = (
                p[4].parse::<i64>(),
                p[5].parse::<i64>(),
                p[6].parse::<i64>(),
            ) {
                return Some(HistoricalGlyph {
                    toolbox: p[1].into(),
                    oname: p[2].into(),
                    ident,
                    command: p.get(8).copied().unwrap_or("").into(),
                });
            }
        }
        if let (Ok(ident), Ok(_x), Ok(_y)) = (
            p[3].parse::<i64>(),
            p[4].parse::<i64>(),
            p[5].parse::<i64>(),
        ) {
            let command = if p.len() > 7 {
                p[7..].join(":")
            } else {
                String::new()
            };
            return Some(HistoricalGlyph {
                toolbox: p[1].into(),
                oname: p[2].into(),
                ident,
                command,
            });
        }
    }
    None
}

pub fn parse_command(command: &str) -> (String, Params) {
    let toks = shell_split(command);
    let mut program = String::new();
    let mut args = Vec::new();
    let mut started = false;
    for t in toks {
        if !started && !t.starts_with('-') {
            program = Path::new(&t)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&t)
                .to_string();
            started = true;
            continue;
        }
        started = true;
        args.push(t);
    }
    let mut params = Params::new();
    let mut i = 0;
    while i < args.len() {
        let t = &args[i];
        if t.starts_with('-') {
            let k = t.trim_start_matches('-').to_string();
            let nxt = args.get(i + 1);
            let take_value = nxt
                .map(|n| !n.starts_with('-') || is_neg_number(n))
                .unwrap_or(false);
            if take_value {
                params.insert(k, parse_literal(nxt.unwrap()));
                i += 2;
            } else {
                params.insert(k, Param::Bool(true));
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    (program, params)
}

fn is_neg_number(s: &str) -> bool {
    let rest = s.strip_prefix('-').unwrap_or(s);
    if rest.is_empty() {
        return false;
    }
    rest.parse::<f64>().is_ok()
}

fn parse_literal(v: &str) -> Param {
    if v == "True" || v == "true" {
        return Param::Bool(true);
    }
    if v == "False" || v == "false" {
        return Param::Bool(false);
    }
    if let Ok(i) = v.parse::<i64>() {
        return Param::Int(i);
    }
    if let Ok(f) = v.parse::<f64>() {
        return Param::Float(f);
    }
    Param::Str(v.to_string())
}

fn shell_split(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars = s.chars();
    let mut quote: Option<char> = None;
    for c in chars {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                } else if c.is_whitespace() {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

struct Node {
    oname: String,
    glyph: Box<dyn Glyph>,
    inputs: HashMap<String, Option<Value>>,
    outputs: HashMap<String, Value>,
    executed: bool,
}

pub struct StreamPipeline {
    nodes: HashMap<i64, Node>,
    connections: Vec<HistoricalConnection>,
    source_id: i64,
    chart_id: i64,
    pub ticks: usize,
}

impl StreamPipeline {
    pub fn open(path: &Path) -> Result<Self> {
        let hws = parse_workspace(path)?;
        Self::from_workspace(hws)
    }

    pub fn from_workspace(hws: HistoricalWorkspace) -> Result<Self> {
        let mut nodes = HashMap::new();
        for g in &hws.glyphs {
            let oname = g.oname.to_lowercase();
            if g.toolbox.to_uppercase() != TOOLBOX || !GLYPH_NAMES.contains(&oname.as_str()) {
                return Err(Error::msg(format!(
                    "unsupported glyph in workspace: {}:{}",
                    g.toolbox, oname
                )));
            }
            let (_prog, params) = parse_command(&g.command);
            let glyph = make_glyph(&oname, &params)?;
            nodes.insert(
                g.ident,
                Node {
                    oname,
                    glyph,
                    inputs: HashMap::new(),
                    outputs: HashMap::new(),
                    executed: false,
                },
            );
        }
        for c in &hws.connections {
            if let Some(n) = nodes.get_mut(&c.in_id) {
                n.inputs.entry(c.in_port.clone()).or_insert(None);
            }
        }
        let sources: Vec<i64> = nodes
            .iter()
            .filter(|(_, n)| n.oname == "msource")
            .map(|(id, _)| *id)
            .collect();
        let charts: Vec<i64> = nodes
            .iter()
            .filter(|(_, n)| n.oname == "mchart")
            .map(|(id, _)| *id)
            .collect();
        if sources.len() != 1 || charts.len() != 1 {
            return Err(Error::msg(
                "workspace needs exactly one msource and one mchart glyph",
            ));
        }
        Ok(Self {
            nodes,
            connections: hws.connections,
            source_id: sources[0],
            chart_id: charts[0],
            ticks: 0,
        })
    }

    fn reset_ports(&mut self) {
        for n in self.nodes.values_mut() {
            for v in n.inputs.values_mut() {
                *v = None;
            }
            n.outputs.clear();
            n.executed = false;
        }
    }

    fn ready(&self, id: i64) -> bool {
        let n = &self.nodes[&id];
        if n.executed {
            return false;
        }
        n.inputs.values().all(|v| v.is_some())
    }

    fn publish(&mut self, out_id: i64, port: &str, value: Value) {
        if let Some(n) = self.nodes.get_mut(&out_id) {
            n.outputs.insert(port.to_string(), value.clone());
        }
        for c in &self.connections {
            if c.out_id == out_id && c.out_port == port {
                if let Some(dst) = self.nodes.get_mut(&c.in_id) {
                    dst.inputs.insert(c.in_port.clone(), Some(value.clone()));
                }
            }
        }
    }

    pub fn push(&mut self, bars: &Tick) -> Result<()> {
        if bars.is_empty() {
            return Ok(());
        }
        if let Some(src) = self.nodes.get_mut(&self.source_id) {
            src.glyph.set_current(bars.clone());
        }
        self.reset_ports();
        let ids: Vec<i64> = self.nodes.keys().copied().collect();
        let mut progressed = true;
        while progressed {
            progressed = false;
            for id in &ids {
                if !self.ready(*id) {
                    continue;
                }
                let inputs = {
                    let n = &self.nodes[id];
                    let mut map = HashMap::new();
                    for (k, v) in &n.inputs {
                        if let Some(val) = v {
                            map.insert(k.clone(), val.clone());
                        }
                    }
                    map
                };
                let outputs = {
                    let n = self.nodes.get_mut(id).unwrap();
                    n.glyph.step(&inputs)?
                };
                self.nodes.get_mut(id).unwrap().executed = true;
                for (name, val) in outputs {
                    self.publish(*id, &name, val);
                }
                progressed = true;
            }
        }
        let unresolved: Vec<i64> = self
            .nodes
            .iter()
            .filter(|(_, n)| !n.executed)
            .map(|(id, _)| *id)
            .collect();
        if !unresolved.is_empty() {
            return Err(Error::msg(format!(
                "workspace stalled; unresolved nodes: {unresolved:?}"
            )));
        }
        self.ticks += 1;
        Ok(())
    }

    pub fn chart_snapshot(&self) -> Value {
        self.nodes
            .get(&self.chart_id)
            .and_then(|n| n.glyph.snapshot())
            .unwrap_or_else(|| serde_json::json!({"points": [], "alerts": []}))
    }

    pub fn last_signal(&self) -> Option<Value> {
        self.nodes
            .values()
            .find_map(|n| n.glyph.signals().and_then(|s| s.back().cloned()))
    }

    pub fn signal_sink_count(&self) -> usize {
        self.nodes.values().filter(|n| n.oname == "mbtsink").count()
    }

    pub fn run_replay<F, S>(
        &mut self,
        ticks: &[Tick],
        speed: f64,
        max_ticks: Option<usize>,
        mut sleep: F,
        mut stop: S,
    ) -> Result<usize>
    where
        F: FnMut(f64),
        S: FnMut() -> bool,
    {
        for bars in ticks {
            if stop() || max_ticks.map(|m| self.ticks >= m).unwrap_or(false) {
                break;
            }
            self.push(bars)?;
            if speed > 0.0 {
                sleep(1.0 / speed);
            }
        }
        Ok(self.ticks)
    }

    pub fn run_live<P, F, S, E>(
        &mut self,
        feed: &mut P,
        interval: f64,
        max_ticks: Option<usize>,
        mut sleep: F,
        mut stop: S,
        mut on_error: E,
    ) -> Result<usize>
    where
        P: crate::feeds::PollingFeed,
        F: FnMut(f64),
        S: FnMut() -> bool,
        E: FnMut(String),
    {
        let interval = interval.max(5.0);
        while !stop() && max_ticks.map(|m| self.ticks < m).unwrap_or(true) {
            match feed.poll() {
                Ok(bars) => {
                    if let Err(e) = self.push(&bars) {
                        on_error(format!(
                            "feed error: Error: {}",
                            truncate(&e.to_string(), 200)
                        ));
                    }
                }
                Err(e) => {
                    let name = error_type_name(&e);
                    on_error(format!(
                        "feed error: {name}: {}",
                        truncate(&e.to_string(), 200)
                    ));
                }
            }
            if max_ticks.map(|m| self.ticks >= m).unwrap_or(false) {
                break;
            }
            sleep(interval);
        }
        Ok(self.ticks)
    }
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn error_type_name(e: &crate::error::Error) -> &'static str {
    match e {
        crate::error::Error::Json(_) => "JSONDecodeError",
        crate::error::Error::Message(_) => "ValueError",
        crate::error::Error::Io(_) => "OSError",
        crate::error::Error::Csv(_) => "Error",
    }
}

/// Direct glyph math helper used by tests.
pub fn replay_direct_ma(ticks: &[Tick], n_ema: i64, n_sma: i64) -> Result<(Value, Value)> {
    use crate::glyphs::{Ema, Sma};
    let mut ema_p = Params::new();
    ema_p.insert("n".into(), Param::Int(n_ema));
    let mut sma_p = Params::new();
    sma_p.insert("n".into(), Param::Int(n_sma));
    let mut ema = Ema::new(&ema_p)?;
    let mut sma = Sma::new(&sma_p)?;
    let mut f = Value::Null;
    let mut s = Value::Null;
    for t in ticks {
        let mut inp = HashMap::new();
        inp.insert("i".into(), tick_to_value(t));
        f = ema.step(&inp)?.remove("o").unwrap();
        s = sma.step(&inp)?.remove("o").unwrap();
    }
    Ok((f, s))
}

#[allow(dead_code)]
fn _keep_hashset() -> HashSet<i64> {
    HashSet::new()
}
