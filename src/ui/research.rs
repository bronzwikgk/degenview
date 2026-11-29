//! Dedicated Research Runner tab.

use crate::host::paper::PaperHost;
use crate::lock::lock;
use crate::model::paper::{
    PaperInstrument, PaperOrderRequest, PaperOrderSide, PaperOrderType, PaperQuote,
    PaperTimeInForce,
};
use crate::model::watchlist::WatchlistInstrument;
use crate::model::research::{
    CampaignStatus, ExecutionModel, FrozenUniverse, HistoricalConfig, HistoricalTrade,
    PaperCampaign, PortfolioConfig, PortfolioLedger, RuleEvent, StageDefinition, StrategyRule,
    StrategyVersion, UniverseMember, allocate_portfolio,
    close_above_previous_high_entries, merge_universes, reb_breakout2_evaluation,
    simulate_long_with_stops,
};
use crate::model::{DataSource, Timeframe};
use crate::service::{
    fetch_klines,
    work_queue::{self, Pending},
};
use crate::store::{SharedStore, watchlist::WatchlistStore};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const KEY: &str = "workspace";

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
enum Section {
    #[default]
    Universe,
    Strategy,
    HistoricalTest,
    Reports,
    Campaigns,
}
#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum ReportView {
    #[default]
    Summary,
    EquityCurve,
    Trades,
    Signals,
    Symbols,
    Parameters,
    Diagnostics,
}
impl ReportView {
    const ALL: [Self; 7] = [
        Self::Summary,
        Self::EquityCurve,
        Self::Trades,
        Self::Signals,
        Self::Symbols,
        Self::Parameters,
        Self::Diagnostics,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Summary => "Summary",
            Self::EquityCurve => "Equity Curve",
            Self::Trades => "Trades",
            Self::Signals => "Signals",
            Self::Symbols => "Symbols",
            Self::Parameters => "Parameters",
            Self::Diagnostics => "Diagnostics",
        }
    }
}
impl Section {
    const ALL: [Self; 5] = [
        Self::Universe,
        Self::Strategy,
        Self::HistoricalTest,
        Self::Reports,
        Self::Campaigns,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Universe => "Universe",
            Self::Strategy => "Strategy",
            Self::HistoricalTest => "Historical Test",
            Self::Reports => "Reports",
            Self::Campaigns => "Paper Campaigns",
        }
    }
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct SavedResearch {
    universe_set: String,
    #[serde(default)]
    universe_set_name: String,
    #[serde(default)]
    saved_universe_sets: Vec<SavedUniverseSet>,
    #[serde(default)]
    screener_query: String,
    #[serde(default)]
    screener_snapshot_name: String,
    #[serde(default)]
    saved_screener_queries: Vec<SavedQuery>,
    #[serde(default)]
    screener_snapshots: Vec<SavedSnapshot>,
    strategy_name: String,
    #[serde(default)]
    strategy_summary: String,
    #[serde(default)]
    strategy_versions: Vec<StrategyVersion>,
    #[serde(default)]
    strategy_rule: StrategyRule,
    context_signal: String,
    context_trigger: String,
    context_confirmation: String,
    setup_signal: String,
    setup_trigger: String,
    setup_confirmation: String,
    entry_signal: String,
    entry_trigger: String,
    entry_confirmation: String,
    #[serde(default)]
    invalidation: String,
    #[serde(default)]
    exit_rule: String,
    start: String,
    end: String,
    execution: String,
    #[serde(default = "default_stop_loss")]
    stop_loss_pct: f64,
    #[serde(default = "default_target")]
    target_pct: f64,
    #[serde(default = "default_max_holding")]
    max_holding_bars: usize,
    #[serde(default = "default_reb_setup_max_age")]
    reb_setup_max_age: usize,
    #[serde(default)]
    commission_pct: f64,
    #[serde(default)]
    slippage_pct: f64,
    #[serde(default = "default_initial_capital")]
    initial_capital: f64,
    #[serde(default = "default_position_size")]
    position_size_pct: f64,
    #[serde(default = "default_max_positions")]
    max_concurrent_positions: usize,
    #[serde(default)]
    reports: Vec<RunReport>,
    #[serde(default)]
    campaigns: Vec<PaperCampaign>,
}
#[derive(Clone, Deserialize, Serialize)]
struct SavedSnapshot {
    name: String,
    universe: FrozenUniverse,
}
#[derive(Clone, Deserialize, Serialize)]
struct SavedUniverseSet {
    name: String,
    sources: String,
}
#[derive(Clone, Deserialize, Serialize)]
struct SavedQuery {
    name: String,
    query: String,
}
const fn default_stop_loss() -> f64 {
    5.0
}
const fn default_target() -> f64 {
    10.0
}
const fn default_max_holding() -> usize {
    45
}
const fn default_reb_setup_max_age() -> usize {
    20
}
const fn default_initial_capital() -> f64 { 100_000.0 }
const fn default_position_size() -> f64 { 10.0 }
const fn default_max_positions() -> usize { 5 }

