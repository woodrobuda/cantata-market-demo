// Copyright 2026 Roy Woods
//! Optional advisory AI layer. Compiled only with `--features ai`.
//! Disabled at runtime unless CANTATA_AI_ENABLED=1. Analysis only: not
//! investment advice; never trades; a human approves any change.

use crate::backtest::{format_report, load_daily_ticks, run_backtest, BacktestConfig, DISCLAIMER};
use crate::error::{Error, Result};
use crate::feeds::{default_symbols, ReplayFeed};
use crate::paths::repo_root;
use crate::regimes::{bar_date, sample_regimes};
use crate::workspace::StreamPipeline;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn ai_runtime_enabled() -> bool {
    matches!(
        std::env::var("CANTATA_AI_ENABLED").ok().as_deref(),
        Some("1") | Some("true") | Some("TRUE") | Some("yes")
    )
}

#[derive(Debug, Deserialize)]
struct ChatReq {
    message: String,
    window_start: Option<i64>,
    window_end: Option<i64>,
}

#[derive(Debug, Serialize)]
struct ChatResp {
    reply: String,
    advisory: bool,
    disclaimer: &'static str,
}

pub fn attach_routes(app: Router<crate::server::AppState>) -> Router<crate::server::AppState> {
    if !ai_runtime_enabled() {
        return app;
    }
    app.route("/ai", get(chat_page))
        .route("/ai/chat.js", get(chat_js))
        .route("/api/ai/chat", post(chat_api))
        .route("/api/ai/tools", get(list_tools))
        .route("/api/ai/explain-backtest", post(explain_backtest))
        .route("/api/ai/regime-summary", post(regime_summary))
        .route("/api/ai/compare-replays", post(compare_replays))
}

async fn chat_page() -> Response {
    if !ai_runtime_enabled() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    Html(CHAT_HTML).into_response()
}

async fn chat_js() -> Response {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/javascript; charset=utf-8",
        )],
        CHAT_JS,
    )
        .into_response()
}

async fn list_tools() -> Json<Value> {
    Json(json!({
        "tools": mcp_tools(),
        "advisory": true,
        "disclaimer": DISCLAIMER,
    }))
}

async fn chat_api(Json(req): Json<ChatReq>) -> Json<ChatResp> {
    let reply = advise(&req.message, req.window_start, req.window_end);
    Json(ChatResp {
        reply,
        advisory: true,
        disclaimer: DISCLAIMER,
    })
}

async fn explain_backtest() -> Json<Value> {
    Json(json!({"text": explain_sample_backtest(), "advisory": true, "disclaimer": DISCLAIMER}))
}

#[derive(Deserialize)]
struct WindowReq {
    start_ts: Option<i64>,
    end_ts: Option<i64>,
}

async fn regime_summary(Json(req): Json<WindowReq>) -> Json<Value> {
    Json(json!({
        "text": summarize_window(req.start_ts, req.end_ts),
        "advisory": true,
        "disclaimer": DISCLAIMER
    }))
}

#[derive(Deserialize)]
struct CompareReq {
    a: String,
    b: String,
}

async fn compare_replays(Json(req): Json<CompareReq>) -> Json<Value> {
    Json(json!({
        "text": compare_runs(&req.a, &req.b),
        "advisory": true,
        "disclaimer": DISCLAIMER
    }))
}

pub fn mcp_tools() -> Value {
    json!([
        {"name": "replay_backtest_report", "description": "Read-only replay backtest report on synthetic/CSV fixtures. Analysis only; not investment advice."},
        {"name": "regime_labels", "description": "Read-only built-in regime window labels."},
        {"name": "chart_events", "description": "Read-only chart alerts from an offline sample replay."},
        {"name": "explain_backtest", "description": "Advisory explanation of backtest results, assumptions and costs."},
        {"name": "regime_summary", "description": "Advisory summary of a selected chart window."},
        {"name": "compare_replay_runs", "description": "Advisory comparison of two offline replay/backtest runs."}
    ])
}

pub fn call_tool(name: &str, args: &Value) -> Result<Value> {
    if !ai_runtime_enabled() {
        return Err(Error::msg(
            "AI features are disabled. Set CANTATA_AI_ENABLED=1 to enable advisory tools.",
        ));
    }
    match name {
        "replay_backtest_report" => {
            let ticks = load_daily_ticks("sample_1d", &default_symbols())?;
            let res = run_backtest(
                &ticks,
                &BacktestConfig::default(),
                "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)",
                true,
                None,
            )?;
            Ok(
                json!({"report": format_report(&res, None), "stats": res["stats"], "disclaimer": DISCLAIMER}),
            )
        }
        "regime_labels" => Ok(json!({"regimes": sample_regimes(), "disclaimer": DISCLAIMER})),
        "chart_events" => {
            let feed = ReplayFeed::open("sample", &default_symbols())?;
            let mut pipe = StreamPipeline::open(&crate::paths::market_workspace()?)?;
            pipe.run_replay(&feed.ticks, 0.0, None, |_| {}, || false)?;
            let snap = pipe.chart_snapshot();
            Ok(
                json!({"alerts": snap["alerts"], "points": snap["points"].as_array().map(|a| a.len()).unwrap_or(0), "disclaimer": DISCLAIMER}),
            )
        }
        "explain_backtest" => {
            Ok(json!({"text": explain_sample_backtest(), "disclaimer": DISCLAIMER}))
        }
        "regime_summary" => Ok(json!({
            "text": summarize_window(args.get("start_ts").and_then(|v| v.as_i64()), args.get("end_ts").and_then(|v| v.as_i64())),
            "disclaimer": DISCLAIMER
        })),
        "compare_replay_runs" => {
            let a = args.get("a").and_then(|v| v.as_str()).unwrap_or("sample");
            let b = args.get("b").and_then(|v| v.as_str()).unwrap_or("sample");
            Ok(json!({"text": compare_runs(a, b), "disclaimer": DISCLAIMER}))
        }
        other => Err(Error::msg(format!("unknown read-only tool: {other}"))),
    }
}

