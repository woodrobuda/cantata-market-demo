# Copyright 2026 Roy Woods
"""Regenerate deterministic golden outputs from the frozen Python reference.

Uses only the shipped synthetic fixtures. No network. Analysis only.
"""
from __future__ import annotations

import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(__file__).resolve().parents[1] / "golden"
SOURCE_COMMIT = "e37277fe23f939e68c296162e4402f92d3b020d0"


def main() -> None:
    import sys

    sys.path.insert(0, str(ROOT))
    from market_demo.backtest import format_report, load_daily_ticks, run_backtest
    from market_demo.feeds import ReplayFeed
    from market_demo.regimes import SAMPLE_REGIMES, format_summary_md, run_regimes
    from market_demo.runtime import StreamPipeline

    OUT.mkdir(parents=True, exist_ok=True)
    pipe = StreamPipeline()
    pipe.run_replay(ReplayFeed("sample"))
    (OUT / "replay_snapshot.json").write_text(json.dumps(pipe.chart.snapshot()), encoding="utf-8")
    ticks = load_daily_ticks("sample_1d")
    label = "synthetic sample (market_demo/data/sample_spy_qqq_1d.csv)"
    result = run_backtest(ticks, data_label=label, synthetic=True)
    (OUT / "backtest.json").write_text(json.dumps(result), encoding="utf-8")
    (OUT / "backtest_report.txt").write_text(format_report(result, "combo") + "\n", encoding="utf-8")
    bundle = run_regimes(ticks, SAMPLE_REGIMES, synthetic=True, data_label=label)
    (OUT / "regimes.json").write_text(json.dumps(bundle), encoding="utf-8")
    (OUT / "regimes_summary.md").write_text(format_summary_md(bundle), encoding="utf-8")
    sha = subprocess.check_output(["git", "-C", str(ROOT), "rev-parse", "HEAD"], text=True).strip()
    manifest = {
        "source_commit": SOURCE_COMMIT,
        "generated_from_head": sha,
        "python_lib_and_test_paths": ["market_demo", "tests"],
        "generator": "frozen Python reference on synthetic fixtures",
        "disclaimer": result["disclaimer"],
    }
    (OUT / "MANIFEST.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"wrote goldens to {OUT}")


if __name__ == "__main__":
    main()
