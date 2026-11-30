# Project Tracker and Production Screener — 2026-11-30

## Delivered

| Module | Change | File |
| --- | --- | --- |
| Screener grammar | `month_turnover(0)` now correctly represents the current calendar month; zero remains invalid for all other period metrics. | `src/model/screener/mod.rs` |
| Screener grammar | Added a field-times-constant right operand, enabling `close >= highest(high,100) * 0.88`. | `src/model/screener/mod.rs` |
| Production presets | Added and persistently seeds Turnover, Tier 1 High-Elasticity Swing Leaders, and Steady Trend Expansion (Tier 2). | `src/workspace/watchlist.rs` |
| Result analysis | Added sortable ATR %, 100-bar range position %, and 20-day average-turnover columns. | `src/workspace/watchlist.rs` |
| Project tracker | Added project filtering, deletion, persisted task due-date text, and persisted parent-task selection. | `src/workspace/projects.rs` |
| Screener correctness | Scanner now fetches at least 110 daily bars so its standard ATR/range/turnover result columns have sufficient history even for a short filter. | `src/workspace/watchlist.rs` |
| Project safety | Replaced sentinel-name deletion with a destructive confirmation dialog; task edits update their individual modification time. | `src/workspace/projects.rs` |

## Local-first boundary

Projects remain per-device workspace data. This batch does not add cloud sharing, external project-management integration, or MCP task editing. The Screener remains daily Local NSE data only.

F&O membership cannot be inferred from OHLCV. A future F&O screen requires an authoritative NSE
F&O eligibility dataset and its refresh policy; it is not claimed by the Tier 1 preset label.

## Verification

`cargo check --lib` and focused `model::screener::tests` are the relevant automated checks. Existing unrelated repository warnings are outside this change.
