//! The guard sits between the model and the line. It is pure and fully tested.

use std::collections::BTreeSet;

use seedha_line_protocol::RoleBrief;

fn spoken_guard(text: &str) -> Result<(), String> {
    let lower = text.to_lowercase();
    if lower.contains("<tool_call>") || lower.contains("<function=") {
        return Err("raw tool-call syntax in a spoken line".into());
    }
    if lower.contains("otp") || lower.contains("one time password") {
        return Err("otp must not be spoken".into());
    }
    for marker in ["guarantee", "promise", "i will refund", "we will refund"] {
        if lower.contains(marker) {
            return Err("agent must not promise an outcome".into());
        }
    }
    Ok(())
}

fn claims_human(lower: &str) -> bool {
    [
        "i am a human",
        "i'm a human",
        "speaking as a human",
        "this is a human",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn reference_like(token: &str) -> bool {
    let digits = token.chars().filter(char::is_ascii_digit).count();
    token.chars().any(|ch| ch.is_ascii_alphabetic()) && digits >= 3
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '/'))
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

fn normalize(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

fn digit_runs(text: &str) -> Vec<String> {
    let normalized = text.replace(',', "");
    normalized
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|run| run.len() >= 2)
        .map(str::to_string)
        .collect()
}

fn has_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let mut rest = text;
    while let Some(position) = rest.find(word) {
        let before = rest[..position].chars().next_back();
        let after = rest[position + word.len()..].chars().next();
        let starts_clean = !before.is_some_and(char::is_alphanumeric);
        let ends_clean = !after.is_some_and(char::is_alphanumeric);
        if starts_clean && ends_clean {
            return true;
        }
        let skip = rest[position..].chars().next().map_or(1, char::len_utf8);
        rest = &rest[position + skip..];
    }
    false
}

const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "lakh",
    "lakhs",
    "million",
    "crore",
];

const LARGE_NUMBER_WORDS: &[&str] = &["hundred", "thousand", "lakh", "lakhs", "million", "crore"];

/// A spelled amount ("one thousand three hundred rupees") has no digit run.
/// A run of two or more number words, or any hundred/thousand word, is an
/// amount the allowed facts must contain.
fn spelled_amounts(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut found = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let flush = |current: &mut Vec<&str>, found: &mut Vec<String>| {
        let large = current.iter().any(|word| LARGE_NUMBER_WORDS.contains(word));
        if current.len() >= 2 || large {
            found.push(current.join(" "));
        }
        current.clear();
    };
    for token in lower.split(|ch: char| !ch.is_ascii_alphabetic()) {
        if token.is_empty() {
            continue;
        }
        if NUMBER_WORDS.contains(&token) {
            current.push(token);
        } else {
            flush(&mut current, &mut found);
        }
    }
    flush(&mut current, &mut found);
    found
}

/// "fifty rupees" and "Rs fifty" are amounts even though they have one number
/// word. The existing scan only saw a run of two or a large word.
fn single_spelled_amounts(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut found = Vec::new();
    for (index, _) in lower.match_indices("rupees") {
        let words: Vec<&str> = lower[..index]
            .split(|ch: char| !ch.is_ascii_alphabetic())
            .filter(|word| !word.is_empty())
            .collect();
        if let Some(word) = words.last() {
            if NUMBER_WORDS.contains(word) && !LARGE_NUMBER_WORDS.contains(word) {
                found.push((*word).to_string());
            }
        }
    }
    for marker in ["rs", "inr"] {
        for (index, _) in lower.match_indices(marker) {
            let before = lower[..index].chars().next_back();
            let after = lower[index + marker.len()..].chars().next();
            if before.is_some_and(char::is_alphanumeric) || after.is_some_and(char::is_alphanumeric)
            {
                continue;
            }
            let rest = lower[index + marker.len()..]
                .trim_start_matches(|ch: char| !ch.is_ascii_alphabetic());
            if let Some(word) = rest
                .split(|ch: char| !ch.is_ascii_alphabetic())
                .find(|word| !word.is_empty())
            {
                if NUMBER_WORDS.contains(&word) && !LARGE_NUMBER_WORDS.contains(&word) {
                    found.push(word.to_string());
                }
            }
        }
    }
    found
}

