use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::routing::EscalationLevel;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    AccountLast4,
    AccountNumber,
    Dob,
    Otp,
    Name,
    Pincode,
    ComplaintId,
    Other(String),
}

impl Field {
    pub fn key(&self) -> &str {
        match self {
            Self::AccountLast4 => "account_last4",
            Self::AccountNumber => "account_number",
            Self::Dob => "dob",
            Self::Otp => "otp",
            Self::Name => "name",
            Self::Pincode => "pincode",
            Self::ComplaintId => "complaint_id",
            Self::Other(value) => value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnKind {
    Menu,
    Hold,
    Human,
    Voicemail,
    DataRequest { field: Field },
    Confirmation,
    Dead,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Press {
        digit: char,
    },
    PressSequence {
        digits: String,
        gap_ms: u32,
    },
    Say {
        text: String,
    },
    Wait {
        reason: String,
    },
    Repeat,
    Back,
    RequestTransfer {
        department: String,
    },
    Escalate {
        level: EscalationLevel,
    },
    AskUser {
        field: Field,
        prompt: String,
        timeout_s: u32,
    },
    Bridge,
    Hangup {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Decision {
    Press {
        digit: char,
        confidence: f32,
        reason: String,
    },
    Operator {
        confidence: f32,
    },
    Wait {
        reason: String,
    },
    Human {
        confidence: f32,
    },
    AskUser {
        field: Field,
        prompt: String,
    },
    SendFact {
        field: Field,
    },
    Hangup {
        reason: String,
    },
}

#[derive(Debug, Error)]
pub enum DecisionError {
    #[error("invalid decision json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("decision must be a json object")]
    NotAnObject,
    #[error("unknown action: {0}")]
    UnknownAction(String),
    #[error("invalid digit: {0}")]
    InvalidDigit(String),
    #[error("missing field: {0}")]
    MissingField(&'static str),
    #[error("malformed action: {0}")]
    Malformed(String),
}

pub fn parse_decision(value: &Value) -> Result<Decision, DecisionError> {
    let action = match value.get("action") {
        Some(Value::Object(action)) => action,
        Some(Value::String(_)) | None => value.as_object().ok_or(DecisionError::NotAnObject)?,
        Some(_) => {
            return Err(DecisionError::Malformed(
                "action must be an object or a string".into(),
            ))
        }
    };

    let kind = action
        .get("kind")
        .and_then(Value::as_str)
        .or_else(|| value.get("action").and_then(Value::as_str))
        .ok_or(DecisionError::MissingField("kind"))?;

    let confidence = action
        .get("confidence")
        .or_else(|| value.get("confidence"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .clamp(0.0, 1.0) as f32;

    match kind {
        "press" => {
            let digit = action
                .get("digit")
                .ok_or(DecisionError::MissingField("digit"))?;
            Ok(Decision::Press {
                digit: parse_digit(digit)?,
                confidence,
                reason: text_field(action, value, "reason").unwrap_or_default(),
            })
        }
        "operator" => Ok(Decision::Operator { confidence }),
        "wait" => Ok(Decision::Wait {
            reason: text_field(action, value, "reason").unwrap_or_default(),
        }),
        "human" => Ok(Decision::Human { confidence }),
        "ask_user" => {
            let field = action
                .get("field")
                .ok_or(DecisionError::MissingField("field"))?;
            Ok(Decision::AskUser {
                field: parse_field(field)?,
                prompt: text_field(action, value, "prompt")
                    .unwrap_or_else(|| "Please provide the requested details.".into()),
            })
        }
        "send_fact" => {
            let field = action
                .get("field")
                .ok_or(DecisionError::MissingField("field"))?;
            Ok(Decision::SendFact {
                field: parse_field(field)?,
            })
        }
        "hangup" => Ok(Decision::Hangup {
            reason: text_field(action, value, "reason").unwrap_or_default(),
        }),
        other => Err(DecisionError::UnknownAction(other.to_string())),
    }
}

pub fn parse_decision_str(text: &str) -> Result<Decision, DecisionError> {
    let trimmed = text.trim();
    let bare = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed)
        .trim_end_matches("```")
        .trim();

    if let Ok(value) = serde_json::from_str::<Value>(bare) {
        return parse_decision(&value);
    }

    let start = bare.find('{').ok_or(DecisionError::NotAnObject)?;
    let end = bare.rfind('}').ok_or(DecisionError::NotAnObject)?;
    let value: Value = serde_json::from_str(&bare[start..=end])?;
    parse_decision(&value)
}

fn text_field(action: &serde_json::Map<String, Value>, root: &Value, key: &str) -> Option<String> {
    action
        .get(key)
        .or_else(|| root.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn parse_digit(value: &Value) -> Result<char, DecisionError> {
    match value {
        Value::String(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(digit), None) if digit.is_ascii_digit() || digit == '*' || digit == '#' => {
                    Ok(digit)
                }
                _ => Err(DecisionError::InvalidDigit(text.clone())),
            }
        }
        Value::Number(number) => number
            .as_u64()
            .and_then(|digit| char::from_digit(digit as u32, 10))
            .ok_or_else(|| DecisionError::InvalidDigit(number.to_string())),
        other => Err(DecisionError::InvalidDigit(other.to_string())),
    }
}

fn parse_field(value: &Value) -> Result<Field, DecisionError> {
    let text = value.as_str().ok_or(DecisionError::MissingField("field"))?;

    Ok(match text {
        "account_last4" => Field::AccountLast4,
        "account_number" => Field::AccountNumber,
        "dob" => Field::Dob,
        "otp" => Field::Otp,
        "name" => Field::Name,
        "pincode" => Field::Pincode,
        "complaint_id" => Field::ComplaintId,
        other => Field::Other(other.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_valid_decision() {
        let decision = parse_decision_str(
            r#"{"assessment":"billing is wrong","plan":[],"action":{"kind":"press","digit":"3"},"confidence":0.5,"reason":"complaints matches the goal"}"#,
        )
        .expect("valid decision");

        assert_eq!(
            decision,
            Decision::Press {
                digit: '3',
                confidence: 0.5,
                reason: "complaints matches the goal".into(),
            }
        );
    }

    #[test]
    fn parses_a_json_value() {
        let decision = parse_decision(&serde_json::json!({
            "action": {"kind": "wait", "reason": "hold music"},
            "confidence": 0.7
        }))
        .expect("valid decision");

        assert_eq!(
            decision,
            Decision::Wait {
                reason: "hold music".into(),
            }
        );
    }

    #[test]
    fn parses_a_flat_action_and_a_code_fence() {
        let decision =
            parse_decision_str("```json\n{\"kind\":\"operator\",\"confidence\":0.9}\n```")
                .expect("valid decision");

        assert_eq!(decision, Decision::Operator { confidence: 0.9 });
    }

    #[test]
    fn parses_an_ask_user_action() {
        let decision = parse_decision(&serde_json::json!({
            "action": {
                "kind": "ask_user",
                "field": "account_last4",
                "prompt": "What are the last four digits?"
            }
        }))
        .expect("valid decision");

        assert_eq!(
            decision,
            Decision::AskUser {
                field: Field::AccountLast4,
                prompt: "What are the last four digits?".into(),
            }
        );
    }

    #[test]
    fn parses_a_send_fact_action() {
        let decision = parse_decision(&serde_json::json!({
            "action": {"kind": "send_fact", "field": "pincode"}
        }))
        .expect("valid decision");

        assert_eq!(
            decision,
            Decision::SendFact {
                field: Field::Pincode,
            }
        );
    }

    #[test]
    fn rejects_malformed_json() {
        let error = parse_decision_str("not a decision").expect_err("malformed");
        assert!(matches!(error, DecisionError::NotAnObject));
    }

    #[test]
    fn rejects_a_press_without_a_digit() {
        let error = parse_decision(&serde_json::json!({
            "action": {"kind": "press"}
        }))
        .expect_err("missing digit");
        assert!(matches!(error, DecisionError::MissingField("digit")));
    }

    #[test]
    fn rejects_a_multi_character_digit() {
        let error = parse_decision(&serde_json::json!({
            "action": {"kind": "press", "digit": "42"}
        }))
        .expect_err("invalid digit");
        assert!(matches!(error, DecisionError::InvalidDigit(digit) if digit == "42"));
    }

    #[test]
    fn rejects_an_action_outside_the_enum() {
        let error =
            parse_decision_str(r#"{"action":{"kind":"dance"}}"#).expect_err("unknown action");
        assert!(matches!(error, DecisionError::UnknownAction(kind) if kind == "dance"));
    }
}
