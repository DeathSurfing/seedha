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

/// A reference may be spoken only after the tool that produces it has returned
/// in this role. The plan's facts are the only references the role may know.
pub fn care_guard(text: &str, brief: &RoleBrief, done: &BTreeSet<String>) -> Result<(), String> {
    spoken_guard(text)?;
    let lower = text.to_lowercase();

    if !brief.human && claims_human(&lower) {
        return Err("the care agent claimed a human".into());
    }

    let allowed: Vec<(&String, &String)> = brief
        .reference_tools
        .iter()
        .filter_map(|(fact, tool)| brief.facts.get(fact).map(|value| (value, tool)))
        .collect();

    for token in tokens(text)
        .into_iter()
        .filter(|token| reference_like(token))
    {
        let normalized = normalize(&token);
        let Some((value, tool)) = allowed
            .iter()
            .find(|(value, _)| normalize(value) == normalized)
        else {
            return Err(format!("invented reference: {token}"));
        };
        if !done.contains(*tool) {
            return Err(format!("reference {} before {} returned one", value, tool));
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

    fn done(tool: &str) -> BTreeSet<String> {
        [tool.to_string()].into_iter().collect()
    }

    #[test]
    fn the_human_suresh_is_allowed_to_be_human() {
        let human = RoleBrief {
            human: true,
            ..brief(false)
        };
        assert!(care_guard(
            "I'm a person, not an AI.",
            &human,
            &done("create_complaint")
        )
        .is_ok());
        assert!(care_guard("I am a human.", &brief(false), &done("create_complaint")).is_err());
    }

    #[test]
    fn a_reference_waits_for_its_tool() {
        assert!(care_guard(
            "The complaint id is AIRTEL-4821.",
            &brief(false),
            &done("create_complaint")
        )
        .is_ok());
        let error = care_guard(
            "The complaint id is AIRTEL-4821.",
            &brief(false),
            &BTreeSet::new(),
        )
        .expect_err("before the tool");
        assert!(error.contains("create_complaint"));
    }

    #[test]
    fn the_credit_reference_waits_for_issue_credit() {
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            &brief(false),
            &done("issue_credit")
        )
        .is_ok());
        let error = care_guard(
            "The credit reference is CR-3DAY-4821.",
            &brief(false),
            &done("create_complaint"),
        )
        .expect_err("before issue_credit");
        assert!(error.contains("issue_credit"));
    }

    #[test]
    fn an_invented_reference_is_rejected() {
        let error = care_guard(
            "The complaint id is AIRTEL-9999.",
            &brief(false),
            &done("create_complaint"),
        )
        .expect_err("invented");
        assert!(error.contains("invented reference"));
    }

    #[test]
    fn a_bare_six_digit_number_is_rejected() {
        let error = care_guard(
            "Complaint ID: 123456.",
            &brief(false),
            &done("create_complaint"),
        )
        .expect_err("bare number");
        assert!(error.contains("unverified number"));
        assert!(care_guard(
            "The registered mobile is 9812345678.",
            &brief(false),
            &done("create_complaint")
        )
        .is_ok());
    }

    #[test]
    fn raw_tool_syntax_is_rejected() {
        assert!(care_guard(
            "<tool_call>{\"name\":\"create_complaint\"}</tool_call>",
            &brief(false),
            &done("create_complaint")
        )
        .is_err());
    }
}
