// Copyright 2026 Roy Woods
"use strict";
const COLORS = {SPY: "#1f5fbf", QQQ: "#c0392b"};
function plot(id, title, series, fixed) {
  const c = document.getElementById(id), g = c.getContext("2d"), W = c.width, H = c.height, P = 36;
  g.clearRect(0, 0, W, H); g.fillStyle = "#333"; g.font = "12px sans-serif"; g.fillText(title, 6, 14);
  const vals = series.flatMap(s => s.ys.filter(v => v !== null && Number.isFinite(v)));
  if (!vals.length) return;
  let lo = fixed ? fixed[0] : Math.min(...vals), hi = fixed ? fixed[1] : Math.max(...vals);
  if (hi === lo) { hi += 1; lo -= 1; }
  const n = Math.max(...series.map(s => s.ys.length));
  const x = i => P + (W - 2 * P) * (n > 1 ? i / (n - 1) : 0), y = v => H - 18 - (H - 36) * (v - lo) / (hi - lo);
  g.fillStyle = "#888"; g.fillText(hi.toFixed(3), 2, 28); g.fillText(lo.toFixed(3), 2, H - 20);
  series.forEach((s, k) => {
    g.strokeStyle = s.color; g.setLineDash(s.dash || []); g.beginPath(); let pen = false;
    s.ys.forEach((v, i) => { if (v === null || !Number.isFinite(v)) { pen = false; return; }
      pen ? g.lineTo(x(i), y(v)) : g.moveTo(x(i), y(v)); pen = true; });
    g.stroke(); g.setLineDash([]); g.fillStyle = s.color; g.fillText(s.label, 120 + k * 150, 14);
  });
}
function rebase(pts, sym) {
  const first = pts.find(p => p.close[sym] !== undefined);
  return first ? pts.map(p => p.close[sym] !== undefined ? p.close[sym] / first.close[sym] * 100 : null) : [];
}
function rebaseOf(pts, sym, key) {
  const first = pts.find(p => p.close[sym] !== undefined);
  return pts.map(p => (p[key][sym] != null && first) ? p[key][sym] / first.close[sym] * 100 : null);
}
async function tick() {
  try {
    const r = await fetch("/api/state", {cache: "no-store"}); const s = await r.json(); const pts = s.points;
    const last = pts.length ? new Date(pts[pts.length - 1].ts * 1000).toLocaleString() : "waiting for data";
    document.getElementById("status").textContent = `mode: ${s.mode} | bars: ${pts.length} | last: ${last}`;
    const px = [];
    for (const sym of ["SPY", "QQQ"]) {
      px.push({label: sym + " (rebased 100)", color: COLORS[sym], ys: rebase(pts, sym)});
      px.push({label: sym + " fast EMA", color: COLORS[sym], dash: [4, 3], ys: rebaseOf(pts, sym, "fast")});
    }
    plot("px", "Price (rebased) + fast EMA", px);
    plot("vol", "Annualised rolling volatility", ["SPY", "QQQ"].map(sym =>
      ({label: sym, color: COLORS[sym], ys: pts.map(p => p.vol[sym] ?? null)})));
    plot("corr", "Rolling SPY-QQQ correlation", [{label: "corr", color: "#555", ys: pts.map(p => p.corr)}], [-1, 1]);
    const box = document.getElementById("alerts"); box.replaceChildren();
    s.alerts.slice().reverse().forEach(a => {
      const d = document.createElement("div");
      d.className = a.kind === "vol_spike" ? "vol" : (a.kind.endsWith("up") ? "up" : "down");
      d.textContent = `${new Date(a.ts * 1000).toLocaleTimeString()}  ${a.symbol}  ${a.kind}  ${a.detail}`;
      box.appendChild(d);
    });
  } catch (e) { document.getElementById("status").textContent = "disconnected"; }
}
tick(); setInterval(tick, 1000);
