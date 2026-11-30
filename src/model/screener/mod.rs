//! Pure query language and daily-bar metrics for the Local NSE screener.

use crate::model::Kline;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Query {
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Comparison {
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    Equal,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Open,
    High,
    Low,
    Close,
    Volume,
    Return(usize),
    Sma(usize),
    Ema(usize),
    Rsi(usize),
    /// Simple moving average of True Range, divided by the latest close and expressed in percent.
    AtrPct(usize),
    /// ATR percent over calendar-week candles built from the daily local series.
    WeeklyAtrPct(usize),
    /// Rolling highest / lowest of a permitted OHLC source.
    Highest(PriceSource, usize),
    Lowest(PriceSource, usize),
    /// Latest close's 0-100 position inside its rolling high/low range.
    RangePositionPct(usize),
    /// Sum of close × volume over the most recent N daily bars.
    Turnover(usize),
    /// Mean daily close × volume over the most recent N daily bars.
    AvgTurnover(usize),
    /// Calendar month turnover, where 0 is the month containing the latest daily bar.
    MonthTurnover(usize),
    /// Mean calendar-week turnover across the most recent N weeks, including the latest bar's week.
    AvgWeekTurnover(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PriceSource {
    Open,
    High,
    Low,
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Number(f64),
    Field(Field),
    /// A field multiplied by a numeric constant, e.g. `highest(high,100) * 0.88`.
    Scaled(Field, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clause {
    pub left: Field,
    pub comparison: Comparison,
    pub right: Operand,
}

/// `any_of` is OR; every inner group is AND. AND binds tighter than OR.
#[derive(Clone, Debug, PartialEq)]
pub struct Expression {
    pub any_of: Vec<Vec<Clause>>,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum QueryError {
    #[error("query is empty")]
    Empty,
    #[error("invalid condition `{0}`")]
    Invalid(String),
    #[error("unsupported field `{0}`")]
    Field(String),
    #[error("period must be a positive whole number")]
    Period,
    #[error("right side must be a field or number")]
    Value,
}

/// Parses case-insensitive `AND` / `OR` conditions with nested `()` or `[]` groups.
/// `[]` is intentionally equivalent to `()` so queries remain readable in the Screener-style UI.
pub fn parse(query: &str) -> Result<Expression, QueryError> {
    let text = query.trim();
    if text.is_empty() {
        return Err(QueryError::Empty);
    }
    let any_of = parse_dnf(text)?;
    if any_of.iter().any(Vec::is_empty) {
        return Err(QueryError::Invalid(text.to_owned()));
    }
    Ok(Expression { any_of })
}

fn parse_dnf(text: &str) -> Result<Vec<Vec<Clause>>, QueryError> {
    let text = trim_group(text.trim())?;
    let or_parts = split_keyword_depth(text, "OR")?;
    if or_parts.len() > 1 {
        return or_parts.into_iter().try_fold(Vec::new(), |mut all, part| {
            all.extend(parse_dnf(part)?);
            Ok(all)
        });
    }
    let and_parts = split_keyword_depth(text, "AND")?;
    if and_parts.len() > 1 {
        let mut combined = vec![Vec::new()];
        for part in and_parts {
            let right = parse_dnf(part)?;
            combined = combined
                .into_iter()
                .flat_map(|left| {
                    right.iter().map(move |group| {
                        let mut next = left.clone();
                        next.extend(group.clone());
                        next
                    })
                })
                .collect();
        }
        return Ok(combined);
    }
    Ok(vec![vec![parse_clause(text)?]])
}

fn trim_group(mut text: &str) -> Result<&str, QueryError> {
    loop {
        let bytes = text.as_bytes();
        if bytes.len() < 2 || !matches!(bytes[0], b'(' | b'[') {
            return Ok(text);
        }
        let close = if bytes[0] == b'(' { b')' } else { b']' };
        let mut depth = 0i32;
        let mut closes_at_end = false;
        for (index, byte) in bytes.iter().enumerate() {
            if *byte == bytes[0] {
                depth += 1;
            }
            if *byte == close {
                depth -= 1;
                if depth == 0 {
                    closes_at_end = index + 1 == bytes.len();
                    break;
                }
            }
        }
        if !closes_at_end {
            return Ok(text);
        }
        text = text[1..text.len() - 1].trim();
        if text.is_empty() {
            return Err(QueryError::Invalid("empty group".into()));
        }
    }
}

fn split_keyword_depth<'a>(text: &'a str, keyword: &str) -> Result<Vec<&'a str>, QueryError> {
    let upper = text.to_ascii_uppercase();
    let needle = format!(" {keyword} ");
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    for (index, byte) in upper.as_bytes().iter().enumerate() {
        match *byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth -= 1;
                if depth < 0 {
                    return Err(QueryError::Invalid(text.into()));
                }
            }
            _ => {}
        }
        if depth == 0 && upper[index..].starts_with(&needle) {
            pieces.push(text[start..index].trim());
            start = index + needle.len();
        }
    }
    if depth != 0 {
        return Err(QueryError::Invalid(text.into()));
    }
    pieces.push(text[start..].trim());
    Ok(pieces)
}

fn split_keyword<'a>(text: &'a str, keyword: &str) -> Vec<&'a str> {
    let needle = format!(" {keyword} ");
    let upper = text.to_ascii_uppercase();
    let mut pieces = Vec::new();
    let mut start = 0;
    while let Some(relative) = upper[start..].find(&needle) {
        let end = start + relative;
        pieces.push(text[start..end].trim());
        start = end + needle.len();
    }
    pieces.push(text[start..].trim());
    pieces
}

