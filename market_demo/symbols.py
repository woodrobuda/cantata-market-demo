# Copyright 2026 Roy Woods
"""Symbol allowlist. Every symbol entering the demo is checked here."""
from __future__ import annotations

ALLOWED_SYMBOLS: frozenset[str] = frozenset({"SPY", "QQQ"})


def validate_symbol(sym: object) -> str:
    if not isinstance(sym, str):
        raise ValueError("symbol must be a string")
    s = sym.strip().upper()
    if s not in ALLOWED_SYMBOLS:
        raise ValueError(f"symbol not in allowlist: {s[:12]!r}")
    return s


def validate_symbols(syms) -> tuple[str, ...]:
    out = tuple(dict.fromkeys(validate_symbol(s) for s in syms))
    if not out:
        raise ValueError("at least one symbol is required")
    return out
