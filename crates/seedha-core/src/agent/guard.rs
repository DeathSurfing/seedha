use std::collections::BTreeMap;

use crate::agent::decision::{Action, Decision, Field};
use crate::menu::Menu;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Guarded {
    Allow(Action),
    Reject(&'static str),
}

pub fn guard_decision(menu: Option<&Menu>, decision: Decision, repeated: bool) -> Decision {
    if repeated {
        return operator_or_wait(menu, "menu repeated");
    }

    match decision {
        Decision::Press {
            digit, confidence, ..
        } => match menu {
            Some(menu) if !menu.has(digit) => operator_or_wait(Some(menu), "digit not in menu"),
            Some(_) if confidence < 0.55 => operator_or_wait(menu, "low confidence"),
            Some(_) => decision,
            None => operator_or_wait(None, "no menu to press against"),
        },
        other => other,
    }
}

pub fn operator_or_wait(menu: Option<&Menu>, reason: &str) -> Decision {
    if menu.is_some_and(|menu| menu.has('0')) {
        Decision::Operator { confidence: 1.0 }
    } else {
        Decision::Wait {
            reason: reason.to_string(),
        }
    }
}

pub fn guard(menu: Option<&Menu>, action: Action, facts: &BTreeMap<Field, String>) -> Guarded {
    match action {
        Action::Press { digit } => match menu {
            Some(menu) if menu.has(digit) => Guarded::Allow(Action::Press { digit }),
            Some(_) => Guarded::Reject("digit not in menu"),
            None => Guarded::Reject("no menu to press against"),
        },
        Action::PressSequence { digits, gap_ms } => {
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                Guarded::Allow(Action::PressSequence { digits, gap_ms })
            } else {
                Guarded::Reject("invalid digit sequence")
            }
        }
        Action::Say { text } => {
            if contains_otp(&text) {
                Guarded::Reject("otp must not be spoken")
            } else if contains_unverified_long_number(&text, facts) {
                Guarded::Reject("unverified number")
            } else if contains_promise(&text) {
                Guarded::Reject("agent must not promise an outcome")
            } else {
                Guarded::Allow(Action::Say { text })
            }
        }
        Action::AskUser { ref field, .. } if facts.contains_key(field) => {
            Guarded::Reject("fact already known")
        }
        other => Guarded::Allow(other),
    }
}

fn contains_otp(text: &str) -> bool {
    let lowered = text.to_lowercase();
    lowered.contains("otp") || lowered.contains("one time password")
}

fn contains_promise(text: &str) -> bool {
    let lowered = text.to_lowercase();
    ["guarantee", "promise", "i will refund", "we will refund"]
        .iter()
        .any(|marker| lowered.contains(marker))
}

fn contains_unverified_long_number(text: &str, facts: &BTreeMap<Field, String>) -> bool {
    let known: Vec<&str> = facts.values().map(String::as_str).collect();
    let mut run = String::new();

    for ch in text.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() {
            run.push(ch);
            continue;
        }

        if run.len() >= 6 && !known.iter().any(|value| value.contains(&run)) {
            return true;
        }

        run.clear();
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::parse;

    fn menu() -> Menu {
        parse("For cards press 1. For loans press 2.")
    }

    #[test]
    fn press_inside_menu_is_allowed() {
        let facts = BTreeMap::new();
        let result = guard(Some(&menu()), Action::Press { digit: '2' }, &facts);
        assert_eq!(result, Guarded::Allow(Action::Press { digit: '2' }));
    }

    #[test]
    fn press_outside_menu_is_rejected() {
        let facts = BTreeMap::new();
        let result = guard(Some(&menu()), Action::Press { digit: '9' }, &facts);
        assert_eq!(result, Guarded::Reject("digit not in menu"));
    }

    #[test]
    fn press_without_menu_is_rejected() {
        let facts = BTreeMap::new();
        let result = guard(None, Action::Press { digit: '1' }, &facts);
        assert_eq!(result, Guarded::Reject("no menu to press against"));
    }

    #[test]
    fn valid_digit_sequence_is_allowed() {
        let facts = BTreeMap::new();
        let result = guard(
            None,
            Action::PressSequence {
                digits: "4821".into(),
                gap_ms: 120,
            },
            &facts,
        );
        assert!(matches!(result, Guarded::Allow(_)));
    }

    #[test]
    fn invalid_digit_sequence_is_rejected() {
        let facts = BTreeMap::new();
        let result = guard(
            None,
            Action::PressSequence {
                digits: "48x1".into(),
                gap_ms: 120,
            },
            &facts,
        );
        assert_eq!(result, Guarded::Reject("invalid digit sequence"));
    }

    #[test]
    fn otp_is_never_spoken() {
        let facts = BTreeMap::new();
        let result = guard(
            None,
            Action::Say {
                text: "Your OTP is 482913".into(),
            },
            &facts,
        );
        assert_eq!(result, Guarded::Reject("otp must not be spoken"));
    }

    #[test]
    fn unverified_long_number_is_rejected() {
        let facts = BTreeMap::new();
        let result = guard(
            None,
            Action::Say {
                text: "The reference is 9988776655".into(),
            },
            &facts,
        );
        assert_eq!(result, Guarded::Reject("unverified number"));
    }

    #[test]
    fn known_number_is_allowed() {
        let mut facts = BTreeMap::new();
        facts.insert(Field::AccountNumber, "9988776655".into());
        let result = guard(
            None,
            Action::Say {
                text: "The account is 9988776655".into(),
            },
            &facts,
        );
        assert!(matches!(result, Guarded::Allow(_)));
    }

    #[test]
    fn promise_is_rejected() {
        let facts = BTreeMap::new();
        let result = guard(
            None,
            Action::Say {
                text: "I guarantee a refund today".into(),
            },
            &facts,
        );
        assert_eq!(result, Guarded::Reject("agent must not promise an outcome"));
    }

    #[test]
    fn asking_for_a_known_fact_is_rejected() {
        let mut facts = BTreeMap::new();
        facts.insert(Field::AccountLast4, "4821".into());
        let result = guard(
            None,
            Action::AskUser {
                field: Field::AccountLast4,
                prompt: "What are the last four digits?".into(),
                timeout_s: 60,
            },
            &facts,
        );
        assert_eq!(result, Guarded::Reject("fact already known"));
    }

    #[test]
    fn asking_for_an_unknown_fact_is_allowed() {
        let facts = BTreeMap::new();
        let result = guard(
            None,
            Action::AskUser {
                field: Field::AccountLast4,
                prompt: "What are the last four digits?".into(),
                timeout_s: 60,
            },
            &facts,
        );
        assert!(matches!(result, Guarded::Allow(_)));
    }
}