fn parse_clause(text: &str) -> Result<Clause, QueryError> {
    let operators = [
        (">=", Comparison::GreaterEqual),
        ("<=", Comparison::LessEqual),
        ("=", Comparison::Equal),
        (">", Comparison::Greater),
        ("<", Comparison::Less),
    ];
    let (left, comparison, right) = operators
        .into_iter()
        .find_map(|(operator, comparison)| {
            text.split_once(operator)
                .map(|(left, right)| (left.trim(), comparison, right.trim()))
        })
        .ok_or_else(|| QueryError::Invalid(text.to_owned()))?;
    if left.is_empty() || right.is_empty() {
        return Err(QueryError::Invalid(text.to_owned()));
    }
    let right = parse_operand(right)?;
    Ok(Clause {
        left: parse_field(left)?,
        comparison,
        right,
    })
}

fn parse_operand(text: &str) -> Result<Operand, QueryError> {
    if let Ok(value) = text.parse::<f64>()
        && value.is_finite()
    {
        return Ok(Operand::Number(value));
    }
    if let Some((field, multiplier)) = text.rsplit_once('*') {
        let multiplier = multiplier
            .trim()
            .parse::<f64>()
            .map_err(|_| QueryError::Value)?;
        if !multiplier.is_finite() {
            return Err(QueryError::Value);
        }
        return Ok(Operand::Scaled(parse_field(field.trim())?, multiplier));
    }
    Ok(Operand::Field(parse_field(text)?))
}

fn parse_field(text: &str) -> Result<Field, QueryError> {
    let lower = text.trim().to_ascii_lowercase();
    match lower.as_str() {
        "open" => Ok(Field::Open),
        "high" => Ok(Field::High),
        "low" => Ok(Field::Low),
        "close" => Ok(Field::Close),
        "volume" => Ok(Field::Volume),
        _ => {
            for (name, make, permits_zero) in [
                ("return", Field::Return as fn(usize) -> Field, false),
                ("change_pct", Field::Return, false),
                ("perf_pct", Field::Return, false),
                ("sma", Field::Sma, false),
                ("ema", Field::Ema, false),
                ("rsi", Field::Rsi, false),
                ("month_turnover", Field::MonthTurnover, true),
                ("avg_week_turnover", Field::AvgWeekTurnover, false),
                ("atr_pct", Field::AtrPct, false),
                ("weekly_atr_pct", Field::WeeklyAtrPct, false),
                ("range_position_pct", Field::RangePositionPct, false),
                ("turnover", Field::Turnover, false),
                ("avg_turnover", Field::AvgTurnover, false),
            ] {
                if let Some(period) = lower
                    .strip_prefix(&format!("{name}("))
                    .and_then(|rest| rest.strip_suffix(')'))
                {
                    let period = period.trim().parse().map_err(|_| QueryError::Period)?;
                    return (permits_zero || period > 0)
                        .then_some(make(period))
                        .ok_or(QueryError::Period);
                }
            }
            for (name, make) in [
                ("highest", Field::Highest as fn(PriceSource, usize) -> Field),
                ("lowest", Field::Lowest as fn(PriceSource, usize) -> Field),
            ] {
                if let Some(arguments) = lower
                    .strip_prefix(&format!("{name}("))
                    .and_then(|rest| rest.strip_suffix(')'))
                {
                    let (source, period) = arguments
                        .split_once(',')
                        .ok_or_else(|| QueryError::Invalid(text.to_owned()))?;
                    let source = match source.trim() {
                        "open" => PriceSource::Open,
                        "high" => PriceSource::High,
                        "low" => PriceSource::Low,
                        "close" => PriceSource::Close,
                        _ => return Err(QueryError::Field(source.trim().to_owned())),
                    };
                    let period = period.trim().parse().map_err(|_| QueryError::Period)?;
                    return (period > 0)
                        .then_some(make(source, period))
                        .ok_or(QueryError::Period);
                }
            }
            Err(QueryError::Field(text.to_owned()))
        }
    }
}

