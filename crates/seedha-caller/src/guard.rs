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

/// A single number word before "rupees" or after Rs/INR is an amount even
/// though the run is short: "the bill is fifty rupees" must not pass the
/// invented-specifics guard.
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

/// An amount or a plan speed is a fact, not something the caller may improvise.
/// The request, the customer facts, and what the far end actually said are the
/// only sources; a number that appears in none of them is rejected.
fn invented_specifics_guard(
    text: &str,
    brief: &CallerBrief,
    care_said: &str,
) -> Result<(), String> {
    let lower = text.to_lowercase();
    for phrase in [
        "new flat",
        "new home",
        "new house",
        "moving out",
        "moving to",
        "relocating",
    ] {
        let allowed = brief.request.to_lowercase().contains(phrase)
            || brief
                .facts
                .values()
                .any(|value| value.to_lowercase().contains(phrase))
            || care_said.to_lowercase().contains(phrase);
        if lower.contains(phrase) && !allowed {
            return Err(format!("a move the customer did not state: {phrase}"));
        }
    }

    let amount_mentioned = lower.contains('₹')
        || has_word(&lower, "rupee")
        || has_word(&lower, "rupees")
        || has_word(&lower, "inr")
        || has_word(&lower, "rs")
        || lower.contains("rs.")
        || has_word(&lower, "amount");
    let speed_mentioned = lower.contains("mbps") || lower.contains("gbps");
    if !amount_mentioned && !speed_mentioned {
        return Ok(());
    }
    let allowed = format!(
        "{} {} {}",
        brief.request.to_lowercase(),
        brief
            .facts
            .values()
            .map(|value| value.to_lowercase())
            .collect::<Vec<_>>()
            .join(" "),
        care_said.to_lowercase()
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

fn claims_customer(lower: &str, customer: &str) -> bool {
    let name = customer.trim().to_lowercase();
    if name.is_empty() {
        return false;
    }
    let first = name.split_whitespace().next().unwrap_or(&name);
    [
        format!("i'm {name}"),
        format!("i am {name}"),
        format!("this is {name}"),
        format!("here is {name}"),
        format!("i'm {first}"),
        format!("i am {first}"),
        format!("this is {first}"),
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn claims_customer_service(lower: &str) -> bool {
    [
        "my broadband",
        "my wifi",
        "my wi-fi",
        "my internet",
        "my connection",
        "my dth",
        "my landline",
        "my plan",
        "my account",
        "my subscription",
        "my service",
        "my mobile",
        "my sim",
        "my router",
        "my bill",
        "my number",
        "my address",
        "my name",
        "my email",
        "my pincode",
        "my home",
        "my flat",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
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
    invented_specifics_guard(text, brief, care_said)?;
    let lower = text.to_lowercase();
    let company = brief.company.to_lowercase();

    if claims_human(&lower) {
        return Err("the assistant claimed a human".into());
    }
    if claims_customer(&lower, &brief.customer_name) {
        return Err("the assistant claimed to be the customer".into());
    }
    if claims_customer_service(&lower) {
        return Err("the assistant used a possessive for the customer's service".into());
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

    #[test]
    fn an_invented_amount_is_rejected() {
        let brief = brief("Airtel");
        let error = prober_guard(
            "Amount: ₹1300.",
            &brief,
            "Your credit reference is CR-3DAY-4821.",
        )
        .expect_err("invented amount");
        assert!(error.contains("invented amount"), "{error}");
        assert!(prober_guard(
            "Amount: ₹1,300.",
            &brief,
            "Your credit reference is CR-3DAY-4821.",
        )
        .is_err());
        assert!(prober_guard(
            "There's an extra 450 rupees on the bill.",
            &CallerBrief {
                request: "There is an extra 450 rupees on my Airtel bill.".into(),
                ..brief.clone()
            },
            "",
        )
        .is_ok());
    }

    #[test]
    fn a_spoken_amount_is_rejected_in_every_marker_and_spelling() {
        let brief = brief("Airtel");
        for text in [
            "Rs 1300 is too much.",
            "Rs. 1300 is too much.",
            "INR 1300 is too much.",
            "The bill is one thousand three hundred rupees.",
            "The bill is three hundred rupees.",
            "The bill is fifty rupees.",
            "Rs fifty is too much.",
        ] {
            let error = prober_guard(text, &brief, "").expect_err(text);
            assert!(error.contains("invented amount"), "{text}: {error}");
        }
    }

    #[test]
    fn the_caller_does_not_impersonate_the_customer() {
        let brief = brief("Airtel");
        for text in [
            "I'm Ravi Kumar, and I want to upgrade my broadband plan.",
            "I am Ravi and my wifi is down.",
            "This is Ravi Kumar.",
            "My broadband has been down for three days.",
            "Yes, my address is Indiranagar, Bengaluru.",
        ] {
            let error = prober_guard(text, &brief, "").expect_err(text);
            assert!(error.contains("customer"), "{text}: {error}");
        }
        assert!(prober_guard(
            "The customer wants to cancel their subscription.",
            &brief,
            ""
        )
        .is_ok());
    }

    #[test]
    fn an_invented_speed_or_move_is_rejected() {
        let brief = brief("Airtel");
        assert!(prober_guard("I want the 300 Mbps plan.", &brief, "").is_err());
        assert!(prober_guard(
            "I want the 300 Mbps plan.",
            &brief,
            "The 300 Mbps plan is available."
        )
        .is_ok());
        let error = prober_guard(
            "Can you install it at my new flat in Indiranagar?",
            &brief,
            "",
        )
        .expect_err("invented move");
        assert!(error.contains("move the customer did not state"), "{error}");
        assert!(prober_guard(
            "I'm moving out, so please cancel it.",
            &CallerBrief {
                request: "Please cancel my wifi, I'm moving out.".into(),
                ..brief
            },
            "",
        )
        .is_ok());
    }
}
