use crate::agent::decision::{Field, TurnKind};
use crate::human::is_live_greeting;
use crate::menu::parse;

const HOLD_MUSIC_MIN: f32 = 0.6;
const HOLD_SPEECH_MAX: f32 = 0.3;
const DEAD_SPEECH_MAX: f32 = 0.1;

const VOICEMAIL_MARKERS: &[&str] = &[
    "leave a message",
    "leave your message",
    "voicemail",
    "voice mail",
    "after the beep",
    "after the tone",
    "at the tone",
    "record your message",
    "record your name",
    "mailbox",
    "not available right now",
    "unable to take your call",
];

const CONFIRMATION_MARKERS: &[&str] = &[
    "is that correct",
    "is this correct",
    "can you confirm",
    "please confirm",
    "do you confirm",
    "am i speaking with",
    "am i talking to",
    "may i confirm",
    "shall i proceed",
    "should i proceed",
    "say yes or no",
    "press 1 to confirm",
    "press 2 to cancel",
    "do you want to proceed",
];

pub trait TurnClassifier {
    fn classify(&self, transcript: &str, speech: f32, music: f32) -> TurnKind;
}

/// The hand-authored level path kept for the recorded trace tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct HandAuthoredLevels;

impl TurnClassifier for HandAuthoredLevels {
    fn classify(&self, transcript: &str, speech: f32, music: f32) -> TurnKind {
        classify(transcript, speech, music)
    }
}

pub fn classify(transcript: &str, speech: f32, music: f32) -> TurnKind {
    let text = transcript.trim();
    let lowered = text.to_lowercase();

    if music >= HOLD_MUSIC_MIN && speech <= HOLD_SPEECH_MAX {
        return TurnKind::Hold;
    }

    if speech <= DEAD_SPEECH_MAX && !text.chars().any(char::is_alphanumeric) {
        return TurnKind::Dead;
    }

    if contains_any(&lowered, VOICEMAIL_MARKERS) {
        return TurnKind::Voicemail;
    }

    if is_live_greeting(&lowered) {
        return TurnKind::Human;
    }

    if let Some(field) = requested_field(&lowered) {
        return TurnKind::DataRequest { field };
    }

    if parse(text).items.len() >= 2 {
        return TurnKind::Menu;
    }

    if contains_any(&lowered, CONFIRMATION_MARKERS) {
        return TurnKind::Confirmation;
    }

    if is_dead_text(&lowered) {
        return TurnKind::Dead;
    }

    TurnKind::Unknown
}

fn requested_field(text: &str) -> Option<Field> {
    if contains_any(
        text,
        &["otp", "one time password", "one-time password", "ओटीपी"],
    ) {
        return Some(Field::Otp);
    }

    if contains_any(
        text,
        &[
            "last four",
            "last 4",
            "last four digits",
            "आखिरी चार",
            "अंतिम चार",
        ],
    ) {
        return Some(Field::AccountLast4);
    }

    if contains_any(
        text,
        &[
            "date of birth",
            "birth date",
            " dob",
            "जन्म तिथि",
            "जन्म दिनांक",
        ],
    ) {
        return Some(Field::Dob);
    }

    if contains_any(
        text,
        &["pincode", "pin code", "postal code", "zip code", "पिन कोड"],
    ) {
        return Some(Field::Pincode);
    }

    if contains_any(
        text,
        &[
            "complaint id",
            "complaint number",
            "complaint no",
            "ticket number",
            "ticket id",
            "reference number",
            "docket",
            "शिकायत संख्या",
            "शिकायत आईडी",
        ],
    ) {
        return Some(Field::ComplaintId);
    }

    if contains_any(
        text,
        &[
            "account number",
            "account no",
            "customer id",
            "customer number",
            "खाता संख्या",
        ],
    ) {
        return Some(Field::AccountNumber);
    }

    if contains_any(text, &["your name", "full name", "spell your name"]) {
        return Some(Field::Name);
    }

    None
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn is_dead_text(text: &str) -> bool {
    let stripped = text.trim_matches(|ch: char| !ch.is_alphanumeric());
    matches!(
        stripped,
        "beep" | "beep beep" | "beeper" | "dead air" | "silence"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hand_authored_path_is_a_trait_implementation() {
        let classifier = HandAuthoredLevels;
        assert!(matches!(
            classifier.classify("For billing press 1. For broadband press 2.", 1.0, 0.0),
            TurnKind::Menu
        ));
        assert!(matches!(
            classifier.classify("Hello, this is Priya. How can I help you?", 1.0, 0.0),
            TurnKind::Human
        ));
        assert!(matches!(
            classifier.classify("Your call is important. Please continue to hold.", 0.1, 0.9),
            TurnKind::Hold
        ));
    }
}
