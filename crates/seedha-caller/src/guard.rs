use seedha_line_protocol::CallerBrief;

fn spoken_guard(text: &str, brief: &CallerBrief) -> Result<(), String> {
    let lower = text.to_lowercase();
    if lower.contains("<tool_call>") || lower.contains("<function=") {
        return Err("raw tool-call syntax in a spoken line".into());
    }
    for marker in [
        "check_reference",
        "lookup_customer",
        "tool_call",
        "function name",
    ] {
        if lower.contains(marker) {
            return Err("a tool name leaked into a spoken line".into());
        }
    }
    if lower.contains("otp") || lower.contains("one time password") {
        return Err("otp must not be spoken".into());
    }
    for marker in ["guarantee", "promise", "i will refund", "we will refund"] {
        if lower.contains(marker) {
            return Err("agent must not promise an outcome".into());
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

fn claims_human(lower: &str) -> bool {
    [
        "i am a human",
        "i'm a human",
        "speaking as a human",
        "this is a human",
        "you are human",
        "you're human",
        "you are a person",
        "you're a person",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

/// The caller guard. It keeps the assistant from acting like the carrier, from
/// inventing a reference, and from claiming to be a person.
pub fn prober_guard(text: &str, brief: &CallerBrief, care_said: &str) -> Result<(), String> {
    spoken_guard(text, brief)?;
    let lower = text.to_lowercase();
    let company = brief.company.to_lowercase();

    if claims_human(&lower) {
        return Err("the assistant claimed a human".into());
    }
    for phrase in [
        format!("i am from {company} support"),
        format!("i'm from {company} support"),
        format!("this is {company} support"),
        format!("i work for {company}"),
        "i am the support".into(),
        "i'm the support".into(),
        "i am a care agent".into(),
        "i'm a care agent".into(),
        "this is customer care".into(),
    ] {
        if lower.contains(&phrase) {
            return Err(format!(
                "the assistant claimed to be the support agent: {phrase}"
            ));
        }
    }
    for phrase in [
        "i will make sure",
        "we will make sure",
        "i'll make sure",
        "we'll make sure",
        "i will transfer",
        "i'll transfer",
        "i will raise the complaint",
        "i'll raise the complaint",
        "i will issue a credit",
        "i'll issue a credit",
        "i will process a refund",
        "i'll process a refund",
        "i can refund",
    ] {
        if lower.contains(phrase) {
            return Err(format!("carrier action or promise: {phrase}"));
        }
    }

    let care_lower = care_said.to_lowercase();
    if let Some(token) = reference_token(text) {
        if !care_lower.contains(&token.to_lowercase()) {
            return Err(format!("reference the far end never gave: {token}"));
        }
    }
    Ok(())
}

pub(crate) fn reference_token(text: &str) -> Option<String> {
    let normalized: String = text
        .chars()
        .map(|ch| match ch {
            '–' | '—' | '−' => '-',
            other => other,
        })
        .collect();
    normalized
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '/'))
        .find(|token| {
            let digits = token.chars().filter(|ch| ch.is_ascii_digit()).count();
            let letters = token.chars().any(|ch| ch.is_ascii_alphabetic());
            letters && digits >= 3
        })
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seedha_line_protocol::ReferenceCheck;

    fn brief(company: &str) -> CallerBrief {
        CallerBrief {
            request: "cancel my wifi".into(),
            company: company.into(),
            goal: "cancel the service".into(),
            opening: "The customer wants to cancel.".into(),
            customer_name: "Ravi Kumar".into(),
            facts: [
                ("registered_mobile".to_string(), "98123 45678".to_string()),
                (
                    "registered_mobile_digits".to_string(),
                    "9812345678".to_string(),
                ),
            ]
            .into_iter()
            .collect(),
            checks: vec![ReferenceCheck {
                kind: "cancellation".into(),
                hash: 0,
                pair_hash: None,
            }],
        }
    }

    #[test]
    fn the_caller_guard_rejects_carrier_actions_and_invented_ids() {
        let brief = brief("Airtel");
        assert!(prober_guard("I will raise the complaint for you.", &brief, "").is_err());
        assert!(prober_guard("The reference is 9988776655.", &brief, "").is_err());
        assert!(prober_guard("The cancellation id is 123456.", &brief, "").is_err());
        assert!(prober_guard("The mobile is 9812345678.", &brief, "").is_ok());
        assert!(prober_guard("I am a human.", &brief, "").is_err());
        assert!(prober_guard("I am from Airtel support.", &brief, "").is_err());
        assert!(prober_guard(
            "The cancellation id is CANCEL-9999.",
            &brief,
            "Have you moved out?"
        )
        .is_err());
        assert!(prober_guard(
            "The cancellation id is CANCEL-7788, thank you.",
            &brief,
            "The cancellation id is CANCEL-7788."
        )
        .is_ok());
    }

    #[test]
    fn the_support_claim_uses_the_brief_company() {
        assert!(prober_guard("I work for Acme.", &brief("Acme"), "").is_err());
        assert!(prober_guard("I work for Acme.", &brief("Airtel"), "").is_ok());
    }

    #[test]
    fn the_reference_token_is_not_a_fixed_id() {
        assert_eq!(reference_token("id ONE-123"), Some("ONE-123".into()));
        assert_eq!(reference_token("id X/456"), Some("X/456".into()));
        assert_eq!(reference_token("no reference"), None);
    }
}
