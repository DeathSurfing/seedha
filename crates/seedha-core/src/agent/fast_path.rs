use std::collections::BTreeSet;

use crate::agent::decision::Decision;
use crate::menu::{Menu, MenuItem};

const MIN_TOP_SCORE: f32 = 0.85;
const MIN_MARGIN: f32 = 0.3;

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "for", "of", "on", "or", "please", "press", "the", "to", "with", "you",
    "your",
];

pub fn fast_path(goal: &str, menu: &Menu, seen: &BTreeSet<String>) -> Option<Decision> {
    if menu.items.is_empty() || seen.contains(&menu.fingerprint()) {
        return None;
    }

    let goal_terms = keywords(goal);
    let mut scored: Vec<(f32, &MenuItem)> = menu
        .items
        .iter()
        .map(|item| (score(&item.label, &goal_terms), item))
        .collect();
    scored.sort_by(|left, right| right.0.total_cmp(&left.0));

    let (top_score, top_item) = *scored.first()?;
    let second_score = scored.get(1).map(|(score, _)| *score).unwrap_or(0.0);

    if top_score < MIN_TOP_SCORE || top_score - second_score < MIN_MARGIN {
        return None;
    }

    Some(Decision::Press {
        digit: top_item.digit,
        confidence: top_score,
        reason: format!("fast path: {}", top_item.label),
    })
}

fn score(label: &str, goal_terms: &BTreeSet<String>) -> f32 {
    let label_terms = keywords(label);
    if label_terms.is_empty() {
        return 0.0;
    }

    let matched = label_terms
        .iter()
        .filter(|term| goal_terms.contains(*term))
        .count();

    matched as f32 / label_terms.len() as f32
}

fn keywords(text: &str) -> BTreeSet<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(|token| normalize(&token.to_lowercase()))
        .filter(|token| !STOPWORDS.contains(&token.as_str()))
        .collect()
}

fn normalize(token: &str) -> String {
    if token.len() > 3 && !token.ends_with("ss") {
        token.strip_suffix('s').unwrap_or(token).to_string()
    } else {
        token.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::parse;

    fn unseen() -> BTreeSet<String> {
        BTreeSet::new()
    }

    #[test]
    fn a_clear_menu_match_skips_the_model() {
        let menu = parse("For mobile press 1. For broadband technical support press 2.");

        let decision = fast_path("reach broadband technical support", &menu, &unseen());

        assert_eq!(
            decision,
            Some(Decision::Press {
                digit: '2',
                confidence: 1.0,
                reason: "fast path: broadband technical support".into(),
            })
        );
    }

    #[test]
    fn a_close_second_match_needs_the_model() {
        let menu = parse("For broadband support press 1. For technical support press 2.");

        let decision = fast_path("reach broadband technical support", &menu, &unseen());

        assert_eq!(decision, None);
    }

    #[test]
    fn a_weak_match_needs_the_model() {
        let menu = parse("For cards press 1. For loans press 2.");

        let decision = fast_path("a refund for a failed transaction", &menu, &unseen());

        assert_eq!(decision, None);
    }

    #[test]
    fn a_low_top_score_needs_the_model() {
        let menu = parse("For broadband plans press 1. For billing press 2.");

        let decision = fast_path("reach broadband technical support", &menu, &unseen());

        assert_eq!(decision, None);
    }

    #[test]
    fn a_seen_fingerprint_needs_the_model() {
        let menu = parse("For mobile press 1. For broadband technical support press 2.");
        let mut seen = BTreeSet::new();
        seen.insert(menu.fingerprint());

        let decision = fast_path("reach broadband technical support", &menu, &seen);

        assert_eq!(decision, None);
    }

    #[test]
    fn a_margin_over_three_tenths_is_enough() {
        let menu = parse("For billing press 1. For billing support press 2.");

        let decision = fast_path("billing", &menu, &unseen());

        assert_eq!(
            decision,
            Some(Decision::Press {
                digit: '1',
                confidence: 1.0,
                reason: "fast path: billing".into(),
            })
        );
    }

    #[test]
    fn plural_labels_match_singular_goals() {
        let menu = parse("For complaint press 1. For billing press 2.");

        let decision = fast_path("register a complaint", &menu, &unseen());

        assert_eq!(
            decision,
            Some(Decision::Press {
                digit: '1',
                confidence: 1.0,
                reason: "fast path: complaint".into(),
            })
        );
    }

    #[test]
    fn an_empty_menu_has_no_fast_path() {
        let menu = parse("Please continue to hold.");

        let decision = fast_path("reach broadband technical support", &menu, &unseen());

        assert_eq!(decision, None);
    }
}
