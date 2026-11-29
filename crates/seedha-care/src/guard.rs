use std::collections::BTreeMap;

const REGISTERED_MOBILE: &str = "98123 45678";
const COMPLAINT_ID: &str = "AIRTEL-4821";
const CREDIT_ID: &str = "CR-3DAY-4821";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    FrontOffice,
    Technical,
    Billing,
}

impl Role {
    pub fn from_key(key: &str) -> Self {
        match key {
            "technical" => Self::Technical,
            "billing" => Self::Billing,
            _ => Self::FrontOffice,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::FrontOffice => "front-office",
            Self::Technical => "technical",
            Self::Billing => "billing",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::FrontOffice => "Neha",
            Self::Technical => "Priya",
            Self::Billing => "Suresh",
        }
    }

    pub fn voice(self) -> &'static str {
        match self {
            Self::FrontOffice => "neha",
            Self::Technical => "priya",
            Self::Billing => "suresh",
        }
    }

    pub fn system(self) -> &'static str {
        match self {
            Self::FrontOffice => crate::prompts::FRONT_OFFICE_SYSTEM_PROMPT,
            Self::Technical => crate::prompts::TECHNICAL_SYSTEM_PROMPT,
            Self::Billing => crate::prompts::BILLING_SYSTEM_PROMPT,
        }
    }

    pub fn is_human(self) -> bool {
        self == Self::Billing
    }
}

const FACTS: &[(&str, &str)] = &[
    ("registered mobile", REGISTERED_MOBILE),
    ("issue", "Airtel broadband has been down for three days"),
    ("symptom", "the router shows a red light"),
    ("complaint id", COMPLAINT_ID),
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
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

pub fn care_guard(
    text: &str,
    role: Role,
    visit_agreed: bool,
    credit_issued: bool,
) -> Result<(), String> {
    spoken_guard(text)?;
    let lower = text.to_lowercase();

    if !role.is_human() && claims_human(&lower) {
        return Err("the care agent claimed a human".into());
    }

    if let Some(token) = complaint_token(text) {
        let is_complaint = token.eq_ignore_ascii_case(COMPLAINT_ID);
        let is_credit = token.eq_ignore_ascii_case(CREDIT_ID);
        if !is_complaint && !is_credit {
            return Err(format!("invented reference: {token}"));
        }
        if is_credit {
            if role != Role::Billing {
                return Err("credit reference before the billing phase".into());
            }
            if !credit_issued {
                return Err("credit reference before issue_credit returned one".into());
            }
        }
        if is_complaint {
            if role == Role::FrontOffice {
                return Err("the front office gave a complaint reference".into());
            }
            if !visit_agreed {
                return Err("complaint id before the visit was agreed".into());
            }
        }
    }
    Ok(())
}

pub fn requires_ai_disclosure(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("ai") || lower.contains("assistant") || lower.contains("not a person")
}

fn complaint_token(text: &str) -> Option<String> {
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
    fn the_human_suresh_is_allowed_to_be_human() {
        assert!(care_guard("I'm a person, not an AI.", Role::Billing, true, true).is_ok());
        assert!(care_guard("I am a human.", Role::Technical, true, true).is_err());
    }

    #[test]
    fn the_credit_is_billing_only_and_after_the_tool() {
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            Role::Billing,
            true,
            true
        )
        .is_ok());
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            Role::Billing,
            true,
            false
        )
        .is_err());
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            Role::Technical,
            true,
            true
        )
        .is_err());
    }

    #[test]
    fn the_complaint_id_waits_for_the_visit() {
        assert!(care_guard(
            "The complaint id is AIRTEL-4821.",
            Role::Technical,
            true,
            false
        )
        .is_ok());
        assert!(care_guard(
            "The complaint id is AIRTEL-4821.",
            Role::Technical,
            false,
            false
        )
        .is_err());
        assert!(care_guard(
            "The complaint id is AIRTEL-9999.",
            Role::Technical,
            true,
            false
        )
        .is_err());
    }

    #[test]
    fn a_bare_six_digit_complaint_id_is_rejected() {
        assert!(care_guard("Complaint ID: 123456.", Role::Technical, true, false).is_err());
        assert!(care_guard("Your reference is 12345678.", Role::Technical, true, false).is_err());
        assert!(care_guard(
            "The registered mobile is 9812345678.",
            Role::Technical,
            true,
            false
        )
        .is_ok());
    }
}