/// Converts an ISO calendar day to UTC midnight without relying on the host locale/timezone.
fn parse_day(text: &str) -> Result<Option<i64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let mut fields = text.split('-');
    let year = fields.next().and_then(|value| value.parse::<i64>().ok());
    let month = fields.next().and_then(|value| value.parse::<i64>().ok());
    let day = fields.next().and_then(|value| value.parse::<i64>().ok());
    if fields.next().is_some()
        || !matches!((year, month, day), (Some(_), Some(1..=12), Some(1..=31)))
    {
        return Err("Dates must use YYYY-MM-DD.".into());
    }
    let (mut year, month, day) = (year.unwrap(), month.unwrap(), day.unwrap());
    year -= i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let month_offset = if month > 2 { -3 } else { 9 };
    let doy = (153 * (month + month_offset) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Ok(Some((era * 146_097 + doe - 719_468) * 86_400_000))
}
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |value| value.as_millis() as i64)
}
fn scan_screener_snapshot(query: String, name: String) -> Result<SavedSnapshot, String> {
    let expression = crate::model::screener::parse(&query).map_err(|error| error.to_string())?;
    let symbols =
        crate::service::market::local_csv::symbols().map_err(|error| error.to_string())?;
    let bars_needed = crate::model::screener::required_bars(&expression).max(2) as u32;
    let members = symbols
        .into_iter()
        .filter_map(|symbol| {
            let bars =
                fetch_klines(DataSource::Local, &symbol, Timeframe::DAY_1, bars_needed).ok()?;
            crate::model::screener::matches(&expression, &bars).then_some(UniverseMember {
                source: "Local".into(),
                symbol,
                universe_labels: vec![name.clone()],
            })
        })
        .collect();
    Ok(SavedSnapshot {
        name,
        universe: FrozenUniverse {
            as_of_ms: now_ms(),
            members,
        },
    })
}
fn evaluate_campaign(campaign: &mut PaperCampaign, paper: &mut PaperHost) -> Result<usize, String> {
    if campaign.status != CampaignStatus::Active {
        return Ok(0);
    }
    let mut submitted = 0;
    for member in &campaign.universe.members {
        if member.source != "Local" {
            continue;
        }
        let bars = fetch_klines(DataSource::Local, &member.symbol, Timeframe::DAY_1, 1500)
            .map_err(|error| error.to_string())?;
        if bars.len() < 2 {
            continue;
        }
        let last = bars.last().expect("checked");
        if last.close_time <= campaign.activated_at_ms {
            continue;
        }
        let is_entry = match campaign.rule {
            StrategyRule::PreviousHighClose => last.close > bars[bars.len() - 2].high,
            StrategyRule::RebBreakout2 => reb_breakout2_evaluation(&bars, campaign.reb_setup_max_age)
                .entries
                .last()
                .copied()
                .unwrap_or(false),
        };
        if !is_entry {
            continue;
        }
        let signal_key = format!("{}:{}:{}", member.source, member.symbol, last.close_time);
        if campaign.evaluated_signal_keys.contains(&signal_key) {
            continue;
        }
        let instrument = PaperInstrument::chart(&member.symbol, &member.symbol, DataSource::Local);
        paper
            .process_quote(PaperQuote {
                instrument_key: instrument.key.clone(),
                bid: Some(last.close),
                ask: Some(last.close),
                last: Some(last.close),
                timestamp: last.close_time,
                is_market_open: true,
            })
            .map_err(|error| error.to_string())?;
        let order_id = paper
            .submit(PaperOrderRequest {
                account_id: campaign.account_id,
                instrument: instrument.clone(),
                side: PaperOrderSide::Buy,
                kind: PaperOrderType::Market,
                quantity: 1.0,
                limit_price: None,
                stop_price: None,
                time_in_force: PaperTimeInForce::GoodTilCanceled,
                take_profit: (campaign.target_pct > 0.0)
                    .then_some(last.close * (1.0 + campaign.target_pct / 100.0)),
                stop_loss: (campaign.stop_loss_pct > 0.0)
                    .then_some(last.close * (1.0 - campaign.stop_loss_pct / 100.0)),
            })
            .map_err(|error| error.to_string())?;
        paper
            .process_quote(PaperQuote {
                instrument_key: instrument.key,
                bid: Some(last.close),
                ask: Some(last.close),
                last: Some(last.close),
                timestamp: last.close_time,
                is_market_open: true,
            })
            .map_err(|error| error.to_string())?;
        campaign.submitted_order_ids.push(order_id);
        campaign.evaluated_signal_keys.push(signal_key);
        submitted += 1;
    }
    Ok(submitted)
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct RunReport {
    #[serde(default)]
    strategy_version_id: String,
    #[serde(default)]
    universe_size: usize,
    #[serde(default)]
    start_ms: Option<i64>,
    #[serde(default)]
    end_ms: Option<i64>,
    #[serde(default)]
    config: Option<HistoricalConfig>,
    #[serde(default)]
    portfolio_config: Option<PortfolioConfig>,
    #[serde(default)]
    universe_members: Vec<UniverseMember>,
    #[serde(default)]
    universe_as_of_ms: i64,
    scanned: usize,
    skipped: usize,
    trades: Vec<ResearchTrade>,
    #[serde(default)]
    signals: Vec<ResearchSignal>,
    #[serde(default)]
    diagnostics: Vec<SymbolDiagnostic>,
    #[serde(default)]
    portfolio: Option<PortfolioLedger>,
}
#[derive(Clone, Deserialize, Serialize)]
struct SymbolDiagnostic {
    symbol: String,
    reason: String,
}
#[derive(Clone, Deserialize, Serialize)]
struct ResearchTrade {
    symbol: String,
    universe_labels: Vec<String>,
    #[serde(default)]
    candidate_key: String,
    entry_time: i64,
    exit_time: i64,
    trade: HistoricalTrade,
}
#[derive(Clone, Deserialize, Serialize)]
struct ResearchSignal {
    symbol: String,
    universe_labels: Vec<String>,
    candidate_key: String,
    event: RuleEvent,
}
impl RunReport {
    fn net_return(&self) -> f64 {
        self.trades.iter().map(|row| row.trade.net_return_pct).sum()
    }
    fn wins(&self) -> usize {
        self.trades
            .iter()
            .filter(|row| row.trade.net_return_pct > 0.0)
            .count()
    }
    fn average_win_loss(&self) -> (f64, f64) {
        let wins: Vec<f64> = self
            .trades
            .iter()
            .filter_map(|row| (row.trade.net_return_pct > 0.0).then_some(row.trade.net_return_pct))
            .collect();
        let losses: Vec<f64> = self
            .trades
            .iter()
            .filter_map(|row| (row.trade.net_return_pct <= 0.0).then_some(row.trade.net_return_pct))
            .collect();
        (
            wins.iter().sum::<f64>() / wins.len().max(1) as f64,
            losses.iter().sum::<f64>() / losses.len().max(1) as f64,
        )
    }
    fn max_drawdown(&self) -> f64 {
        let mut equity = 0.0_f64;
        let mut peak = 0.0_f64;
        let mut drawdown = 0.0_f64;
        for row in &self.trades {
            equity += row.trade.net_return_pct;
            peak = peak.max(equity);
            drawdown = drawdown.min(equity - peak);
        }
        drawdown
    }
    fn portfolio_max_drawdown(&self) -> f64 {
        let Some(portfolio) = &self.portfolio else {
            return self.max_drawdown();
        };
        let mut peak = f64::NEG_INFINITY;
        let mut drawdown = 0.0_f64;
        for (_, equity) in &portfolio.equity {
            peak = peak.max(*equity);
            drawdown = drawdown.min(*equity - peak);
        }
        drawdown
    }
    fn same_bar_ambiguities(&self) -> usize {
        self.trades
            .iter()
            .filter(|row| row.trade.same_bar_ambiguous)
            .count()
    }
    fn exits(&self, reason: crate::model::research::ExitReason) -> usize {
        self.trades
            .iter()
            .filter(|row| row.trade.reason == reason)
            .count()
    }
    fn by_universe(&self) -> BTreeMap<&str, (usize, f64)> {
        let mut result = BTreeMap::new();
        for row in &self.trades {
            for label in &row.universe_labels {
                let entry = result.entry(label.as_str()).or_insert((0, 0.0));
                entry.0 += 1;
                entry.1 += row.trade.net_return_pct;
            }
        }
        result
    }
    fn universe_ledgers(&self) -> BTreeMap<&str, PortfolioLedger> {
        let Some(config) = self.portfolio_config else { return BTreeMap::new() };
        let mut trades: BTreeMap<&str, Vec<(i64, i64, f64)>> = BTreeMap::new();
        for row in &self.trades {
            for label in &row.universe_labels {
                trades.entry(label).or_default().push((row.entry_time, row.exit_time, row.trade.net_return_pct));
            }
        }
        trades.into_iter().map(|(label, values)| (label, allocate_portfolio(&values, config))).collect()
    }
}
fn run_local(
    members: Vec<UniverseMember>,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    config: HistoricalConfig,
    portfolio_config: PortfolioConfig,
    rule: StrategyRule,
    reb_setup_max_age: usize,
    strategy_version_id: String,
    universe_as_of_ms: i64,
) -> RunReport {
    let mut report = RunReport {
        strategy_version_id,
        universe_size: members.len(),
        start_ms,
        end_ms,
        config: Some(config),
        portfolio_config: Some(portfolio_config),
        universe_members: members.clone(),
        universe_as_of_ms,
        ..Default::default()
    };
    for member in members {
        if member.source != "Local" {
            report.skipped += 1;
            report.diagnostics.push(SymbolDiagnostic {
                symbol: member.symbol,
                reason: "Unsupported data source for daily Local NSE runner".into(),
            });
            continue;
        }
        match fetch_klines(DataSource::Local, &member.symbol, Timeframe::DAY_1, 1500) {
            Ok(candles) => {
                let candles: Vec<_> = candles
                    .into_iter()
                    .filter(|bar| start_ms.is_none_or(|start| bar.open_time >= start))
                    .filter(|bar| end_ms.is_none_or(|end| bar.open_time <= end))
                    .collect();
                if candles.len() <= 2 {
                    report.skipped += 1;
                    report.diagnostics.push(SymbolDiagnostic {
                        symbol: member.symbol,
                        reason: "Insufficient candles in selected date range".into(),
                    });
                    continue;
                }
                report.scanned += 1;
                let (entries, stops, events) = match rule {
                    StrategyRule::PreviousHighClose => {
                        (
                            close_above_previous_high_entries(&candles),
                            vec![None; candles.len()],
                            Vec::new(),
                        )
                    }
                    StrategyRule::RebBreakout2 => {
                        let evaluation = reb_breakout2_evaluation(&candles, reb_setup_max_age);
                        (evaluation.entries, evaluation.stops, evaluation.events)
                    }
                };
                report.signals.extend(events.iter().cloned().map(|event| ResearchSignal {
                    candidate_key: format!("{}:{}", member.symbol, event.candidate_id),
                    symbol: member.symbol.clone(),
                    universe_labels: member.universe_labels.clone(),
                    event,
                }));
                report
                    .trades
                    .extend(
                        simulate_long_with_stops(&candles, &entries, &stops, config)
                            .into_iter()
                            .map(|trade| {
                                let candidate_id = events.iter().find(|event| event.kind == crate::model::research::RuleEventKind::EntryConfirmed && event.bar_index == trade.signal_bar).map_or(trade.signal_bar, |event| event.candidate_id);
                                ResearchTrade {
                                    candidate_key: format!("{}:{candidate_id}", member.symbol),
                                    symbol: member.symbol.clone(),
                                    universe_labels: member.universe_labels.clone(),
                                    entry_time: candles[trade.entry_bar].close_time,
                                    exit_time: candles[trade.exit_bar].close_time,
                                    trade,
                                }
                            }),
                    );
            }
            Err(error) => {
                report.skipped += 1;
                report.diagnostics.push(SymbolDiagnostic {
                    symbol: member.symbol,
                    reason: format!("Data load failed: {error}"),
                });
            }
        }
    }
    report.portfolio = Some(allocate_portfolio(
        &report
            .trades
            .iter()
            .map(|trade| (trade.entry_time, trade.exit_time, trade.trade.net_return_pct))
            .collect::<Vec<_>>(),
        portfolio_config,
    ));
    report
}
pub struct ResearchTab {
    id: u64,
    section: Section,
    report_view: ReportView,
    loaded: bool,
    saved: SavedResearch,
    notice: Option<String>,
    run: Option<Pending<RunReport>>,
    report: Option<RunReport>,
    snapshot_run: Option<Pending<Result<SavedSnapshot, String>>>,
}
impl ResearchTab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            section: Section::default(),
            report_view: ReportView::default(),
            loaded: false,
            saved: SavedResearch {
                execution: "Next bar open".into(),
                stop_loss_pct: default_stop_loss(),
                target_pct: default_target(),
                max_holding_bars: default_max_holding(),
                reb_setup_max_age: default_reb_setup_max_age(),
                initial_capital: default_initial_capital(),
                position_size_pct: default_position_size(),
                max_concurrent_positions: default_max_positions(),
                ..Default::default()
            },
            notice: None,
            run: None,
            report: None,
            snapshot_run: None,
        }
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn title(&self) -> &str {
        "Research"
    }
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        store: &SharedStore,
        watchlist: &Arc<Mutex<WatchlistStore>>,
        paper: &Arc<Mutex<PaperHost>>,
    ) {
        if !self.loaded {
            self.loaded = true;
            if let Ok(s) = store.lock() {
                if let Some(v) = s.research_get(KEY) {
                    self.saved = v;
                    self.report = self.saved.reports.last().cloned();
                }
            }
        }
        ui.horizontal(|ui| {
            ui.heading("Research Runner");
            for s in Section::ALL {
                ui.selectable_value(&mut self.section, s, s.label());
            }
        });
        ui.separator();
        if let Some(run) = &mut self.run {
            if let Some(report) = run.poll() {
                self.saved.reports.push(report.clone());
                self.report = Some(report);
                if let Ok(s) = store.lock() {
                    if let Err(error) = s.research_set(KEY, &self.saved) {
                        self.notice =
                            Some(format!("Completed, but could not save the report: {error}"));
                    } else {
                        self.notice = Some("Completed and saved locally.".into());
                    }
                }
            }
            if !run.is_pending() {
                self.run = None;
            }
        }
        if let Some(run) = &mut self.snapshot_run {
            if let Some(result) = run.poll() {
                match result {
                    Ok(snapshot) => {
                        self.saved.screener_snapshots.push(snapshot);
                        self.notice = Some("Saved immutable screener snapshot locally.".into());
                    }
                    Err(error) => self.notice = Some(error),
                }
            }
            if !run.is_pending() {
                self.snapshot_run = None;
            }
        }
        match self.section {
            Section::Universe => {
                ui.label("Universe Set");
                ui.text_edit_multiline(&mut self.saved.universe_set);
                ui.small("Selected Watchlists and frozen screener snapshots. One line per source universe.");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.saved.universe_set_name)
                            .hint_text("Named Universe Set"),
                    );
                    if ui.button("Save Universe Set").clicked() {
                        let name = self.saved.universe_set_name.trim().to_owned();
                        if name.is_empty() || self.saved.universe_set.trim().is_empty() {
                            self.notice = Some("Name the Universe Set and select at least one source.".into());
                        } else {
                            self.saved.saved_universe_sets.retain(|set| set.name != name);
                            self.saved.saved_universe_sets.push(SavedUniverseSet {
                                name,
                                sources: self.saved.universe_set.clone(),
                            });
                            self.notice = Some("Saved named Universe Set locally.".into());
                        }
                    }
                });
                for saved in self.saved.saved_universe_sets.clone() {
                    if ui.button(format!("Load Universe Set: {}", saved.name)).clicked() {
                        self.saved.universe_set_name = saved.name.clone();
                        self.saved.universe_set = saved.sources.clone();
                    }
                    if ui.small_button("Delete Universe Set").clicked() {
                        self.saved.saved_universe_sets.retain(|set| set.name != saved.name);
                        self.notice = Some("Deleted named Universe Set locally.".into());
                    }
                }
                ui.separator();
                ui.label("Add Watchlist to Universe Set");
                let lists: Vec<String> = lock(watchlist)
                    .lists()
                    .iter()
                    .map(|list| list.name.clone())
                    .collect();
                for name in lists {
                    if ui.button(&name).clicked()
                        && !self
                            .saved
                            .universe_set
                            .lines()
                            .any(|line| line.trim() == name)
                    {
                        if !self.saved.universe_set.is_empty() {
                            self.saved.universe_set.push('\n');
                        }
                        self.saved.universe_set.push_str(&name);
                    }
                }
                ui.separator();
                ui.label("New Local NSE screener snapshot");
                ui.add(
                    egui::TextEdit::singleline(&mut self.saved.screener_snapshot_name)
                        .hint_text("Snapshot name"),
                );
                ui.add(
                    egui::TextEdit::multiline(&mut self.saved.screener_query)
                        .hint_text("close > ema(20) AND rsi(14) > 50"),
                );
                if ui.button("Save query").clicked() {
                    let name = self.saved.screener_snapshot_name.trim().to_owned();
                    if name.is_empty() {
                        self.notice = Some("Name the query first.".into());
                    } else {
                        self.saved
                            .saved_screener_queries
                            .retain(|saved| saved.name != name);
                        self.saved.saved_screener_queries.push(SavedQuery {
                            name,
                            query: self.saved.screener_query.clone(),
                        });
                        self.notice = Some("Saved query locally.".into());
                    }
                }
                for saved in self.saved.saved_screener_queries.clone() {
                    if ui.button(format!("Load query: {}", saved.name)).clicked() {
                        self.saved.screener_snapshot_name = saved.name.clone();
                        self.saved.screener_query = saved.query.clone();
                    }
                    if ui.small_button("Delete saved query").clicked() {
                        self.saved
                            .saved_screener_queries
                            .retain(|query| query.name != saved.name);
                        self.notice = Some("Deleted saved query locally.".into());
                    }
                }
                if ui
                    .add_enabled(
                        self.snapshot_run.is_none(),
                        egui::Button::new("Run and freeze screener snapshot"),
                    )
                    .clicked()
                {
                    let name = self.saved.screener_snapshot_name.trim().to_owned();
                    if name.is_empty() {
                        self.notice = Some("Name the screener snapshot first.".into());
                    } else {
                        let query = self.saved.screener_query.clone();
                        self.snapshot_run =
                            Some(work_queue::RESEARCH.start(Some(ui.ctx()), move || {
                                scan_screener_snapshot(query, name)
                            }));
                    }
                }
                if self.snapshot_run.is_some() {
                    ui.spinner();
                    ui.label("Scanning Local NSE data...");
                }
                for snapshot in self.saved.screener_snapshots.clone() {
                    let label = format!("Snapshot: {}", snapshot.name);
                    if ui
                        .button(format!("Add {label} ({})", snapshot.universe.members.len()))
                        .clicked()
                        && !self
                            .saved
                            .universe_set
                            .lines()
                            .any(|line| line.trim() == label)
                    {
                        if !self.saved.universe_set.is_empty() {
                            self.saved.universe_set.push('\n');
                        }
                        self.saved.universe_set.push_str(&label);
                    }
                    if ui.small_button(format!("Delete {label}")).clicked() {
                        self.saved
                            .screener_snapshots
                            .retain(|item| item.name != snapshot.name);
                        self.saved.universe_set = self
                            .saved
                            .universe_set
                            .lines()
                            .filter(|line| line.trim() != label)
                            .collect::<Vec<_>>()
                            .join("\n");
                        self.notice = Some("Deleted frozen screener snapshot locally.".into());
                    }
                    if ui.button(format!("Save {} as Watchlist", snapshot.name)).clicked() {
                        let mut lists = lock(watchlist);
                        let list_name = snapshot.name.clone();
                        let mut members = snapshot.universe.members.iter();
                        let first = members.next().map(|member| {
                            WatchlistInstrument::from_market(
                                DataSource::Local,
                                &member.symbol,
                                &member.symbol,
                            )
                        });
                        match lists.create_list(&list_name, first) {
                            Ok(list_id) => {
                                let mut added = 1usize.min(snapshot.universe.members.len());
                                for member in members {
                                    let item = WatchlistInstrument::from_market(
                                        DataSource::Local,
                                        &member.symbol,
                                        &member.symbol,
                                    );
                                    if lists.add_to_list(list_id, item).unwrap_or(false) {
                                        added += 1;
                                    }
                                }
                                self.notice = Some(format!("Created Watchlist {list_name} with {added} symbols."));
                            }
                            Err(error) => self.notice = Some(format!("Could not create Watchlist: {error}")),
                        }
                    }
                }
            }
            Section::Strategy => {
                ui.label("Strategy name");
                ui.text_edit_singleline(&mut self.saved.strategy_name);
                ui.label("Plain-language summary");
                ui.text_edit_multiline(&mut self.saved.strategy_summary);
                egui::ComboBox::from_id_salt("research-strategy-rule")
                    .selected_text(match self.saved.strategy_rule {
                        StrategyRule::PreviousHighClose => "Close above previous high",
                        StrategyRule::RebBreakout2 => "REB / Breakout #2",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.saved.strategy_rule,
                            StrategyRule::PreviousHighClose,
                            "Close above previous high",
                        );
                        ui.selectable_value(
                            &mut self.saved.strategy_rule,
                            StrategyRule::RebBreakout2,
                            "REB / Breakout #2",
                        );
                    });
                for (name, value) in [
                    ("Context signal", &mut self.saved.context_signal),
                    ("Context trigger", &mut self.saved.context_trigger),
                    ("Context confirmation", &mut self.saved.context_confirmation),
                    ("Setup signal", &mut self.saved.setup_signal),
                    ("Setup trigger", &mut self.saved.setup_trigger),
                    ("Setup confirmation", &mut self.saved.setup_confirmation),
                    ("Entry signal", &mut self.saved.entry_signal),
                    ("Entry trigger", &mut self.saved.entry_trigger),
                    ("Entry confirmation", &mut self.saved.entry_confirmation),
                ] {
                    ui.label(name);
                    ui.text_edit_singleline(value);
                }
                ui.label("Invalidation");
                ui.text_edit_singleline(&mut self.saved.invalidation);
                ui.label("Exit rule");
                ui.text_edit_singleline(&mut self.saved.exit_rule);
                if self.saved.strategy_rule == StrategyRule::RebBreakout2 {
                    ui.add(
                        egui::DragValue::new(&mut self.saved.reb_setup_max_age)
                            .range(1..=365)
                            .suffix(" REB setup bars"),
                    );
                }
                if ui.button("Save immutable strategy version").clicked() {
                    let name = self.saved.strategy_name.trim().to_owned();
                    if name.is_empty() {
                        self.notice = Some("Name the strategy first.".into());
                    } else {
                        let execution = if self.saved.execution == "Signal close" {
                            ExecutionModel::SignalClose
                        } else {
                            ExecutionModel::NextBarOpen
                        };
                        let created_at_ms = now_ms();
                        self.saved.strategy_versions.push(StrategyVersion {
                            id: format!("strategy-{created_at_ms}"),
                            name,
                            created_at_ms,
                            summary: self.saved.strategy_summary.clone(),
                            context: StageDefinition {
                                signal: self.saved.context_signal.clone(),
                                trigger: self.saved.context_trigger.clone(),
                                confirmation: self.saved.context_confirmation.clone(),
                            },
                            setup: StageDefinition {
                                signal: self.saved.setup_signal.clone(),
                                trigger: self.saved.setup_trigger.clone(),
                                confirmation: self.saved.setup_confirmation.clone(),
                            },
                            entry: StageDefinition {
                                signal: self.saved.entry_signal.clone(),
                                trigger: self.saved.entry_trigger.clone(),
                                confirmation: self.saved.entry_confirmation.clone(),
                            },
                            invalidation: self.saved.invalidation.clone(),
                            exit_rule: self.saved.exit_rule.clone(),
                            stop_loss_pct: self.saved.stop_loss_pct,
                            target_pct: self.saved.target_pct,
                            max_holding_bars: self.saved.max_holding_bars,
                            reb_setup_max_age: self.saved.reb_setup_max_age,
                            commission_pct: self.saved.commission_pct,
                            slippage_pct: self.saved.slippage_pct,
                            execution,
                            rule: self.saved.strategy_rule,
                        });
                        self.notice = Some("Saved immutable strategy version locally.".into());
                    }
                }
                for version in &self.saved.strategy_versions {
                    ui.label(format!("{} · {}", version.name, version.id));
                }
            }
            Section::HistoricalTest => {
                ui.horizontal(|ui| {
                    ui.label("Start (YYYY-MM-DD)");
                    ui.text_edit_singleline(&mut self.saved.start);
                    ui.label("End (YYYY-MM-DD)");
                    ui.text_edit_singleline(&mut self.saved.end);
                });
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.saved.stop_loss_pct).suffix("% stop"));
                    ui.add(egui::DragValue::new(&mut self.saved.target_pct).suffix("% target"));
                    ui.add(
                        egui::DragValue::new(&mut self.saved.max_holding_bars).suffix(" bars max"),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.saved.commission_pct).suffix("% commission"),
                    );
                    ui.add(egui::DragValue::new(&mut self.saved.slippage_pct).suffix("% slippage"));
                });
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.saved.initial_capital).prefix("Capital "));
                    ui.add(egui::DragValue::new(&mut self.saved.position_size_pct).suffix("% per position"));
                    ui.add(egui::DragValue::new(&mut self.saved.max_concurrent_positions).suffix(" max positions"));
                });
                egui::ComboBox::from_id_salt("research-execution")
                    .selected_text(&self.saved.execution)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.saved.execution,
                            "Signal close".into(),
                            "Signal close",
                        );
                        ui.selectable_value(
                            &mut self.saved.execution,
                            "Next bar open".into(),
                            "Next bar open",
                        );
                    });
                if ui
                    .add_enabled(
                        self.run.is_none(),
                        egui::Button::new("Run Local NSE historical test"),
                    )
                    .clicked()
                {
                    let start = match parse_day(&self.saved.start) {
                        Ok(value) => value,
                        Err(error) => {
                            self.notice = Some(error);
                            return;
                        }
                    };
                    let end = match parse_day(&self.saved.end) {
                        Ok(value) => value,
                        Err(error) => {
                            self.notice = Some(error);
                            return;
                        }
                    };
                    if start.zip(end).is_some_and(|(start, end)| start > end) {
                        self.notice = Some("Start date must not be after end date.".into());
                        return;
                    }
                    let names: Vec<String> = self
                        .saved
                        .universe_set
                        .lines()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                        .collect();
                    let mut sets: Vec<(String, Vec<(String, String)>)> = lock(watchlist)
                        .lists()
                        .iter()
                        .filter(|list| names.iter().any(|name| name == &list.name))
                        .map(|list| {
                            (
                                list.name.clone(),
                                list.instruments()
                                    .filter(|item| item.instrument.source == DataSource::Local)
                                    .map(|item| ("Local".into(), item.instrument.api_symbol()))
                                    .collect(),
                            )
                        })
                        .collect();
                    sets.extend(
                        self.saved
                            .screener_snapshots
                            .iter()
                            .filter(|snapshot| {
                                names
                                    .iter()
                                    .any(|name| name == &format!("Snapshot: {}", snapshot.name))
                            })
                            .map(|snapshot| {
                                (
                                    format!("Snapshot: {}", snapshot.name),
                                    snapshot
                                        .universe
                                        .members
                                        .iter()
                                        .map(|member| {
                                            (member.source.clone(), member.symbol.clone())
                                        })
                                        .collect(),
                                )
                            }),
                    );
                    let members = merge_universes(sets);
                    if members.is_empty() {
                        self.notice =
                            Some("Select a Local NSE Watchlist in Universe first.".into());
                    } else {
                        let execution = if self.saved.execution == "Signal close" {
                            ExecutionModel::SignalClose
                        } else {
                            ExecutionModel::NextBarOpen
                        };
                        let config = HistoricalConfig {
                            execution,
                            stop_loss_pct: self.saved.stop_loss_pct,
                            target_pct: self.saved.target_pct,
                            max_holding_bars: self.saved.max_holding_bars,
                            commission_pct: self.saved.commission_pct,
                            slippage_pct: self.saved.slippage_pct,
                        };
                        let portfolio_config = PortfolioConfig {
                            initial_capital: self.saved.initial_capital,
                            position_size_pct: self.saved.position_size_pct,
                            max_concurrent_positions: self.saved.max_concurrent_positions,
                        };
                        let strategy_version_id = self
                            .saved
                            .strategy_versions
                            .last()
                            .map(|version| version.id.clone())
                            .unwrap_or_else(|| "unsaved-builder".into());
                        let rule = self
                            .saved
                            .strategy_versions
                            .last()
                            .map(|version| version.rule)
                            .unwrap_or(self.saved.strategy_rule);
                        let reb_setup_max_age = self
                            .saved
                            .strategy_versions
                            .last()
                            .map(|version| version.reb_setup_max_age)
                            .unwrap_or(self.saved.reb_setup_max_age);
                        let universe_as_of_ms = end.unwrap_or_else(now_ms);
                        self.report = None;
                        self.run = Some(work_queue::RESEARCH.start(Some(ui.ctx()), move || {
                            run_local(
                                members,
                                start,
                                end,
                                config,
                                portfolio_config,
                                rule,
                                reb_setup_max_age,
                                strategy_version_id,
                                universe_as_of_ms,
                            )
                        }));
                    }
                }
                if self.run.is_some() {
                    ui.spinner();
                    ui.label("Running historical test...");
                }
            }
            Section::Reports => {
                if let Some(report) = &self.report {
                    let total = report.trades.len();
                    let win_rate = if total == 0 {
                        0.0
                    } else {
                        report.wins() as f64 / total as f64 * 100.0
                    };
                    ui.label(format!(
                        "{} symbols scanned · {} skipped · {} trades",
                        report.scanned, report.skipped, total
                    ));
                    ui.label(format!("Strategy version: {}", report.strategy_version_id));
                    ui.label(format!(
                        "Universe: {} unique symbols · Date bounds: {:?} to {:?}",
                        report.universe_size, report.start_ms, report.end_ms
                    ));
                    ui.label(format!(
                        "Frozen membership: {} symbols as of {}",
                        report.universe_members.len(),
                        report.universe_as_of_ms
                    ));
                    if let Some(config) = report.config {
                        ui.label(format!("Execution: {:?} · Stop: {:.2}% · Target: {:.2}% · Max holding: {} bars · Cost: {:.3}% + {:.3}%", config.execution, config.stop_loss_pct, config.target_pct, config.max_holding_bars, config.commission_pct, config.slippage_pct));
                    }
                    ui.label(format!(
                        "Net return (one unit per trade): {:+.2}% · Win rate: {:.1}%",
                        report.net_return(),
                        win_rate
                    ));
                    if let Some(portfolio) = &report.portfolio {
                        let final_equity = portfolio.equity.last().map_or(0.0, |(_, value)| *value);
                        ui.label(format!(
                            "Portfolio final equity {final_equity:.2}; accepted {}; capacity rejected {}; max open {}",
                            portfolio.accepted_trades,
                            portfolio.rejected_for_capacity,
                            portfolio.max_open_positions,
                        ));
                    }
                    let (average_win, average_loss) = report.average_win_loss();
                    ui.label(format!("Average win: {average_win:+.2}% · Average loss: {average_loss:+.2}% · One-unit drawdown: {:.2}%", report.max_drawdown()));
                    if report.portfolio.is_some() {
                        ui.label(format!("Portfolio realised-equity drawdown: {:.2}", report.portfolio_max_drawdown()));
                    }
                    ui.label(format!(
                        "Same-bar stop/target ambiguity: {} (conservative stop-first fill)",
                        report.same_bar_ambiguities()
                    ));
                    ui.label(format!(
                        "Target: {} · Stop: {} · Timed out: {} · Open at end: {}",
                        report.exits(crate::model::research::ExitReason::Target),
                        report.exits(crate::model::research::ExitReason::Stop),
                        report.exits(crate::model::research::ExitReason::Time),
                        report.exits(crate::model::research::ExitReason::EndOfData)
                    ));
                    if !report.signals.is_empty() {
                        let mut context = 0;
                        let mut setup = 0;
                        let mut entry = 0;
                        let mut invalidated = 0;
                        let mut expired = 0;
                        for signal in &report.signals {
                            match signal.event.kind {
                                crate::model::research::RuleEventKind::ContextConfirmed => context += 1,
                                crate::model::research::RuleEventKind::SetupConfirmed => setup += 1,
                                crate::model::research::RuleEventKind::EntryConfirmed => entry += 1,
                                crate::model::research::RuleEventKind::Invalidated => invalidated += 1,
                                crate::model::research::RuleEventKind::Expired => expired += 1,
                            }
                        }
                        ui.label(format!(
                            "REB lifecycle: Context {context} · Setup {setup} · Entry {entry} · Invalidated {invalidated} · Expired {expired}"
                        ));
                    }
                    if report.by_universe().len() > 1 {
                        ui.separator();
                        ui.strong("Per source universe");
                        for (label, (trades, net_return)) in report.by_universe() {
                            ui.label(format!("{label}: {trades} trades · {net_return:+.2}%"));
                        }
                        for (label, ledger) in report.universe_ledgers() {
                            let final_equity = ledger.equity.last().map_or(0.0, |(_, value)| *value);
                            ui.label(format!("{label}: portfolio final equity {final_equity:.2} · {} accepted · {} capacity rejected", ledger.accepted_trades, ledger.rejected_for_capacity));
                        }
                    }
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for row in &report.trades {
                            ui.label(format!(
                                "{} · {:.2}% · {:?} · {}",
                                row.symbol,
                                row.trade.net_return_pct,
                                row.trade.reason,
                                row.universe_labels.join(", ")
                            ));
                        }
                        if !report.signals.is_empty() {
                            ui.separator();
                            ui.strong("Candidate lifecycle audit");
                            for signal in &report.signals {
                                ui.label(format!(
                                    "{} · {} · {:?} · {} · {}",
                                    signal.candidate_key,
                                    signal.symbol,
                                    signal.event.kind,
                                    signal.event.bar_time,
                                    signal.event.reason
                                ));
                            }
                        }
                        if !report.diagnostics.is_empty() {
                            ui.separator();
                            ui.strong("Diagnostics");
                            for diagnostic in &report.diagnostics {
                                ui.label(format!("{} · {}", diagnostic.symbol, diagnostic.reason));
                            }
                        }
                    });
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        for view in ReportView::ALL {
                            ui.selectable_value(&mut self.report_view, view, view.label());
                        }
                    });
                    egui::ScrollArea::vertical().show(ui, |ui| match self.report_view {
                        ReportView::Summary => {
                            ui.label("Summary is shown above, including combined and per-universe totals.");
                        }
                        ReportView::EquityCurve => match &report.portfolio {
                            Some(portfolio) => {
                                ui.label("Chronological realised equity ledger. Cash is released before entries at the same timestamp.");
                                let low = portfolio.equity.iter().map(|(_, value)| *value).fold(f64::INFINITY, f64::min);
                                let high = portfolio.equity.iter().map(|(_, value)| *value).fold(f64::NEG_INFINITY, f64::max);
                                let span = (high - low).max(1.0);
                                for (time, equity) in &portfolio.equity {
                                    let ratio = ((*equity - low) / span) as f32;
                                    ui.horizontal(|ui| {
                                        ui.label(format!("{time} · {equity:.2}"));
                                        ui.add(egui::ProgressBar::new(ratio).desired_width(180.0).show_percentage());
                                    });
                                }
                            }
                            None => {
                                ui.label("This legacy report has no portfolio ledger.");
                            }
                        },
                        ReportView::Trades => for row in &report.trades {
                            ui.label(format!("{} · {} · entry {} @ {:.2} · exit {} @ {:.2} · gross {:+.2}% · net {:+.2}% · MFE {:+.2}% · MAE {:+.2}% · {} bars · cost {:.3}% + {:.3}% · {:?}", row.symbol, row.candidate_key, row.entry_time, row.trade.entry, row.exit_time, row.trade.exit, row.trade.gross_return_pct, row.trade.net_return_pct, row.trade.mfe_pct, row.trade.mae_pct, row.trade.holding_bars, row.trade.commission_cost_pct, row.trade.slippage_cost_pct, row.trade.reason));
                        },
                        ReportView::Signals => for signal in &report.signals {
                            ui.label(format!("{} · {:?} · {} · {}", signal.symbol, signal.event.kind, signal.event.bar_time, signal.event.reason));
                        },
                        ReportView::Symbols => for member in &report.universe_members {
                            let diagnostic = report.diagnostics.iter().find(|item| item.symbol == member.symbol);
                            ui.label(format!("{}:{} · {} · {}", member.source, member.symbol, member.universe_labels.join(", "), diagnostic.map_or("processed", |item| item.reason.as_str())));
                        },
                        ReportView::Parameters => {
                            ui.label(format!("Strategy version: {}", report.strategy_version_id));
                            ui.label(format!("Universe: {} unique · {} frozen members as of {}", report.universe_size, report.universe_members.len(), report.universe_as_of_ms));
                            ui.label(format!("Date bounds: {:?} to {:?}", report.start_ms, report.end_ms));
                            if let Some(config) = report.config {
                                ui.label(format!("Execution {:?} · Stop {:.2}% · Target {:.2}% · Holding {} · Commission {:.3}% · Slippage {:.3}%", config.execution, config.stop_loss_pct, config.target_pct, config.max_holding_bars, config.commission_pct, config.slippage_pct));
                            }
                            if let Some(config) = report.portfolio_config {
                                ui.label(format!("Portfolio: initial capital {:.2} · {:.2}% per position · maximum {} concurrent positions", config.initial_capital, config.position_size_pct, config.max_concurrent_positions));
                            }
                        }
                        ReportView::Diagnostics => for diagnostic in &report.diagnostics {
                            ui.label(format!("{} · {}", diagnostic.symbol, diagnostic.reason));
                        },
                    });
                } else {
                    ui.label("No completed Research Runner runs yet.");
                }
            }
            Section::Campaigns => {
                let selected_account = lock(paper).snapshot().selected_account_id;
                ui.label("Forward-only paper campaigns freeze their Universe Set at creation.");
                match selected_account {
                    Some(account_id) => {
                        ui.label(format!("Paper account: {account_id}"));
                        if ui.button("Create frozen paper campaign").clicked() {
                            let names: Vec<String> = self
                                .saved
                                .universe_set
                                .lines()
                                .map(str::trim)
                                .filter(|name| !name.is_empty())
                                .map(str::to_owned)
                                .collect();
                            let mut sets: Vec<(String, Vec<(String, String)>)> = lock(watchlist)
                                .lists()
                                .iter()
                                .filter(|list| names.iter().any(|name| name == &list.name))
                                .map(|list| {
                                    (
                                        list.name.clone(),
                                        list.instruments()
                                            .filter(|item| {
                                                item.instrument.source == DataSource::Local
                                            })
                                            .map(|item| {
                                                ("Local".into(), item.instrument.api_symbol())
                                            })
                                            .collect(),
                                    )
                                })
                                .collect();
                            sets.extend(
                                self.saved
                                    .screener_snapshots
                                    .iter()
                                    .filter(|snapshot| {
                                        names.iter().any(|name| {
                                            name == &format!("Snapshot: {}", snapshot.name)
                                        })
                                    })
                                    .map(|snapshot| {
                                        (
                                            format!("Snapshot: {}", snapshot.name),
                                            snapshot
                                                .universe
                                                .members
                                                .iter()
                                                .map(|member| {
                                                    (member.source.clone(), member.symbol.clone())
                                                })
                                                .collect(),
                                        )
                                    }),
                            );
                            let as_of_ms = now_ms();
                            let universe = FrozenUniverse::from_sets(as_of_ms, sets);
                            if universe.members.is_empty() {
                                self.notice =
                                    Some("Select a Local NSE Watchlist in Universe first.".into());
                            } else {
                                let (strategy_version, stop_loss_pct, target_pct, rule, reb_setup_max_age) = self
                                    .saved
                                    .strategy_versions
                                    .last()
                                    .map(|version| {
                                        (
                                            version.id.clone(),
                                            version.stop_loss_pct,
                                            version.target_pct,
                                            version.rule,
                                            version.reb_setup_max_age,
                                        )
                                    })
                                    .unwrap_or_else(|| {
                                        (
                                            "unsaved-strategy".into(),
                                            self.saved.stop_loss_pct,
                                            self.saved.target_pct,
                                            self.saved.strategy_rule,
                                            self.saved.reb_setup_max_age,
                                        )
                                    });
                                self.saved.campaigns.push(PaperCampaign {
                                    id: format!("campaign-{as_of_ms}"),
                                    strategy_version,
                                    account_id,
                                    universe,
                                    activated_at_ms: as_of_ms,
                                    status: CampaignStatus::Active,
                                    submitted_order_ids: Vec::new(),
                                    evaluated_signal_keys: Vec::new(),
                                    stop_loss_pct,
                                    target_pct,
                                    rule,
                                    reb_setup_max_age,
                                });
                                self.notice =
                                    Some("Frozen paper campaign created and will be saved.".into());
                            }
                        }
                    }
                    None => {
                        ui.label(
                            "Create or select a Paper Trading account before starting a campaign.",
                        );
                    }
                }
                for index in 0..self.saved.campaigns.len() {
                    let (id, strategy_version, status, members, account_id) = {
                        let campaign = &self.saved.campaigns[index];
                        (
                            campaign.id.clone(),
                            campaign.strategy_version.clone(),
                            campaign.status,
                            campaign.universe.members.len(),
                            campaign.account_id,
                        )
                    };
                    ui.label(format!(
                        "{} · {:?} · {} members · account {}",
                        strategy_version, status, members, account_id
                    ));
                    if ui.button(format!("Evaluate campaign now: {id}")).clicked() {
                        let campaign = &mut self.saved.campaigns[index];
                        match evaluate_campaign(campaign, &mut lock(paper)) {
                            Ok(submitted) => {
                                self.notice =
                                    Some(format!("Submitted {submitted} forward paper orders."))
                            }
                            Err(error) => {
                                self.notice = Some(format!("Campaign evaluation failed: {error}"))
                            }
                        }
                    }
                    if status == CampaignStatus::Active
                        && ui.button(format!("Stop campaign: {id}")).clicked()
                    {
                        self.saved.campaigns[index].status = CampaignStatus::Stopped;
                        self.notice =
                            Some("Paper campaign stopped; its frozen history is retained.".into());
                    }
                }
            }
        };
        if ui.button("Save research workspace").clicked() {
            match store
                .lock()
                .map_err(|e| e.to_string())
                .and_then(|s| s.research_set(KEY, &self.saved).map_err(|e| e.to_string()))
            {
                Ok(_) => self.notice = Some("Saved locally.".into()),
                Err(e) => self.notice = Some(e),
            }
        }
        if let Some(n) = &self.notice {
            ui.small(n);
        }
    }
}
