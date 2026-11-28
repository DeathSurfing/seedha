use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use seedha_core::leg::EndReason;
use seedha_core::menu::MenuItem;
use serde_json::{Map, Value};
use thiserror::Error;

use super::{AudioChunk, AudioEncoding, LegHandle, TelephonyEvent};

#[derive(Debug, Clone, PartialEq)]
pub enum TraceEvent {
    Answered,
    Prompt {
        text: String,
        options: Vec<MenuItem>,
    },
    HoldStarted,
    Media {
        transcript: String,
        speech: f32,
        music: f32,
    },
    Department {
        ok: bool,
        department: String,
    },
    Transfer {
        department: String,
    },
    Ended {
        reason: EndReason,
    },
}

impl TraceEvent {
    pub fn to_telephony(&self, leg: LegHandle, at_ms: u64) -> Option<TelephonyEvent> {
        match self {
            Self::Answered => Some(TelephonyEvent::Answered {
                leg,
                at: trace_time(at_ms),
            }),
            Self::Prompt { text, options } => Some(TelephonyEvent::Prompt {
                leg,
                text: text.clone(),
                options: options.clone(),
            }),
            Self::HoldStarted => Some(TelephonyEvent::HoldStarted { leg }),
            Self::Media {
                transcript,
                speech,
                music,
            } => Some(TelephonyEvent::Media {
                leg,
                chunk: AudioChunk {
                    bytes: transcript.as_bytes().to_vec(),
                    sample_rate: 8_000,
                    channels: 1,
                    encoding: AudioEncoding::Text,
                    at_ms,
                    speech: *speech,
                    music: *music,
                },
            }),
            Self::Ended { reason } => Some(TelephonyEvent::Ended {
                leg,
                reason: *reason,
            }),
            Self::Department { .. } | Self::Transfer { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraceLine {
    pub leg: String,
    pub at_ms: u64,
    pub event: TraceEvent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trace {
    name: String,
    legs: BTreeMap<String, Vec<TraceLine>>,
}

impl Trace {
    pub fn parse(name: impl Into<String>, jsonl: &str) -> Result<Self, TraceError> {
        let mut legs: BTreeMap<String, Vec<TraceLine>> = BTreeMap::new();

        for (index, raw) in jsonl.lines().enumerate() {
            let line = index + 1;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }

            let value: Value = serde_json::from_str(trimmed)
                .map_err(|source| TraceError::Json { line, source })?;
            let object = value.as_object().ok_or(TraceError::NotAnObject { line })?;

            let leg = string_field(object, "leg", line)?.to_string();
            let at_ms =
                object
                    .get("at_ms")
                    .and_then(Value::as_u64)
                    .ok_or(TraceError::MissingField {
                        line,
                        field: "at_ms",
                    })?;
            let kind = string_field(object, "kind", line)?;

            if let Some(previous) = legs.get(&leg).and_then(|lines| lines.last()) {
                if at_ms < previous.at_ms {
                    return Err(TraceError::OutOfOrder { line, leg });
                }
            }

            legs.entry(leg.clone()).or_default().push(TraceLine {
                leg,
                at_ms,
                event: parse_event(kind, object, line)?,
            });
        }

        if legs.is_empty() {
            return Err(TraceError::Empty);
        }

        Ok(Self {
            name: name.into(),
            legs,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn legs(&self) -> usize {
        self.legs.len()
    }

    pub fn leg_names(&self) -> Vec<&str> {
        self.legs.keys().map(String::as_str).collect()
    }

    pub fn has_leg(&self, leg: &str) -> bool {
        self.legs.contains_key(leg)
    }

    pub fn lines(&self, leg: &str) -> &[TraceLine] {
        self.legs.get(leg).map(Vec::as_slice).unwrap_or_default()
    }

    /// Renames the legs in sorted order. Extra names are ignored; legs without
    /// a new name keep their old label.
    pub fn rename_legs(&self, names: &[&str]) -> Trace {
        let mut legs = BTreeMap::new();

        for (index, (old, lines)) in self.legs.iter().enumerate() {
            let new = names
                .get(index)
                .copied()
                .unwrap_or(old.as_str())
                .to_string();
            let lines = lines
                .iter()
                .map(|line| TraceLine {
                    leg: new.clone(),
                    at_ms: line.at_ms,
                    event: line.event.clone(),
                })
                .collect();

            legs.insert(new, lines);
        }

        Trace {
            name: self.name.clone(),
            legs,
        }
    }

    pub fn department(&self, leg: &str) -> Option<&str> {
        self.lines(leg)
            .iter()
            .rev()
            .find_map(|line| match &line.event {
                TraceEvent::Department { department, .. } => Some(department.as_str()),
                _ => None,
            })
    }

    pub fn telephony_events(&self, leg: &str, handle: LegHandle) -> Vec<(u64, TelephonyEvent)> {
        self.lines(leg)
            .iter()
            .filter_map(|line| {
                line.event
                    .to_telephony(handle, line.at_ms)
                    .map(|event| (line.at_ms, event))
            })
            .collect()
    }
}

fn parse_event(
    kind: &str,
    object: &Map<String, Value>,
    line: usize,
) -> Result<TraceEvent, TraceError> {
    match kind {
        "answered" => Ok(TraceEvent::Answered),
        "prompt" => Ok(TraceEvent::Prompt {
            text: string_field(object, "text", line)?.to_string(),
            options: options_field(object, line)?,
        }),
        "hold" => Ok(TraceEvent::HoldStarted),
        "media" => Ok(TraceEvent::Media {
            transcript: string_field(object, "text", line)?.to_string(),
            speech: level_field(object, "speech", 1.0, line)?,
            music: level_field(object, "music", 0.0, line)?,
        }),
        "department" => Ok(TraceEvent::Department {
            ok: object
                .get("ok")
                .and_then(Value::as_bool)
                .ok_or(TraceError::MissingField { line, field: "ok" })?,
            department: string_field(object, "department", line)?.to_string(),
        }),
        "transfer" => Ok(TraceEvent::Transfer {
            department: string_field(object, "department", line)?.to_string(),
        }),
        "ended" => Ok(TraceEvent::Ended {
            reason: parse_end_reason(string_field(object, "reason", line)?, line)?,
        }),
        other => Err(TraceError::UnknownKind {
            line,
            kind: other.to_string(),
        }),
    }
}

fn string_field<'a>(
    object: &'a Map<String, Value>,
    field: &'static str,
    line: usize,
) -> Result<&'a str, TraceError> {
    object
        .get(field)
        .and_then(Value::as_str)
        .ok_or(TraceError::MissingField { line, field })
}

fn level_field(
    object: &Map<String, Value>,
    field: &'static str,
    default: f32,
    line: usize,
) -> Result<f32, TraceError> {
    let Some(value) = object.get(field) else {
        return Ok(default);
    };

    let number = value
        .as_f64()
        .ok_or(TraceError::InvalidField { line, field })?;

    if !(0.0..=1.0).contains(&number) {
        return Err(TraceError::InvalidField { line, field });
    }

    Ok(number as f32)
}

fn options_field(object: &Map<String, Value>, line: usize) -> Result<Vec<MenuItem>, TraceError> {
    let Some(value) = object.get("options") else {
        return Ok(Vec::new());
    };

    let items = value.as_array().ok_or(TraceError::InvalidField {
        line,
        field: "options",
    })?;

    items
        .iter()
        .map(|item| {
            let item = item.as_object().ok_or(TraceError::InvalidField {
                line,
                field: "options",
            })?;
            let digit = string_field(item, "digit", line)?;
            let mut chars = digit.chars();
            let digit = match (chars.next(), chars.next()) {
                (Some(digit), None) if digit.is_ascii_digit() => digit,
                _ => {
                    return Err(TraceError::InvalidField {
                        line,
                        field: "options.digit",
                    })
                }
            };

            Ok(MenuItem {
                digit,
                label: string_field(item, "label", line)?.to_string(),
            })
        })
        .collect()
}

fn parse_end_reason(value: &str, line: usize) -> Result<EndReason, TraceError> {
    match value {
        "completed" => Ok(EndReason::Completed),
        "budget_exhausted" => Ok(EndReason::BudgetExhausted),
        "voicemail" => Ok(EndReason::Voicemail),
        "no_human" => Ok(EndReason::NoHuman),
        "dropped" => Ok(EndReason::Dropped),
        "cancelled" => Ok(EndReason::Cancelled),
        "abandoned" => Ok(EndReason::Abandoned),
        other => Err(TraceError::UnknownEndReason {
            line,
            reason: other.to_string(),
        }),
    }
}

fn trace_time(at_ms: u64) -> DateTime<Utc> {
    let millis = i64::try_from(at_ms).unwrap_or(i64::MAX);
    DateTime::from_timestamp_millis(millis).unwrap_or_else(|| {
        DateTime::from_timestamp(0, 0).expect("the unix epoch is a valid timestamp")
    })
}

#[derive(Debug, Error)]
pub enum TraceError {
    #[error("line {line}: invalid json: {source}")]
    Json {
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error("line {line}: expected a json object")]
    NotAnObject { line: usize },
    #[error("line {line}: missing field {field}")]
    MissingField { line: usize, field: &'static str },
    #[error("line {line}: invalid field {field}")]
    InvalidField { line: usize, field: &'static str },
    #[error("line {line}: unknown kind {kind}")]
    UnknownKind { line: usize, kind: String },
    #[error("line {line}: unknown end reason {reason}")]
    UnknownEndReason { line: usize, reason: String },
    #[error("line {line}: leg {leg} is out of order")]
    OutOfOrder { line: usize, leg: String },
    #[error("trace is empty")]
    Empty,
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSONL: &str = r#"
{"leg":"b","at_ms":500,"kind":"answered"}
{"leg":"b","at_ms":1200,"kind":"prompt","text":"For billing press 1. For broadband plans press 2.","options":[{"digit":"1","label":"billing"},{"digit":"2","label":"broadband plans"}]}
{"leg":"b","at_ms":20000,"kind":"hold"}
{"leg":"b","at_ms":89500,"kind":"media","text":"Hello, this is Priya. How can I help you?","speech":1.0,"music":0.0}
{"leg":"b","at_ms":90500,"kind":"department","ok":true,"department":"broadband technical"}
{"leg":"b","at_ms":95000,"kind":"ended","reason":"completed"}
"#;

    #[test]
    fn parses_a_trace_into_ordered_legs() {
        let trace = Trace::parse("fixture", JSONL).expect("valid trace");

        assert_eq!(trace.name(), "fixture");
        assert_eq!(trace.legs(), 1);
        assert_eq!(trace.leg_names(), vec!["b"]);
        assert_eq!(trace.lines("b").len(), 6);
        assert_eq!(trace.department("b"), Some("broadband technical"));
        assert_eq!(
            trace.lines("b")[1].event,
            TraceEvent::Prompt {
                text: "For billing press 1. For broadband plans press 2.".into(),
                options: vec![
                    MenuItem {
                        digit: '1',
                        label: "billing".into(),
                    },
                    MenuItem {
                        digit: '2',
                        label: "broadband plans".into(),
                    },
                ],
            }
        );
    }

    #[test]
    fn telephony_events_keep_the_trace_timing() {
        let trace = Trace::parse("fixture", JSONL).expect("valid trace");
        let handle = LegHandle::new(uuid::Uuid::nil());

        let events = trace.telephony_events("b", handle);

        assert_eq!(events.len(), 5);
        assert!(matches!(events[0].1, TelephonyEvent::Answered { .. }));
        assert!(matches!(events[1].1, TelephonyEvent::Prompt { .. }));
        assert!(matches!(events[2].1, TelephonyEvent::HoldStarted { .. }));
        assert!(matches!(
            &events[3].1,
            TelephonyEvent::Media { chunk, .. } if chunk.at_ms == 89500 && chunk.music == 0.0
        ));
        assert!(matches!(events[4].1, TelephonyEvent::Ended { .. }));
    }

    #[test]
    fn rename_legs_preserves_the_timing_and_the_events() {
        let trace = Trace::parse("fixture", JSONL).expect("valid trace");
        let renamed = trace.rename_legs(&["airtel:bb-tech"]);

        assert_eq!(renamed.leg_names(), vec!["airtel:bb-tech"]);
        let line = &renamed.lines("airtel:bb-tech")[1];
        assert_eq!(line.leg, "airtel:bb-tech");
        assert_eq!(line.at_ms, 1200);
        assert_eq!(line.event, trace.lines("b")[1].event);
    }

    #[test]
    fn rejects_a_leg_moving_backwards_in_time() {
        let error = Trace::parse(
            "fixture",
            r#"
{"leg":"a","at_ms":2000,"kind":"answered"}
{"leg":"a","at_ms":1000,"kind":"hold"}
"#,
        )
        .expect_err("out of order");

        assert!(matches!(
            error,
            TraceError::OutOfOrder { line: 3, leg } if leg == "a"
        ));
    }

    #[test]
    fn rejects_an_unknown_event_kind() {
        let error = Trace::parse("fixture", r#"{"leg":"a","at_ms":1000,"kind":"teleport"}"#)
            .expect_err("unknown kind");

        assert!(matches!(
            error,
            TraceError::UnknownKind { line: 1, kind } if kind == "teleport"
        ));
    }

    #[test]
    fn rejects_an_empty_trace() {
        assert!(matches!(
            Trace::parse("fixture", ""),
            Err(TraceError::Empty)
        ));
    }
}