pub fn matches(expression: &Expression, bars: &[Kline]) -> bool {
    expression.any_of.iter().any(|group| {
        group.iter().all(|clause| {
            let Some(left) = value(&clause.left, bars) else {
                return false;
            };
            let right = match &clause.right {
                Operand::Number(value) => Some(*value),
                Operand::Field(field) => value(field, bars),
                Operand::Scaled(field, multiplier) => {
                    value(field, bars).map(|value| value * multiplier)
                }
            };
            right.is_some_and(|right| match clause.comparison {
                Comparison::Greater => left > right,
                Comparison::GreaterEqual => left >= right,
                Comparison::Less => left < right,
                Comparison::LessEqual => left <= right,
                Comparison::Equal => (left - right).abs() < 1e-9,
            })
        })
    })
}

/// Minimum history needed to evaluate all fields, so scans do not always read 260 bars.
pub fn required_bars(expression: &Expression) -> usize {
    expression
        .any_of
        .iter()
        .flatten()
        .flat_map(|clause| {
            std::iter::once(&clause.left).chain(match &clause.right {
                Operand::Field(field) => Some(field),
                Operand::Scaled(field, _) => Some(field),
                Operand::Number(_) => None,
            })
        })
        .map(field_bars)
        .max()
        .unwrap_or(1)
}
fn field_bars(field: &Field) -> usize {
    match field {
        Field::Return(n) | Field::Rsi(n) | Field::AtrPct(n) => n + 1,
        Field::Sma(n)
        | Field::Ema(n)
        | Field::Highest(_, n)
        | Field::Lowest(_, n)
        | Field::RangePositionPct(n)
        | Field::Turnover(n)
        | Field::AvgTurnover(n) => *n,
        Field::WeeklyAtrPct(n) => n * 7 + 10,
        Field::MonthTurnover(n) => (n + 1) * 31 + 10,
        Field::AvgWeekTurnover(n) => n * 7 + 10,
        _ => 1,
    }
}

pub fn value(field: &Field, bars: &[Kline]) -> Option<f64> {
    let last = bars.last()?;
    match *field {
        Field::Open => Some(last.open),
        Field::High => Some(last.high),
        Field::Low => Some(last.low),
        Field::Close => Some(last.close),
        Field::Volume => Some(last.volume),
        Field::Return(period) => bars
            .get(bars.len().checked_sub(period + 1)?)
            .filter(|bar| bar.close != 0.0)
            .map(|bar| (last.close / bar.close - 1.0) * 100.0),
        Field::Sma(period) => average(bars, period),
        Field::Ema(period) => ema(bars, period),
        Field::Rsi(period) => rsi_wilder(bars, period),
        Field::AtrPct(period) => atr_pct(bars, period),
        Field::WeeklyAtrPct(period) => weekly_atr_pct(bars, period),
        Field::Highest(source, period) => rolling_extreme(bars, source, period, true),
        Field::Lowest(source, period) => rolling_extreme(bars, source, period, false),
        Field::RangePositionPct(period) => range_position_pct(bars, period),
        Field::Turnover(period) => turnover_sum(bars, period),
        Field::AvgTurnover(period) => turnover_sum(bars, period).map(|sum| sum / period as f64),
        Field::MonthTurnover(age) => month_turnover(bars, age),
        Field::AvgWeekTurnover(weeks) => avg_week_turnover(bars, weeks),
    }
}

fn source_value(bar: &Kline, source: PriceSource) -> f64 {
    match source {
        PriceSource::Open => bar.open,
        PriceSource::High => bar.high,
        PriceSource::Low => bar.low,
        PriceSource::Close => bar.close,
    }
}

fn rolling_extreme(bars: &[Kline], source: PriceSource, period: usize, high: bool) -> Option<f64> {
    let slice = bars.get(bars.len().checked_sub(period)?..)?;
    Some(slice.iter().map(|bar| source_value(bar, source)).fold(
        if high {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        },
        |current, value| {
            if high {
                current.max(value)
            } else {
                current.min(value)
            }
        },
    ))
}

fn atr_pct(bars: &[Kline], period: usize) -> Option<f64> {
    let start = bars.len().checked_sub(period + 1)?;
    let tr = bars[start..]
        .windows(2)
        .map(|pair| {
            let previous = pair[0].close;
            let current = &pair[1];
            (current.high - current.low)
                .max((current.high - previous).abs())
                .max((current.low - previous).abs())
        })
        .sum::<f64>()
        / period as f64;
    (bars.last()?.close != 0.0).then_some(tr / bars.last()?.close * 100.0)
}

fn week_key(ms: i64) -> i64 {
    let day = ms.div_euclid(86_400_000);
    (day - (day + 3).rem_euclid(7)) / 7
}

fn weekly_bars(bars: &[Kline]) -> Vec<Kline> {
    let mut weeks: Vec<Kline> = Vec::new();
    for bar in bars {
        if weeks
            .last()
            .is_none_or(|week| week_key(week.close_time) != week_key(bar.close_time))
        {
            weeks.push(bar.clone());
        } else if let Some(week) = weeks.last_mut() {
            week.high = week.high.max(bar.high);
            week.low = week.low.min(bar.low);
            week.close = bar.close;
            week.close_time = bar.close_time;
            week.volume += bar.volume;
        }
    }
    weeks
}

fn weekly_atr_pct(bars: &[Kline], period: usize) -> Option<f64> {
    atr_pct(&weekly_bars(bars), period)
}

fn range_position_pct(bars: &[Kline], period: usize) -> Option<f64> {
    let high = rolling_extreme(bars, PriceSource::High, period, true)?;
    let low = rolling_extreme(bars, PriceSource::Low, period, false)?;
    let span = high - low;
    (span > 0.0).then_some((bars.last()?.close - low) / span * 100.0)
}

fn turnover_sum(bars: &[Kline], period: usize) -> Option<f64> {
    let slice = bars.get(bars.len().checked_sub(period)?..)?;
    Some(slice.iter().map(turnover).sum())
}
fn average(bars: &[Kline], period: usize) -> Option<f64> {
    let slice = bars.get(bars.len().checked_sub(period)?..)?;
    Some(slice.iter().map(|bar| bar.close).sum::<f64>() / period as f64)
}
fn ema(bars: &[Kline], period: usize) -> Option<f64> {
    let first = bars.get(bars.len().checked_sub(period)?)?;
    let alpha = 2.0 / (period as f64 + 1.0);
    Some(
        bars[bars.len() - period + 1..]
            .iter()
            .fold(first.close, |current, bar| {
                alpha * bar.close + (1.0 - alpha) * current
            }),
    )
}
fn rsi_wilder(bars: &[Kline], period: usize) -> Option<f64> {
    let pairs: Vec<_> = bars.windows(2).collect();
    if pairs.len() < period {
        return None;
    }
    let (gain, loss) =
        pairs[pairs.len() - period..]
            .iter()
            .fold((0.0, 0.0), |(gain, loss), pair| {
                let change = pair[1].close - pair[0].close;
                (gain + change.max(0.0), loss + (-change).max(0.0))
            });
    if loss == 0.0 {
        Some(100.0)
    } else {
        let rs = gain / loss;
        Some(100.0 - 100.0 / (1.0 + rs))
    }
}

fn turnover(bar: &Kline) -> f64 {
    bar.close * bar.volume
}

/// Gregorian calendar year/month from UTC epoch milliseconds. Daily local CSV bars are midnight
/// UTC, so this deliberately does not depend on the device timezone.
fn year_month(ms: i64) -> (i32, u32) {
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += if month <= 2 { 1 } else { 0 };
    (year as i32, month as u32)
}

fn month_turnover(bars: &[Kline], age: usize) -> Option<f64> {
    let (latest_year, latest_month) = year_month(bars.last()?.close_time);
    let target = latest_year as i64 * 12 + latest_month as i64 - 1 - age as i64;
    let total: f64 = bars
        .iter()
        .filter(|bar| {
            let (year, month) = year_month(bar.close_time);
            year as i64 * 12 + month as i64 - 1 == target
        })
        .map(turnover)
        .sum();
    (total > 0.0).then_some(total)
}

fn avg_week_turnover(bars: &[Kline], weeks: usize) -> Option<f64> {
    if weeks == 0 {
        return None;
    }
    let latest_day = bars.last()?.close_time.div_euclid(86_400_000);
    // 1970-01-01 was Thursday; this maps every day to the Monday of its ISO-style week.
    let latest_week = (latest_day - (latest_day + 3).rem_euclid(7)) / 7;
    let start = latest_week - weeks as i64 + 1;
    let mut totals = vec![0.0; weeks];
    for bar in bars {
        let day = bar.close_time.div_euclid(86_400_000);
        let week = (day - (day + 3).rem_euclid(7)) / 7;
        if (start..=latest_week).contains(&week) {
            totals[(week - start) as usize] += turnover(bar);
        }
    }
    totals
        .iter()
        .all(|value| *value > 0.0)
        .then(|| totals.iter().sum::<f64>() / weeks as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bar(close: f64) -> Kline {
        Kline {
            open_time: 0,
            close_time: 0,
            open: close,
            high: close,
            low: close,
            close,
            volume: 100.0,
        }
    }
    #[test]
    fn price_can_compare_to_ema() {
        let expression = parse("close > ema(3) AND rsi(2) >= 50").unwrap();
        assert_eq!(required_bars(&expression), 3);
        assert!(matches(&expression, &[bar(1.0), bar(2.0), bar(3.0)]));
    }
    #[test]
    fn operators_are_case_insensitive_and_or_grouped() {
        let expression = parse("return(1) > 20 or close = 2 AND volume > 1").unwrap();
        assert!(matches(&expression, &[bar(1.0), bar(2.0)]));
    }
    #[test]
    fn square_bracket_groups_preserve_boolean_precedence() {
        let expression = parse("[ close = 2 OR close = 99 ] AND [ volume > 1 ]").unwrap();
        assert!(matches(&expression, &[bar(1.0), bar(2.0)]));
    }
    #[test]
    fn rejects_empty_period() {
        assert_eq!(parse("close > ema(0)").unwrap_err(), QueryError::Period);
    }

    #[test]
    fn current_calendar_month_turnover_accepts_zero_age() {
        assert_eq!(parse("month_turnover(0) > 0").unwrap().any_of.len(), 1);
        assert_eq!(
            parse("avg_turnover(0) > 0").unwrap_err(),
            QueryError::Period
        );
    }

    #[test]
    fn parses_and_evaluates_elasticity_range_and_turnover_metrics() {
        let bars = vec![
            Kline {
                open_time: 0,
                close_time: 0,
                open: 10.0,
                high: 11.0,
                low: 9.0,
                close: 10.0,
                volume: 100.0,
            },
            Kline {
                open_time: 86_400_000,
                close_time: 86_400_000,
                open: 10.0,
                high: 13.0,
                low: 10.0,
                close: 12.0,
                volume: 200.0,
            },
            Kline {
                open_time: 172_800_000,
                close_time: 172_800_000,
                open: 12.0,
                high: 14.0,
                low: 11.0,
                close: 13.0,
                volume: 300.0,
            },
        ];
        let expression = parse("atr_pct(2) > 10 AND highest(high, 3) = 14 AND lowest(low, 3) = 9 AND range_position_pct(3) > 70 AND avg_turnover(2) = 3150 AND change_pct(2) = 30").unwrap();
        assert!(matches(&expression, &bars));
        assert_eq!(value(&Field::Turnover(2), &bars), Some(6300.0));
        assert_eq!(value(&Field::AvgTurnover(2), &bars), Some(3150.0));
    }

    #[test]
    fn weekly_atr_needs_completed_weekly_history() {
        let bars: Vec<Kline> = (0..15)
            .map(|day| Kline {
                open_time: day * 86_400_000,
                close_time: day * 86_400_000,
                open: 10.0 + day as f64,
                high: 12.0 + day as f64,
                low: 9.0 + day as f64,
                close: 11.0 + day as f64,
                volume: 100.0,
            })
            .collect();
        assert!(value(&Field::WeeklyAtrPct(1), &bars).is_some());
    }
}
