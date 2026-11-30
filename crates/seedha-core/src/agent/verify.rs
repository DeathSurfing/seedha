use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verification {
    Confirmed,
    Rejected,
    Unclear,
}

const NEGATIVE_WORDS: &[&str] = &["no", "wrong", "not", "different", "transfer"];
const POSITIVE_WORDS: &[&str] = &["yes", "yeah", "speaking", "correct"];
const DEPARTMENT_WORDS: &[&str] = &[
    "billing",
    "sales",
    "retention",
    "complaints",
    "accounts",
    "collections",
    "care",
    "support",
    "service",
    "technical",
    "broadband",
    "mobile",
    "dth",
    "sim",
    "prepaid",
    "postpaid",
    "escalations",
    "nodal",
];

pub fn classify_department_reply(reply: &str, target_department: &str) -> Verification {
    let text = reply.to_lowercase();
    let words = tokenize(&text);

    if words.is_empty() {
        return Verification::Unclear;
    }

    if words
        .iter()
        .any(|word| NEGATIVE_WORDS.contains(&word.as_str()))
    {
        return Verification::Rejected;
    }

    if text.contains("hold on") {
        return Verification::Unclear;
    }

    let target_words: BTreeSet<String> = tokenize(target_department)
        .into_iter()
        .filter(|word| word.len() >= 3)
        .collect();

    if words.iter().any(|word| target_words.contains(word)) {
        return Verification::Confirmed;
    }

    if words
        .iter()
        .any(|word| DEPARTMENT_WORDS.contains(&word.as_str()))
    {
        return Verification::Rejected;
    }

    if words
        .iter()
        .any(|word| POSITIVE_WORDS.contains(&word.as_str()))
        || text.contains("this is")
        || text.contains("right team")
    {
        return Verification::Confirmed;
    }

    Verification::Unclear
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_yes_confirms_the_department() {
        assert_eq!(
            classify_department_reply("Yes, speaking.", "broadband technical"),
            Verification::Confirmed
        );
    }

    #[test]
    fn a_clear_no_rejects_the_department() {
        assert_eq!(
            classify_department_reply("No, this is billing.", "broadband technical"),
            Verification::Rejected
        );
    }

    #[test]
    fn an_unrelated_reply_is_unclear() {
        assert_eq!(
            classify_department_reply("Could you repeat that?", "broadband technical"),
            Verification::Unclear
        );
    }

    #[test]
    fn another_department_is_rejected() {
        assert_eq!(
            classify_department_reply("This is the billing team.", "broadband technical"),
            Verification::Rejected
        );
    }

    #[test]
    fn the_target_department_name_confirms_without_a_yes() {
        assert_eq!(
            classify_department_reply(
                "Yes, this is Priya from broadband technical. How can I help?",
                "broadband technical"
            ),
            Verification::Confirmed
        );
    }

    #[test]
    fn hold_on_and_an_empty_reply_are_unclear() {
        assert_eq!(
            classify_department_reply("Hold on, let me check.", "broadband technical"),
            Verification::Unclear
        );
        assert_eq!(
            classify_department_reply("", "broadband technical"),
            Verification::Unclear
        );
    }
}
