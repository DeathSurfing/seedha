use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuItem {
    pub digit: char,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Menu {
    pub prompt: String,
    pub items: Vec<MenuItem>,
}

impl Menu {
    pub fn has(&self, digit: char) -> bool {
        self.items.iter().any(|item| item.digit == digit)
    }

    pub fn digits(&self) -> Vec<char> {
        self.items.iter().map(|item| item.digit).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn fingerprint(&self) -> String {
        let mut prompt = String::new();
        for ch in self.prompt.to_lowercase().chars() {
            if ch.is_alphanumeric() {
                prompt.push(ch);
            } else if !prompt.ends_with(' ') {
                prompt.push(' ');
            }
        }

        let mut digits: Vec<char> = self.items.iter().map(|item| item.digit).collect();
        digits.sort_unstable();

        format!(
            "{}|{}",
            prompt.trim(),
            digits.into_iter().collect::<String>()
        )
    }
}

struct Pattern {
    re: Regex,
    digit_group: usize,
    label_group: usize,
}

fn patterns() -> &'static [Pattern] {
    static PATTERNS: OnceLock<Vec<Pattern>> = OnceLock::new();

    PATTERNS.get_or_init(|| {
        vec![
            Pattern {
                re: Regex::new(r"(?i)(?:for|to)\s+([^.;,]+?)\s+(?:press|dial|choose)\s+(\d)")
                    .expect("valid regex"),
                digit_group: 2,
                label_group: 1,
            },
            Pattern {
                re: Regex::new(r"(?i)(?:press|dial|choose)\s+(\d)\s+(?:for|to)\s+([^.;,]+)")
                    .expect("valid regex"),
                digit_group: 1,
                label_group: 2,
            },
            Pattern {
                re: Regex::new(r"(?i)(\d)\s+for\s+([^.;,]+)").expect("valid regex"),
                digit_group: 1,
                label_group: 2,
            },
            Pattern {
                re: Regex::new(r"([^.;,]+?)\s*(?:ke liye|के लिए)\s*(\d)").expect("valid regex"),
                digit_group: 2,
                label_group: 1,
            },
            Pattern {
                re: Regex::new(r"(\d)\s*(?:dabayein|dabaaye|दबाएं|दबायें)").expect("valid regex"),
                digit_group: 1,
                label_group: 0,
            },
        ]
    })
}

pub fn parse(prompt: &str) -> Menu {
    let normalized = normalize(prompt);
    let mut items: Vec<MenuItem> = Vec::new();

    for pattern in patterns() {
        for captures in pattern.re.captures_iter(&normalized) {
            let Some(digit) = captures[pattern.digit_group].chars().next() else {
                continue;
            };
            if !digit.is_ascii_digit() {
                continue;
            }

            let label = if pattern.label_group == 0 {
                format!("option {digit}")
            } else {
                clean_label(&captures[pattern.label_group])
            };

            if label.is_empty() || items.iter().any(|item| item.digit == digit) {
                continue;
            }

            items.push(MenuItem { digit, label });
        }
    }

    items.sort_by_key(|item| item.digit);

    Menu {
        prompt: prompt.to_string(),
        items,
    }
}

fn clean_label(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c == '.' || c == ',' || c == ' ')
        .to_string()
}

fn normalize(text: &str) -> String {
    let mapped: String = text
        .chars()
        .map(|c| match c {
            '०' => '0',
            '१' => '1',
            '२' => '2',
            '३' => '3',
            '४' => '4',
            '५' => '5',
            '६' => '6',
            '७' => '7',
            '८' => '8',
            '९' => '9',
            other => other,
        })
        .collect();

    static WORDS: OnceLock<Regex> = OnceLock::new();
    let words = WORDS.get_or_init(|| {
        Regex::new(r"(?i)\b(zero|one|two|three|four|five|six|seven|eight|nine)\b")
            .expect("valid regex")
    });

    words
        .replace_all(&mapped, |captures: &regex::Captures| {
            match captures[1].to_lowercase().as_str() {
                "zero" => "0".to_string(),
                "one" => "1".to_string(),
                "two" => "2".to_string(),
                "three" => "3".to_string(),
                "four" => "4".to_string(),
                "five" => "5".to_string(),
                "six" => "6".to_string(),
                "seven" => "7".to_string(),
                "eight" => "8".to_string(),
                "nine" => "9".to_string(),
                other => other.to_string(),
            }
        })
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_label_before_press() {
        let menu = parse("For cards press 1. For loans press 2. For complaints press 3.");
        assert_eq!(menu.digits(), vec!['1', '2', '3']);
        assert_eq!(menu.items[0].label, "cards");
        assert_eq!(menu.items[2].label, "complaints");
    }

    #[test]
    fn parses_press_before_label() {
        let menu = parse("Press 1 for billing. Press 2 for technical support.");
        assert_eq!(menu.digits(), vec!['1', '2']);
        assert_eq!(menu.items[1].label, "technical support");
    }

    #[test]
    fn parses_digit_for_label() {
        let menu = parse("1 for billing, 2 for technical support.");
        assert_eq!(menu.digits(), vec!['1', '2']);
        assert_eq!(menu.items[1].label, "technical support");
    }

    #[test]
    fn parses_hindi_label_first() {
        let menu = parse("बिल के लिए 1 दबाएं. तकनीकी के लिए 2 दबाएं.");
        assert_eq!(menu.digits(), vec!['1', '2']);
        assert_eq!(menu.items[0].label, "बिल");
    }

    #[test]
    fn normalizes_devanagari_digits() {
        let menu = parse("For cards press १. For loans press २.");
        assert_eq!(menu.digits(), vec!['1', '2']);
    }

    #[test]
    fn normalizes_number_words() {
        let menu = parse("For cards press one. For loans press two.");
        assert_eq!(menu.digits(), vec!['1', '2']);
    }

    #[test]
    fn has_matches_only_parsed_digits() {
        let menu = parse("Press 1 for billing.");
        assert!(menu.has('1'));
        assert!(!menu.has('9'));
    }

    #[test]
    fn no_menu_is_empty() {
        let menu = parse("Please continue to hold. Your call is important to us.");
        assert!(menu.is_empty());
    }
}