fn explain_sample_backtest() -> String {
    let ticks = match load_daily_ticks("sample_1d", &default_symbols()) {
        Ok(t) => t,
        Err(e) => return format!("Could not load sample: {e}"),
    };
    let res = match run_backtest(
        &ticks,
        &BacktestConfig::default(),
        "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)",
        true,
        None,
    ) {
        Ok(r) => r,
        Err(e) => return format!("Backtest failed: {e}"),
    };
    let st = &res["stats"]["combo"];
    format!(
        "{DISCLAIMER}\n\nThis is an advisory explanation of a historical simulation on SYNTHETIC sample data. It is not investment advice and it never places trades.\n\nResults (combo): total return {tr:.2}%, max drawdown {dd:.2}%, Sharpe {sh:.2}, fills {n}.\nAssumptions: signal on the close, fill at the NEXT open; last bar never traded; whole shares; 5% rebalance band.\nCosts: $0.005/share (min $1/order), 2 bp adverse slippage, 0.2 bp sell fees, 25 bp/yr borrow on shorts, cash earns 0%.\nA human must approve any change to parameters or data. Past performance does not predict future results.",
        tr = st["total_return"].as_f64().unwrap_or(0.0) * 100.0,
        dd = st["max_drawdown"].as_f64().unwrap_or(0.0) * 100.0,
        sh = st["sharpe"].as_f64().unwrap_or(0.0),
        n = st["trades"].as_i64().unwrap_or(0),
    )
}

fn summarize_window(start: Option<i64>, end: Option<i64>) -> String {
    let feed = match ReplayFeed::open("sample", &default_symbols()) {
        Ok(f) => f,
        Err(e) => return format!("Could not load replay: {e}"),
    };
    let mut pipe = match StreamPipeline::open(&crate::paths::market_workspace().unwrap()) {
        Ok(p) => p,
        Err(e) => return format!("Workspace failed: {e}"),
    };
    let _ = pipe.run_replay(&feed.ticks, 0.0, None, |_| {}, || false);
    let snap = pipe.chart_snapshot();
    let points = snap["points"].as_array().cloned().unwrap_or_default();
    let filtered: Vec<_> = points
        .into_iter()
        .filter(|p| {
            let ts = p["ts"].as_i64().unwrap_or(0);
            start.map(|s| ts >= s).unwrap_or(true) && end.map(|e| ts <= e).unwrap_or(true)
        })
        .collect();
    if filtered.is_empty() {
        return format!("{DISCLAIMER}\nNo bars in the selected window.");
    }
    let first = &filtered[0];
    let last = &filtered[filtered.len() - 1];
    let alerts = snap["alerts"].as_array().cloned().unwrap_or_default();
    let in_win = alerts
        .iter()
        .filter(|a| {
            let ts = a["ts"].as_i64().unwrap_or(0);
            start.map(|s| ts >= s).unwrap_or(true) && end.map(|e| ts <= e).unwrap_or(true)
        })
        .count();
    format!(
        "{DISCLAIMER}\nAdvisory regime summary for the selected window (analysis only; not investment advice).\nBars: {}. First ts {} ({}), last ts {} ({}).\nLast close SPY {:.4} QQQ {:.4}. Last corr {:?}. Alerts in window: {in_win}.\nA human approves any change. This tool never trades.",
        filtered.len(),
        first["ts"],
        bar_date(first["ts"].as_i64().unwrap_or(0)),
        last["ts"],
        bar_date(last["ts"].as_i64().unwrap_or(0)),
        last["close"]["SPY"].as_f64().unwrap_or(0.0),
        last["close"]["QQQ"].as_f64().unwrap_or(0.0),
        last["corr"].as_f64(),
    )
}

