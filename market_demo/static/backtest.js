// Copyright 2026 Roy Woods
"use strict";
const $ = id => document.getElementById(id);
const fmtDate = t => new Date(t * 1000).toISOString().slice(0, 10);
const pct = v => v === null || v === undefined ? "n/a" : (v * 100).toFixed(2) + "%";
const usd = v => v.toLocaleString("en-US", {maximumFractionDigits: 0});
const COLORS = {strategy: "#1b7f3b", bh: "#444", spy: "#1f5fbf", qqq: "#c0392b"};
function plot(id, title, xs, series, fmt) {
  const c = $(id), g = c.getContext("2d"), W = c.width, H = c.height, L = 62, R = 10, T = 22, B = 20;
  g.clearRect(0, 0, W, H); g.font = "12px sans-serif"; g.fillStyle = "#333"; g.fillText(title, 6, 14);
  const vals = series.flatMap(s => s.ys); let lo = Math.min(...vals), hi = Math.max(...vals);
  if (hi === lo) { hi += 1; lo -= 1; }
  const n = xs.length, x = i => L + (W - L - R) * i / (n - 1), y = v => H - B - (H - B - T) * (v - lo) / (hi - lo);
  g.strokeStyle = "#eee"; g.fillStyle = "#888";
  for (let k = 0; k <= 4; k++) { const v = lo + (hi - lo) * k / 4; g.beginPath(); g.moveTo(L, y(v)); g.lineTo(W - R, y(v)); g.stroke(); g.fillText(fmt(v), 2, y(v) + 4); }
  [0, Math.floor(n / 2), n - 1].forEach(i => g.fillText(fmtDate(xs[i]), Math.min(x(i), W - 70), H - 5));
  let lx = 220;
  series.forEach(s => {
    g.strokeStyle = s.color; g.lineWidth = s.w || 1.5; g.setLineDash(s.dash || []); g.beginPath();
    s.ys.forEach((v, i) => i ? g.lineTo(x(i), y(v)) : g.moveTo(x(i), y(v))); g.stroke(); g.setLineDash([]);
    g.fillStyle = s.color; g.fillText(s.label, lx, 14); lx += g.measureText(s.label).width + 24;
  });
}
function drawdown(ys) { let p = -Infinity; return ys.map(v => { p = Math.max(p, v); return v / p - 1; }); }
function render(R, key) {
  const st = R.stats, cols = [[key, R.labels[key], "strategy"], ["bh", R.baselines.bh], ["spy", R.baselines.spy], ["qqq", R.baselines.qqq]];
  const rows = [["Total return", s => pct(s.total_return)], ["Annualized return", s => pct(s.annualized_return)],
    ["Max drawdown", s => pct(s.max_drawdown)], ["Sharpe (rf=0)", s => s.sharpe.toFixed(2)],
    ["Win rate (round trips)", s => s.win_rate === null ? "n/a" : (s.win_rate * 100).toFixed(1) + "%"],
    ["Round trips", s => s.round_trips], ["Trades (fills)", s => s.trades],
    ["Turnover / yr (x equity)", s => s.turnover_annual.toFixed(2) + "x"], ["Avg exposure", s => (s.avg_exposure * 100).toFixed(0) + "%"],
    ["Costs paid (USD)", s => usd(s.costs_total)], ["End equity (USD)", s => usd(s.end_equity)]];
  const t = $("stats"); t.replaceChildren();
  const hr = t.insertRow(); hr.appendChild(document.createElement("th"));
  cols.forEach(c => { const th = document.createElement("th"); th.textContent = c[1]; hr.appendChild(th); });
  rows.forEach(([name, fn]) => { const r = t.insertRow(); r.insertCell().textContent = name; cols.forEach(c => { r.insertCell().textContent = fn(st[c[0]]); }); });
  const xs = R.equity.map(e => e.ts);
  plot("eq", "Equity (USD)", xs, [
    {label: R.labels[key], color: COLORS.strategy, ys: R.equity.map(e => e[key]), w: 2},
    {label: "Buy & hold 50/50", color: COLORS.bh, ys: R.equity.map(e => e.bh), w: 2},
    {label: "SPY", color: COLORS.spy, dash: [4, 3], ys: R.equity.map(e => e.spy), w: 1},
    {label: "QQQ", color: COLORS.qqq, dash: [4, 3], ys: R.equity.map(e => e.qqq), w: 1}], usd);
  plot("dd", "Drawdown from peak", xs, [
    {label: R.labels[key], color: COLORS.strategy, ys: drawdown(R.equity.map(e => e[key]))},
    {label: "Buy & hold 50/50", color: COLORS.bh, ys: drawdown(R.equity.map(e => e.bh))}], v => (v * 100).toFixed(0) + "%");
  const tr = R.trades[key], tb = $("trades"); tb.replaceChildren();
  const h = tb.insertRow(); ["Fill date", "Symbol", "Side", "Shares", "Fill price", "Costs", "PnL", "Position after", "Signal bar"].forEach(x => { const th = document.createElement("th"); th.textContent = x; h.appendChild(th); });
  tr.forEach(x => { const r = tb.insertRow();
    [fmtDate(x.ts), x.symbol, x.side, x.shares, x.price.toFixed(2), x.costs.toFixed(2), x.pnl.toFixed(2), x.position_after, fmtDate(x.signal_ts)].forEach((v, i) => {
      const c = r.insertCell(); c.textContent = v; if (i === 6) c.className = x.pnl >= 0 ? "pos" : "neg"; }); });
  $("tradenote").textContent = `${tr.length} fills. Each fill is at the OPEN of the bar after its signal bar. PnL is realised, net of that fill's costs (opening fills show their costs as a loss).`;
}
async function main() {
  const R = await (await fetch("/api/backtest", {cache: "no-store"})).json();
  $("disc").textContent = R.disclaimer; $("look").textContent = R.lookahead_note;
  if (R.synthetic_note) { $("syn").hidden = false; $("syn").textContent = R.synthetic_note; }
  $("meta").textContent = `${fmtDate(R.first_ts)} to ${fmtDate(R.last_ts)} | ${R.data_label}`;
  const sel = $("strat");
  Object.keys(R.labels).forEach(k => { const o = document.createElement("option"); o.value = k; o.textContent = R.labels[k]; sel.appendChild(o); });
  sel.value = R.default; sel.onchange = () => render(R, sel.value); render(R, sel.value);
}
main().catch(e => { $("meta").textContent = "failed to load: " + e; });
