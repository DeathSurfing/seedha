use std::sync::OnceLock;

use chrono::{Datelike, Days, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Outcome {
    pub complaint_id: Option<String>,
    pub promised_at: Option<NaiveDate>,
    pub resolution: Option<String>,
    pub follow_up_at: Option<NaiveDate>,
}

pub fn extract_outcome(transcript: &str, now: NaiveDate) -> Outcome {
    Outcome {
        complaint_id: extract_complaint_id(transcript),
        promised_at: extract_promise_date(transcript, now),
        resolution: None,
        follow_up_at: None,
    }
}

fn extract_complaint_id(transcript: &str) -> Option<String> {
    let captures = complaint_id_re().captures(transcript)?;
    let id = captures.get(1)?.as_str();
    Some(id.to_uppercase())
}

fn extract_promise_date(transcript: &str, now: NaiveDate) -> Option<NaiveDate> {
    iso_date(transcript)
        .or_else(|| numeric_date(transcript))
        .or_else(|| day_month_name(transcript, now))
        .or_else(|| month_name_day(transcript, now))
        .or_else(|| relative_days(transcript, now))
        .or_else(|| relative_word(transcript, now))
}

fn iso_date(transcript: &str) -> Option<NaiveDate> {
    let captures = iso_date_re().captures(transcript)?;
    let year = captures.get(1)?.as_str().parse().ok()?;
    let month = captures.get(2)?.as_str().parse().ok()?;
    let day = captures.get(3)?.as_str().parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

fn numeric_date(transcript: &str) -> Option<NaiveDate> {
    let captures = numeric_date_re().captures(transcript)?;
    let day = captures.get(1)?.as_str().parse().ok()?;
    let month = captures.get(2)?.as_str().parse().ok()?;
    let year = captures.get(3)?.as_str().parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

fn day_month_name(transcript: &str, now: NaiveDate) -> Option<NaiveDate> {
    let captures = day_month_re().captures(transcript)?;
    let day = captures.get(1)?.as_str().parse().ok()?;
    let month = month_number(captures.get(2)?.as_str())?;
    let year = captures
        .get(3)
        .and_then(|value| value.as_str().parse().ok());
    build_date(day, month, year, now)
}

fn month_name_day(transcript: &str, now: NaiveDate) -> Option<NaiveDate> {
    let captures = month_day_re().captures(transcript)?;
    let month = month_number(captures.get(1)?.as_str())?;
    let day = captures.get(2)?.as_str().parse().ok()?;
    let year = captures
        .get(3)
        .and_then(|value| value.as_str().parse().ok());
    build_date(day, month, year, now)
}

fn relative_days(transcript: &str, now: NaiveDate) -> Option<NaiveDate> {
    let captures = relative_days_re().captures(transcript)?;
    let days: u64 = captures.get(1)?.as_str().parse().ok()?;
    now.checked_add_days(Days::new(days))
}

fn relative_word(transcript: &str, now: NaiveDate) -> Option<NaiveDate> {
    if next_week_re().is_match(transcript) {
        return now.checked_add_days(Days::new(7));
    }

    let captures = relative_word_re().captures(transcript)?;
    match captures.get(1)?.as_str().to_lowercase().as_str() {
        "today" => Some(now),
        "tomorrow" => now.checked_add_days(Days::new(1)),
        _ => None,
    }
}

fn build_date(day: u32, month: u32, year: Option<i32>, now: NaiveDate) -> Option<NaiveDate> {
    match year {
        Some(year) => NaiveDate::from_ymd_opt(year, month, day),
        None => {
            let candidate = NaiveDate::from_ymd_opt(now.year(), month, day)?;
            let year = if candidate < now {
                now.year() + 1
            } else {
                now.year()
            };
            NaiveDate::from_ymd_opt(year, month, day)
        }
    }
}

fn month_number(name: &str) -> Option<u32> {
    match name.get(..3)?.to_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

const MONTHS: &str = r"(?i)(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:tember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)";

fn complaint_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:complaint|reference|ticket|docket)[^.\n]{0,40}?\b([A-Za-z]{2,}[-/]?\d{3,}|\d{5,})\b",
        )
        .expect("valid complaint id regex")
    })
}

