# Project Tracker and Production Screener — 2026-11-30

## Delivered

| Module | Change | File |
| --- | --- | --- |
| Screener grammar | `month_turnover(0)` now correctly represents the current calendar month; zero remains invalid for all other period metrics. | `src/model/screener/mod.rs` |
| Screener grammar | Added a field-times-constant right operand, enabling `close >= highest(high,100) * 0.88`. | `src/model/screener/mod.rs` |
| Production presets | Added and persistently seeds Turnover, Tier 1 High-Elasticity Swing Leaders, and Steady Trend Expansion (Tier 2). | `src/workspace/watchlist.rs` |
| Result analysis | Added sortable ATR %, 100-bar range position %, and 20-day average-turnover columns. | `src/workspace/watchlist.rs` |
| Project tracker | Added project filtering, deletion, persisted task due-date text, and persisted parent-task selection. | `src/workspace/projects.rs` |

## Local-first boundary

Projects remain per-device workspace data. This batch does not add cloud sharing, external project-management integration, or MCP task editing. The Screener remains daily Local NSE data only.

## Verification

`cargo check --lib` and focused `model::screener::tests` are the relevant automated checks. Existing unrelated repository warnings are outside this change.
