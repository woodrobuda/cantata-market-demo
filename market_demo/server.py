# Copyright 2026 Roy Woods
"""Minimal read-only chart server bound to 127.0.0.1 (stdlib only, no CDN)."""
from __future__ import annotations

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

STATIC = Path(__file__).resolve().parent / "static"
FILES = {"/": ("index.html", "text/html; charset=utf-8"),
         "/app.js": ("app.js", "text/javascript; charset=utf-8")}
SECURITY_HEADERS = {
    "Content-Security-Policy": "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'",
    "X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer", "Cache-Control": "no-store",
}


BT_FILES = {"/": ("backtest.html", "text/html; charset=utf-8"),
            "/backtest.js": ("backtest.js", "text/javascript; charset=utf-8")}


def make_handler(snapshot, lock: threading.Lock, mode: str, backtest: dict | None = None):
    bt_json = json.dumps(backtest).encode() if backtest is not None else None

    class Handler(BaseHTTPRequestHandler):
        server_version = "cantata-market-demo"
        sys_version = ""

        def _send(self, code: int, body: bytes, ctype: str):
            self.send_response(code)
            self.send_header("Content-Type", ctype); self.send_header("Content-Length", str(len(body)))
            for k, v in SECURITY_HEADERS.items():
                self.send_header(k, v)
            self.end_headers(); self.wfile.write(body)

        def do_GET(self):
            path = self.path.split("?", 1)[0]
            if bt_json is not None:                       # backtest page: static result, read-only
                if path == "/api/backtest":
                    return self._send(200, bt_json, "application/json")
                if path in BT_FILES:
                    name, ctype = BT_FILES[path]
                    return self._send(200, (STATIC / name).read_bytes(), ctype)
                return self._send(404, b"not found", "text/plain")
            if path == "/api/state":
                with lock:
                    data = snapshot()
                data["mode"] = mode
                return self._send(200, json.dumps(data).encode(), "application/json")
            if path in FILES:
                name, ctype = FILES[path]
                return self._send(200, (STATIC / name).read_bytes(), ctype)
            self._send(404, b"not found", "text/plain")

        def log_message(self, *args):  # keep the console quiet
            pass

    return Handler


def start_server(snapshot, lock: threading.Lock, port: int = 8765, mode: str = "replay", backtest: dict | None = None):
    srv = ThreadingHTTPServer(("127.0.0.1", port), make_handler(snapshot, lock, mode, backtest))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv
