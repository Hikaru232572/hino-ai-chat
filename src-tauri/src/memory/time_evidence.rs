//! Field-level time normalization. Semantics belong to the extractor; this
//! module verifies source bindings and date values, never classifies sentences.
//! Content, epistemic and actions are never rewritten during normalization.
use super::*;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, TimeZone};

#[derive(Default)]
pub(super) struct Adjustments {
    pub cleared: usize,
    pub normalized: usize,
}

enum Evidence {
    Day(NaiveDate, FixedOffset),
    Instant(DateTime<FixedOffset>),
}

fn parse(expression: &str, recorded: &str) -> Option<Evidence> {
    if let Ok(at) = DateTime::parse_from_rfc3339(expression) {
        return Some(Evidence::Instant(at));
    }
    let recorded = DateTime::parse_from_rfc3339(recorded).ok()?;
    for format in ["%Y-%m-%d", "%Y年%m月%d日"] {
        if let Ok(day) = NaiveDate::parse_from_str(expression, format) {
            return Some(Evidence::Day(day, *recorded.offset()));
        }
    }
    // A small calendar resolver, not a sentence grammar. The model supplies the
    // complete expression and its field association. Other expressions stay text.
    let delta = match expression {
        "今天" => 0,
        "昨天" => -1,
        "明天" => 1,
        "前天" => -2,
        "后天" => 2,
        _ => return None,
    };
    let calendar = recorded.with_timezone(&chrono::Local).fixed_offset();
    Some(Evidence::Day(
        calendar
            .date_naive()
            .checked_add_signed(Duration::days(delta))?,
        *calendar.offset(),
    ))
}

fn bound_value(input: &ExecutionInput, c: &MemoryChange, field: TimeField) -> Option<Evidence> {
    let binding = c.time_evidence.get(&field)?;
    let quote = c.evidence_quote.as_deref()?;
    if binding.expression.trim().is_empty() || !quote.contains(&binding.expression) {
        return None;
    }
    if !c.draft.sources.iter().any(|s| {
        let SourceInput::Message {
            message_id,
            support,
        } = s;
        *message_id == binding.message_id && *support != SupportKind::Context
    }) {
        return None;
    }
    let source = input.messages.iter().find(|m| {
        m.source.id == binding.message_id && m.source.role == "user" && m.content.contains(quote)
    })?;
    parse(&binding.expression, &source.source.recorded_at)
}

pub(super) fn normalize(input: &ExecutionInput, c: &mut MemoryChange) -> Adjustments {
    let original = [
        c.draft.occurred_start.clone(),
        c.draft.occurred_end.clone(),
        c.draft.valid_from.clone(),
        c.draft.valid_to.clone(),
    ];
    let fields = [
        TimeField::OccurredStart,
        TimeField::OccurredEnd,
        TimeField::ValidFrom,
        TimeField::ValidTo,
    ];
    let mut values: [Option<String>; 4] = Default::default();
    let mut evidence: [Option<Evidence>; 4] = Default::default();
    for (i, field) in fields.into_iter().enumerate() {
        let Some(value) = original[i]
            .as_deref()
            .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        else {
            continue;
        };
        let Some(bound) = bound_value(input, c, field) else {
            continue;
        };
        values[i] = match &bound {
            Evidence::Day(day, offset) if value.date_naive() == *day => offset
                .from_local_datetime(&day.and_hms_opt(0, 0, 0).expect("valid midnight"))
                .single()
                .map(|v| v.to_rfc3339()),
            Evidence::Instant(at) if value == *at => Some(at.to_rfc3339()),
            _ => None,
        };
        if values[i].is_some() {
            evidence[i] = Some(bound);
        }
    }
    // Do not store contradictory normalized intervals or invent which endpoint
    // was intended. The complete textual relation remains unchanged.
    for (start, end) in [(0, 1), (2, 3)] {
        if let (Some(a), Some(b)) = (&values[start], &values[end]) {
            if DateTime::parse_from_rfc3339(a).ok() > DateTime::parse_from_rfc3339(b).ok() {
                values[start] = None;
                values[end] = None;
                evidence[start] = None;
                evidence[end] = None;
            }
        }
    }
    let adjustments = Adjustments {
        cleared: original
            .iter()
            .zip(&values)
            .filter(|(a, b)| a.is_some() && b.is_none())
            .count(),
        normalized: original
            .iter()
            .zip(&values)
            .filter(|(a, b)| b.is_some() && a != b)
            .count(),
    };
    let retained: Vec<_> = evidence.iter().flatten().collect();
    let precision = if retained.is_empty() {
        "unknown"
    } else if retained.iter().any(|v| matches!(v, Evidence::Day(..))) {
        "day"
    } else {
        "instant"
    };
    let zone = if precision == "instant" {
        let offsets: Vec<_> = retained
            .iter()
            .filter_map(|v| match v {
                Evidence::Instant(at) => Some(at.offset().to_string()),
                _ => None,
            })
            .collect();
        offsets
            .first()
            .filter(|first| offsets.iter().all(|z| z == *first))
            .cloned()
    } else {
        None
    };
    let [start, end, from, to] = values;
    let d = &mut c.draft;
    d.occurred_start = start;
    d.occurred_end = end;
    d.valid_from = from;
    d.valid_to = to;
    d.time_precision = precision.into();
    d.time_zone = zone;
    adjustments
}
