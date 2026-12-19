// Copyright 2026 Roy Woods
//! Minimal read-only chart server bound to 127.0.0.1. Serves the existing
//! static JS/HTML/CSS front end. Analysis only; no order endpoints.

use crate::error::{Error, Result};
use crate::paths::static_dir;
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'";

#[derive(Clone)]
pub struct AppState {
    pub snapshot: Arc<Mutex<Box<dyn Fn() -> Value + Send>>>,
    pub mode: String,
    pub backtest: Option<Value>,
    pub ai_enabled: bool,
}

fn security_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h
}

fn send(code: StatusCode, body: Vec<u8>, ctype: &'static str) -> Response {
    let mut res = Response::new(Body::from(body));
    *res.status_mut() = code;
    res.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    for (k, v) in security_headers() {
        if let Some(k) = k {
            res.headers_mut().insert(k, v);
        }
    }
    res
}

fn read_static(name: &str) -> Result<Vec<u8>> {
    if name.contains("..") || name.contains('/') || name.contains('\\') {
        return Err(Error::msg("not found"));
    }
    Ok(std::fs::read(static_dir()?.join(name))?)
}

fn current_state(st: &AppState) -> Value {
    let mut data = (st.snapshot.lock().unwrap())();
    if let Some(obj) = data.as_object_mut() {
        obj.insert("mode".into(), Value::String(st.mode.clone()));
    }
    data
}

async fn handle_root(State(st): State<AppState>) -> Response {
    let name = if st.backtest.is_some() {
        "backtest.html"
    } else {
        "index.html"
    };
    match read_static(name) {
        Ok(b) => send(StatusCode::OK, b, "text/html; charset=utf-8"),
        Err(_) => send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain"),
    }
}

async fn handle_app_js(State(st): State<AppState>) -> Response {
    if st.backtest.is_some() {
        return send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain");
    }
    match read_static("app.js") {
        Ok(b) => send(StatusCode::OK, b, "text/javascript; charset=utf-8"),
        Err(_) => send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain"),
    }
}

async fn handle_backtest_js(State(st): State<AppState>) -> Response {
    if st.backtest.is_none() {
        return send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain");
    }
    match read_static("backtest.js") {
        Ok(b) => send(StatusCode::OK, b, "text/javascript; charset=utf-8"),
        Err(_) => send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain"),
    }
}

async fn handle_state(State(st): State<AppState>) -> Response {
    if st.backtest.is_some() {
        return send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain");
    }
    send(
        StatusCode::OK,
        serde_json::to_vec(&current_state(&st)).unwrap_or_else(|_| b"{}".to_vec()),
        "application/json",
    )
}

async fn handle_backtest_api(State(st): State<AppState>) -> Response {
    match &st.backtest {
        Some(v) => send(
            StatusCode::OK,
            serde_json::to_vec(v).unwrap_or_else(|_| b"{}".to_vec()),
            "application/json",
        ),
        None => send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain"),
    }
}

async fn handle_events(State(st): State<AppState>) -> Response {
    if st.backtest.is_some() {
        return send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain");
    }
    let payload = format!("data: {}\n\n", current_state(&st));
    let mut res = Response::new(Body::from(payload));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    for (k, v) in security_headers() {
        if let Some(k) = k {
            res.headers_mut().insert(k, v);
        }
    }
    res
}

async fn handle_not_found() -> Response {
    send(StatusCode::NOT_FOUND, b"not found".to_vec(), "text/plain")
}

pub fn router(state: AppState) -> Router {
    let app = Router::new()
        .route("/", get(handle_root))
        .route("/app.js", get(handle_app_js))
        .route("/backtest.js", get(handle_backtest_js))
        .route("/api/state", get(handle_state))
        .route("/api/backtest", get(handle_backtest_api))
        .route("/api/events", get(handle_events))
        .fallback(handle_not_found);
    #[cfg(feature = "ai")]
    let app = crate::ai::attach_routes(app);
    app.with_state(state)
}

pub struct ServerHandle {
    pub addr: SocketAddr,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    pub fn shutdown(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

pub fn start_server(
    snapshot: Box<dyn Fn() -> Value + Send>,
    port: u16,
    mode: &str,
    backtest: Option<Value>,
) -> Result<ServerHandle> {
    let state = AppState {
        snapshot: Arc::new(Mutex::new(snapshot)),
        mode: mode.to_string(),
        backtest,
        ai_enabled: crate::ai_gate(),
    };
    let (addr_tx, addr_rx) = std::sync::mpsc::channel();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
                .await
                .expect("bind");
            let addr = listener.local_addr().expect("addr");
            let _ = addr_tx.send(addr);
            let app = router(state);
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stop_rx.await;
                })
                .await
                .ok();
        });
    });
    let addr = addr_rx
        .recv()
        .map_err(|e| Error::msg(format!("server failed to start: {e}")))?;
    Ok(ServerHandle {
        addr,
        shutdown: Some(stop_tx),
        thread: Some(thread),
    })
}