/// The tool result and the plan facts are the only sources for an amount or a
/// plan speed. A four-digit rupee figure the tool never returned is rejected;
/// the generic six-digit scan never saw it.
fn invented_amount_guard(
    text: &str,
    brief: &RoleBrief,
    tool_results: &[String],
) -> Result<(), String> {
    let lower = text.to_lowercase();
    let mentioned = lower.contains('₹')
        || has_word(&lower, "rupee")
        || has_word(&lower, "rupees")
        || has_word(&lower, "inr")
        || has_word(&lower, "rs")
        || lower.contains("rs.")
        || has_word(&lower, "amount")
        || lower.contains("mbps")
        || lower.contains("gbps");
    if !mentioned {
        return Ok(());
    }
    let allowed = format!(
        "{} {}",
        brief
            .facts
            .values()
            .map(|value| value.to_lowercase())
            .collect::<Vec<_>>()
            .join(" "),
        tool_results.join(" ").to_lowercase()
    );
    for run in digit_runs(text) {
        if !allowed.contains(&run) {
            return Err(format!("invented amount or speed: {run}"));
        }
    }
    for run in spelled_amounts(text) {
        if !allowed.contains(&run) {
            return Err(format!("invented amount: {run}"));
        }
    }
    for run in single_spelled_amounts(text) {
        if !allowed.contains(&run) {
            return Err(format!("invented amount: {run}"));
        }
    }
    Ok(())
}

/// A reference may be spoken only after the tool that produces it has returned
/// in this role. The plan's facts and the tool results are the only references
/// and amounts the role may know.
pub fn care_guard(
    text: &str,
    brief: &RoleBrief,
    done: &BTreeSet<String>,
    tool_results: &[String],
    heard: &str,
) -> Result<(), String> {
    spoken_guard(text)?;
    invented_amount_guard(text, brief, tool_results)?;
    let lower = text.to_lowercase();

    if !brief.human && claims_human(&lower) {
        return Err("the care agent claimed a human".into());
    }

    let known: Vec<(&String, &String, Option<&String>)> = brief
        .facts
        .iter()
        .map(|(fact, value)| (fact, value, brief.reference_tools.get(fact)))
        .collect();
    let heard_norm = normalize(heard);

    for token in tokens(text)
        .into_iter()
        .filter(|token| reference_like(token))
    {
        let normalized = normalize(&token);
        let Some((_, value, tool)) = known
            .iter()
            .find(|(_, value, _)| normalize(value) == normalized)
        else {
            return Err(format!("invented reference: {token}"));
        };
        if let Some(tool) = tool {
            if !done.contains(*tool) {
                return Err(format!("reference {} before {} returned one", value, tool));
            }
        } else if !heard_norm.contains(&normalized) {
            return Err(format!("reference {} was never heard in this role", value));
        }
    }

    let known_digits: Vec<String> = brief
        .facts
        .iter()
        .filter(|(key, _)| key.contains("mobile") || key.contains("id"))
        .map(|(_, value)| value.chars().filter(char::is_ascii_digit).collect())
        .filter(|value: &String| !value.is_empty())
        .collect();
    let mut run = String::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() {
            run.push(ch);
            continue;
        }
        if run.len() >= 6 && !known_digits.iter().any(|value| value == &run) {
            return Err("unverified number".into());
        }
        run.clear();
    }
    Ok(())
}

pub fn requires_ai_disclosure(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("ai") || lower.contains("assistant") || lower.contains("not a person")
}

#[cfg(test)]
mod tests {
    use super::*;
    use seedha_line_protocol::ToolPlan;

    fn brief(human: bool) -> RoleBrief {
        RoleBrief {
            key: "technical".into(),
            name: "Priya".into(),
            department: "Airtel broadband technical".into(),
            voice: "priya".into(),
            human,
            persona: "a technical agent".into(),
            task: "Fix the line.".into(),
            greeting: "Hello.".into(),
            tools: vec![ToolPlan {
                name: "create_complaint".into(),
                requires: vec![],
                args: Default::default(),
                say: vec![],
            }],
            facts: [
                ("registered_mobile".to_string(), "98123 45678".to_string()),
                ("complaint_id".to_string(), "AIRTEL-4821".to_string()),
                ("credit_id".to_string(), "CR-3DAY-4821".to_string()),
            ]
            .into_iter()
            .collect(),
            reference_tools: [
                ("complaint_id".to_string(), "create_complaint".to_string()),
                ("credit_id".to_string(), "issue_credit".to_string()),
            ]
            .into_iter()
            .collect(),
            transfer_to: None,
            wait_s: 0,
        }
    }

    fn guard(text: &str, brief: &RoleBrief, done: &BTreeSet<String>) -> Result<(), String> {
        care_guard(text, brief, done, &[], "")
    }

    fn done(tool: &str) -> BTreeSet<String> {
        [tool.to_string()].into_iter().collect()
    }

