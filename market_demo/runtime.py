# Copyright 2026 Roy Woods
"""Run the saved Cantata workspace as a stream, one dataflow pass per tick.

Uses khoros-cantata-python's public pieces unchanged: HistoricalWorkspaceParser
(saved .wk format), NativeOperatorRegistry.register (MARKET toolbox) and
WorkspaceExecutor.restore (graph + fan-out).  Two gaps are bridged here:

* operators are stateless and registered per (toolbox, oname), so each restored
  node's ``executor`` is rebound to its own stateful glyph instance;
* Workspace.run() is one-shot, so streaming is ``reset()`` + ``run()`` per tick.
"""
from __future__ import annotations

import time
from pathlib import Path
from typing import Callable, Iterable

from khoros_cantata.kernel import DataObject, Port
from khoros_cantata.workspace_runtime import (HistoricalWorkspaceParser, NativeOperatorRegistry,
                                              WorkspaceExecutor, parse_command)

from .glyphs import GLYPHS, ChartSink, Glyph, Source

TOOLBOX = "MARKET"
WORKSPACE_FILE = Path(__file__).resolve().parent / "data" / "market_stream.wk"


def build_registry() -> NativeOperatorRegistry:
    reg = NativeOperatorRegistry()
    for oname, cls in GLYPHS.items():
        def unbound(p, i, oname=oname):
            raise RuntimeError(f"{TOOLBOX}:{oname} must be bound to a stateful glyph instance")
        reg.register(TOOLBOX, oname, unbound, list(cls.inputs), list(cls.outputs))
    return reg


def _bind(node, glyph: Glyph):
    def execute(n):
        vals = {k: p.data.value for k, p in n.inputs.items() if p.dav and p.data is not None}
        for name, val in glyph.step(vals).items():
            port = n.outputs.get(name) or Port(name, n, "output"); n.outputs[name] = port
            port.publish(DataObject(val, temporary=True, modified=True))
    node.executor = execute


class StreamPipeline:
    def __init__(self, workspace_path: Path = WORKSPACE_FILE):
        hws = HistoricalWorkspaceParser().parse(Path(workspace_path))
        self.ws = WorkspaceExecutor(build_registry()).restore(hws)
        self.glyphs: dict[str, Glyph] = {}
        for nid, node in self.ws.nodes.items():
            oname = node.context["oname"].lower()
            if node.context["toolbox"].upper() != TOOLBOX or oname not in GLYPHS:
                raise ValueError(f"unsupported glyph in workspace: {node.context['toolbox']}:{oname}")
            glyph = GLYPHS[oname](parse_command(node.context["command"])[1])
            self.glyphs[nid] = glyph; _bind(node, glyph)
        self.sources = [g for g in self.glyphs.values() if isinstance(g, Source)]
        sinks = [g for g in self.glyphs.values() if isinstance(g, ChartSink)]
        if len(self.sources) != 1 or len(sinks) != 1:
            raise ValueError("workspace needs exactly one msource and one mchart glyph")
        self.source, self.chart = self.sources[0], sinks[0]
        self.ticks = 0

    def push(self, bars: dict) -> None:
        """Run one dataflow pass for a tick of new bars."""
        if not bars:
            return
        self.source.current = bars
        self.ws.reset()
        if not self.ws.run():
            raise self.ws.error or RuntimeError("workspace failed")
        self.ticks += 1

    def run_replay(self, ticks: Iterable[dict], speed: float = 0.0, max_ticks: int | None = None,
                   sleep: Callable[[float], None] = time.sleep, stop=lambda: False) -> int:
        for bars in ticks:
            if stop() or (max_ticks is not None and self.ticks >= max_ticks):
                break
            self.push(bars)
            if speed > 0:
                sleep(1.0 / speed)
        return self.ticks

    def run_live(self, feed, interval: float = 60.0, max_ticks: int | None = None,
                 sleep: Callable[[float], None] = time.sleep, stop=lambda: False, on_error=print) -> int:
        interval = max(5.0, float(interval))   # be polite to free feeds
        while not stop() and (max_ticks is None or self.ticks < max_ticks):
            try:
                self.push(feed.poll())
            except Exception as exc:  # keep streaming through transient feed errors
                on_error(f"feed error: {type(exc).__name__}: {str(exc)[:200]}")
            if max_ticks is not None and self.ticks >= max_ticks:
                break
            sleep(interval)
        return self.ticks