fn compare_runs(a: &str, b: &str) -> String {
    let run = |src: &str| -> Result<(usize, usize, Value)> {
        let feed = ReplayFeed::open(src, &default_symbols())?;
        let mut pipe = StreamPipeline::open(&crate::paths::market_workspace()?)?;
        pipe.run_replay(&feed.ticks, 0.0, None, |_| {}, || false)?;
        let snap = pipe.chart_snapshot();
        Ok((
            pipe.ticks,
            snap["alerts"].as_array().map(|a| a.len()).unwrap_or(0),
            snap["points"]
                .as_array()
                .and_then(|p| p.last().cloned())
                .unwrap_or(json!({})),
        ))
    };
    match (run(a), run(b)) {
        (Ok(ra), Ok(rb)) => format!(
            "{DISCLAIMER}\nAdvisory comparison of two offline replay runs (analysis only; never trades).\nA ({a}): ticks {}, alerts {}, last close {:?}.\nB ({b}): ticks {}, alerts {}, last close {:?}.\nDifferences: ticks {:+}, alerts {:+}. A human approves any change.",
            ra.0, ra.1, ra.2.get("close"), rb.0, rb.1, rb.2.get("close"),
            rb.0 as i64 - ra.0 as i64,
            rb.1 as i64 - ra.1 as i64
        ),
        (Err(e), _) | (_, Err(e)) => format!("Compare failed: {e}"),
    }
}

fn advise(message: &str, start: Option<i64>, end: Option<i64>) -> String {
    let lower = message.to_lowercase();
    let local = call_openai_compatible(message).ok();
    let body = if lower.contains("compare") {
        compare_runs("sample", "sample")
    } else if lower.contains("regime") || lower.contains("window") {
        summarize_window(start, end)
    } else if lower.contains("explain") || lower.contains("backtest") || lower.contains("cost") {
        explain_sample_backtest()
    } else {
        format!(
            "{DISCLAIMER}\nAdvisory assistant (read-only). Ask to explain the backtest, summarise a chart window, or compare two replay runs. This tool never trades and is not investment advice."
        )
    };
    match local {
        Some(extra) if !extra.is_empty() => format!("{body}\n\nModel note (advisory): {extra}"),
        _ => body,
    }
}

fn call_openai_compatible(message: &str) -> Result<String> {
    let base = std::env::var("CANTATA_AI_BASE_URL").unwrap_or_default();
    if base.is_empty() {
        return Err(Error::msg("no AI backend configured"));
    }
    let model = std::env::var("CANTATA_AI_MODEL").unwrap_or_else(|_| "local-model".into());
    let key = std::env::var("CANTATA_AI_API_KEY").unwrap_or_default();
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| Error::msg(e.to_string()))?;
    let mut req = client.post(&url).json(&json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "You are an advisory, read-only analysis assistant. Not investment advice. Never recommend or place trades. Remind the user that a human approves any change."},
            {"role": "user", "content": message}
        ]
    }));
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let resp = req.send().map_err(|e| Error::msg(e.to_string()))?;
    let v: Value = resp.json().map_err(|e| Error::msg(e.to_string()))?;
    Ok(v["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string())
}

pub fn run_mcp_stdio() -> Result<()> {
    if !ai_runtime_enabled() {
        return Err(Error::msg(
            "AI features are disabled. Compile with --features ai and set CANTATA_AI_ENABLED=1.",
        ));
    }
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    use std::io::{BufRead, Write};
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = serde_json::from_str(&line)?;
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let result = match method {
            "initialize" => {
                json!({"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}, "serverInfo": {"name": "cantata-market-demo", "version": "0.1.0"}})
            }
            "tools/list" => json!({"tools": mcp_tools()}),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                let args = req["params"].get("arguments").cloned().unwrap_or(json!({}));
                match call_tool(name, &args) {
                    Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}]}),
                    Err(e) => {
                        json!({"isError": true, "content": [{"type": "text", "text": e.to_string()}]})
                    }
                }
            }
            _ => json!({"ok": true}),
        };
        let resp = json!({"jsonrpc": "2.0", "id": id, "result": result});
        writeln!(stdout, "{resp}")?;
        stdout.flush()?;
    }
    let _ = repo_root();
    let _ = HashMap::<String, String>::new();
    Ok(())
}

const CHAT_HTML: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Cantata market demo: advisory chat</title>
<style>
body{font:14px system-ui,sans-serif;margin:16px;background:#fafafa;color:#222;max-width:800px}
.disc{background:#fff4d6;border:1px solid #e0b84a;padding:8px;margin:8px 0}
#log{white-space:pre-wrap;background:#fff;border:1px solid #ddd;padding:8px;min-height:200px}
</style></head><body>
<h1>Advisory chat (read-only)</h1>
<div class="disc">Analysis only. Not investment advice. Never trades. A human approves any change. Past performance does not predict future results.</div>
<div id="log"></div>
<p><input id="msg" size="60" placeholder="Ask to explain the backtest, summarise a window, or compare runs">
<button id="send">Send</button></p>
<script src="/ai/chat.js"></script>
</body></html>"#;

const CHAT_JS: &str = r#""use strict";
const log = document.getElementById("log");
async function send() {
  const message = document.getElementById("msg").value;
  const r = await fetch("/api/ai/chat", {method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify({message})});
  const j = await r.json();
  log.textContent += "\n> " + message + "\n" + j.reply + "\n";
}
document.getElementById("send").onclick = send;
"#;
