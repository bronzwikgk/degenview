# Screener Metrics Implementation Change Log — 2026-11-30

## Scope

Implemented the missing daily-local-NSE screener metrics proposed in
`E:\algo_trading_model\docs\screener_metrics_watchlist_proposal.md`.

## Changes

| Area | Implemented change | Files |
| --- | --- | --- |
| Query grammar | Added `atr_pct(n)`, `weekly_atr_pct(n)`, `highest(source,n)`, `lowest(source,n)`, `range_position_pct(n)`, `turnover(n)`, and `avg_turnover(n)`. Added `change_pct(n)` and `perf_pct(n)` aliases for `return(n)`. | `src/model/screener/mod.rs` |
| Metric evaluation | Added daily true-range ATR percent, calendar-week aggregated ATR percent, rolling extremes, range-position percentage, turnover sum, and average daily turnover. | `src/model/screener/mod.rs` |
| Data sufficiency | Updated history requirements so a scan reads enough daily bars for ATR, weekly ATR, rolling range, and turnover calculations. | `src/model/screener/mod.rs` |
| Condition builder | Added all new metric expressions to the Local NSE Screener's “Add condition” picker and updated the field-help text. | `src/workspace/watchlist.rs` |
| Tests | Added parser/evaluator coverage for ATR %, rolling high/low, range position, turnover, aliases, and weekly ATR availability. | `src/model/screener/mod.rs` |

## Semantics

- `atr_pct(14)`: simple average True Range across the latest 14 daily bars, divided by latest close × 100.
- `weekly_atr_pct(14)`: first aggregates daily bars into Monday-based calendar-week candles, then applies the same ATR-percent calculation.
- `highest(high,100)` / `lowest(low,100)`: extrema of the named OHLC source across the latest 100 daily bars.
- `range_position_pct(100)`: current close's location from 0 to 100 inside the latest 100-bar low-to-high range. It is unavailable when that range has zero height.
- `turnover(20)`: sum of `close × volume` for the latest 20 daily bars.
- `avg_turnover(20)`: `turnover(20) / 20`.
- `change_pct(20)` and `perf_pct(20)`: aliases of `return(20)`.

## Existing functionality retained

Saved queries, nested Boolean grouping, local-NSE scans, result tables, and “Save matches as Watchlist” already existed and remain unchanged.

## Verification

Focused Rust tests: `cargo test --lib model::screener::tests -- --nocapture`.
The repository has unrelated existing compiler/test warnings; this batch introduces no expected warning or error.