fn iso_date_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})\b").expect("valid iso date regex"))
}

fn numeric_date_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b(\d{1,2})[/-](\d{1,2})[/-](\d{4})\b").expect("valid numeric date regex")
    })
}

fn day_month_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"\b(\d{{1,2}})(?:st|nd|rd|th)?\s+{MONTHS}(?:\s+(\d{{4}}))?\b"
        ))
        .expect("valid day month regex")
    })
}

fn month_day_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"\b{MONTHS}\s+(\d{{1,2}})(?:st|nd|rd|th)?(?:,?\s+(\d{{4}}))?\b"
        ))
        .expect("valid month day regex")
    })
}

fn relative_days_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:within|in|after)\s+(\d{1,2})\s+(?:working\s+|business\s+)?days?\b")
            .expect("valid relative days regex")
    })
}

fn relative_word_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\b(today|tomorrow)\b").expect("valid relative word regex"))
}

fn next_week_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bnext\s+week\b").expect("valid next week regex"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 27).expect("fixed date")
    }

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
    }

    #[test]
    fn extracts_a_complaint_id_and_a_promise_date() {
        let outcome = extract_outcome(
            "Your complaint id is AIRTEL-4821. We will fix it by 29 November.",
            now(),
        );

        assert_eq!(outcome.complaint_id.as_deref(), Some("AIRTEL-4821"));
        assert_eq!(outcome.promised_at, Some(date(2026, 11, 29)));
        assert_eq!(outcome.resolution, None);
        assert_eq!(outcome.follow_up_at, None);
    }

    #[test]
    fn extracts_a_complaint_id_after_a_raised_complaint() {
        let outcome = extract_outcome(
            "Your complaint has been raised with ID AIRTEL-4821, and our engineer will visit you on 29 November.",
            now(),
        );

        assert_eq!(outcome.complaint_id.as_deref(), Some("AIRTEL-4821"));
        assert_eq!(outcome.promised_at, Some(date(2026, 11, 29)));
    }

    #[test]
    fn extracts_a_reference_number() {
        let outcome = extract_outcome("The reference number is 44556677.", now());

        assert_eq!(outcome.complaint_id.as_deref(), Some("44556677"));
    }

    #[test]
    fn normalizes_a_lowercase_complaint_id() {
        let outcome = extract_outcome("complaint airtel-4821", now());

        assert_eq!(outcome.complaint_id.as_deref(), Some("AIRTEL-4821"));
    }

    #[test]
    fn parses_a_numeric_indian_date() {
        let outcome = extract_outcome("The engineer will visit by 05/12/2026.", now());

        assert_eq!(outcome.promised_at, Some(date(2026, 12, 5)));
    }

    #[test]
    fn parses_a_month_first_date() {
        let outcome = extract_outcome("The fix is promised for November 29, 2026.", now());

        assert_eq!(outcome.promised_at, Some(date(2026, 11, 29)));
    }

    #[test]
    fn parses_an_iso_date() {
        let outcome = extract_outcome("Promised by 2026-12-05.", now());

        assert_eq!(outcome.promised_at, Some(date(2026, 12, 5)));
    }

    #[test]
    fn rolls_an_omitted_year_forward() {
        let outcome = extract_outcome("Promised by 5 January.", date(2026, 12, 20));

        assert_eq!(outcome.promised_at, Some(date(2027, 1, 5)));
    }

    #[test]
    fn parses_a_relative_promise() {
        let outcome = extract_outcome("The engineer will arrive within 2 days.", now());

        assert_eq!(outcome.promised_at, Some(date(2026, 11, 29)));
    }

    #[test]
    fn parses_tomorrow() {
        let outcome = extract_outcome("Someone will call tomorrow.", now());

        assert_eq!(outcome.promised_at, Some(date(2026, 11, 28)));
    }

    #[test]
    fn returns_none_without_evidence() {
        let outcome = extract_outcome("Thank you for calling.", now());

        assert_eq!(outcome, Outcome::default());
    }
}