    #[test]
    fn the_human_suresh_is_allowed_to_be_human() {
        let human = RoleBrief {
            human: true,
            ..brief(false)
        };
        assert!(guard(
            "I'm a person, not an AI.",
            &human,
            &done("create_complaint")
        )
        .is_ok());
        assert!(guard("I am a human.", &brief(false), &done("create_complaint")).is_err());
    }

    #[test]
    fn a_reference_waits_for_its_tool() {
        assert!(guard(
            "The complaint id is AIRTEL-4821.",
            &brief(false),
            &done("create_complaint")
        )
        .is_ok());
        let error = guard(
            "The complaint id is AIRTEL-4821.",
            &brief(false),
            &BTreeSet::new(),
        )
        .expect_err("before the tool");
        assert!(error.contains("create_complaint"));
    }

    #[test]
    fn the_credit_reference_waits_for_issue_credit() {
        assert!(guard(
            "The credit reference is CR-3DAY-4821.",
            &brief(false),
            &done("issue_credit")
        )
        .is_ok());
        let error = guard(
            "The credit reference is CR-3DAY-4821.",
            &brief(false),
            &done("create_complaint"),
        )
        .expect_err("before issue_credit");
        assert!(error.contains("issue_credit"));
    }

    #[test]
    fn an_invented_reference_is_rejected() {
        let error = guard(
            "The complaint id is AIRTEL-9999.",
            &brief(false),
            &done("create_complaint"),
        )
        .expect_err("invented");
        assert!(error.contains("invented reference"));
    }

    #[test]
    fn a_role_may_acknowledge_a_fact_it_does_not_own_only_after_hearing_it() {
        let mut billing = brief(false);
        billing.facts.insert("visit_id".into(), "VISIT-4821".into());
        let error = care_guard(
            "The complaint id is AIRTEL-4821 and the visit is VISIT-4821.",
            &billing,
            &done("create_complaint"),
            &[],
            "",
        )
        .expect_err("an unowned reference must be heard first");
        assert!(error.contains("never heard"), "{error}");
        assert!(care_guard(
            "The complaint id is AIRTEL-4821 and the visit is VISIT-4821.",
            &billing,
            &done("create_complaint"),
            &[],
            "The caller said the visit is VISIT-4821.",
        )
        .is_ok());
    }

    #[test]
    fn an_invented_amount_is_rejected() {
        let error = care_guard(
            "Your three-day credit is approved. Reference: CR-3DAY-4821. Amount: ₹1300.",
            &brief(false),
            &done("issue_credit"),
            &["{\"credit_amount\":\"3-day credit\"}".to_string()],
            "",
        )
        .expect_err("invented amount");
        assert!(error.contains("invented amount"), "{error}");
        assert!(care_guard(
            "Your three-day credit is approved. Reference: CR-3DAY-4821. Amount: ₹1,300.",
            &brief(false),
            &done("issue_credit"),
            &["{\"credit_amount\":\"3-day credit\"}".to_string()],
            "",
        )
        .is_err());
        assert!(care_guard(
            "Your credit is ₹450. Reference: CR-3DAY-4821.",
            &brief(false),
            &done("issue_credit"),
            &["{\"credit_amount\":\"450 rupees\"}".to_string()],
            "",
        )
        .is_ok());
    }

    #[test]
    fn a_spoken_amount_is_rejected_in_every_marker_and_spelling() {
        for text in [
            "Rs 1300 is the credit.",
            "Rs. 1300 is the credit.",
            "INR 1300 is the credit.",
            "The credit is one thousand three hundred rupees.",
            "The credit is three hundred rupees.",
            "The credit is fifty rupees.",
            "Rs fifty is the credit.",
        ] {
            let error = care_guard(
                text,
                &brief(false),
                &done("issue_credit"),
                &["{\"credit_amount\":\"3-day credit\"}".to_string()],
                "",
            )
            .expect_err(text);
            assert!(error.contains("invented amount"), "{text}: {error}");
        }
    }

    #[test]
    fn a_bare_six_digit_number_is_rejected() {
        let error = guard(
            "Complaint ID: 123456.",
            &brief(false),
            &done("create_complaint"),
        )
        .expect_err("bare number");
        assert!(error.contains("unverified number"));
        assert!(guard(
            "The registered mobile is 9812345678.",
            &brief(false),
            &done("create_complaint")
        )
        .is_ok());
    }

    #[test]
    fn raw_tool_syntax_is_rejected() {
        assert!(guard(
            "<tool_call>{\"name\":\"create_complaint\"}</tool_call>",
            &brief(false),
            &done("create_complaint")
        )
        .is_err());
    }
}
