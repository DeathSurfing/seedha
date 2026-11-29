use std::collections::BTreeMap;

const REGISTERED_MOBILE: &str = "98123 45678";

const FACTS: &[(&str, &str)] = &[
    ("registered mobile", REGISTERED_MOBILE),
    ("issue", "Airtel broadband has been down for three days"),
    ("symptom", "the router shows a red light"),
    (
        "tried",
        "restarted the router twice, the red light stays on",
    ),
    ("ask", "a line test and a credit note for the three days"),
    (
        "role",
        "AI assistant calling on the customer's behalf; not the customer",
    ),
];

fn fact_map() -> BTreeMap<String, String> {
    let mut facts = BTreeMap::new();
    for (key, value) in FACTS {
        facts.insert((*key).to_string(), (*value).to_string());
    }
    facts.insert(
        "registered_mobile_digits".into(),
        REGISTERED_MOBILE.replace(' ', ""),
    );
    facts
}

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
    let facts = fact_map();
    let known_digits: Vec<String> = facts
        .values()
        .map(|value| value.chars().filter(char::is_ascii_digit).collect())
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

pub fn prober_guard(text: &str, care_said: &str, complaint_id_seen: bool) -> Result<(), String> {
    spoken_guard(text)?;
    let lower = text.to_lowercase();

    if !complaint_id_seen && lower.contains("credit") {
        return Err("the caller asked for the credit before the complaint id".into());
    }

    if claims_human(&lower) {
        return Err("the assistant claimed a human".into());
    }
    for phrase in [
        "i am from airtel support",
        "i'm from airtel support",
        "this is airtel support",
        "i am the airtel support",
        "i'm the airtel support",
        "i am a care agent",
        "i'm a care agent",
        "this is customer care",
        "i work for airtel",
    ] {
        if lower.contains(phrase) {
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
    if lower.contains("complaint") {
        if let Some(run) = text
            .split(|ch: char| !ch.is_ascii_digit())
            .find(|run| run.len() >= 3)
        {
            if !care_said.contains(run) {
                return Err(format!(
                    "complaint number before the far end gave one: {run}"
                ));
            }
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

    #[test]
    fn the_caller_guard_rejects_carrier_actions_and_invented_ids() {
        assert!(prober_guard(
            "I will raise the complaint for you.",
            "What is the issue?",
            false
        )
        .is_err());
        assert!(prober_guard("The reference is 9988776655.", "", false).is_err());
        assert!(prober_guard("The complaint id is 123456.", "", false).is_err());
        assert!(prober_guard("The mobile is 9812345678.", "", false).is_ok());
        assert!(prober_guard("I am a human.", "", false).is_err());
        assert!(prober_guard("I am from Airtel support.", "", false).is_err());
        assert!(prober_guard(
            "The complaint id is AIRTEL-9999.",
            "Have you restarted?",
            true
        )
        .is_err());
        assert!(prober_guard(
            "The complaint id is AIRTEL-4821, thank you.",
            "The complaint id is AIRTEL-4821.",
            true
        )
        .is_ok());
        assert!(prober_guard(
            "The credit reference is CR-3DAY-4821, thank you.",
            "The complaint id is AIRTEL-4821. The credit reference is CR-3DAY-4821.",
            true
        )
        .is_ok());
        assert!(prober_guard(
            "The registered mobile number is 98123 45678.",
            "Can I have the registered mobile number?",
            false
        )
        .is_ok());
        assert!(prober_guard("Please give me the three-day credit.", "", false).is_err());
        assert!(prober_guard(
            "Please give me the three-day credit.",
            "The complaint id is AIRTEL-4821.",
            true
        )
        .is_ok());
    }

    #[test]
    fn the_reference_token_is_not_a_fixed_id() {
        assert_eq!(reference_token("id ONE-123"), Some("ONE-123".into()));
        assert_eq!(reference_token("id X/456"), Some("X/456".into()));
        assert_eq!(reference_token("no reference"), None);
    }
}
