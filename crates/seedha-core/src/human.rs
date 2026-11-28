use seedha_line_protocol::ConnectedKind;

const STRONG_GREETINGS: &[&str] = &[
    "how can i help",
    "how may i help",
    "may i help",
    "who am i speaking",
    "may i have your",
    "you're speaking with",
    "you are speaking with",
    "this is priya",
    "this is rahul",
    "this is amit",
    "this is suresh",
    "this is neha",
];

const WEAK_GREETINGS: &[&str] = &[
    "hello",
    "namaste",
    "good morning",
    "good afternoon",
    "good evening",
    "thank you for calling",
];

const AI_DISCLOSURES: &[&str] = &[
    "ai assistant",
    "an ai",
    "i'm an ai",
    "i am an ai",
    "virtual assistant",
    "automated assistant",
    "not a human",
    "not human",
    "language model",
    "chatbot",
];

const DEPARTMENT_WORDS: &[&str] = &[
    "billing",
    "retention",
    "technical",
    "support",
    "front office",
    "customer care",
    "broadband",
];

const RECORDED_MARKERS: &[&str] = &[
    "your call is important",
    "please continue to hold",
    "please stay on the line",
    "all our agents are",
    "please press",
    "press 1",
    "press 2",
    "press 3",
    "press 0",
    "menu",
];

#[derive(Debug, Clone)]
pub struct HumanDetector {
    threshold: f32,
    required_hits: u8,
    hits: u8,
}

impl Default for HumanDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl HumanDetector {
    pub fn new() -> Self {
        Self {
            threshold: 0.8,
            required_hits: 2,
            hits: 0,
        }
    }

    pub fn score(&self, text: &str, speech: f32, music: f32) -> f32 {
        let lowered = text.to_lowercase();
        if discloses_ai(&lowered) {
            return 0.0;
        }

        let mut value = 0.5 * speech + 0.2 * (1.0 - music);

        if contains_any(&lowered, STRONG_GREETINGS) {
            value += 0.3;
        } else if contains_any(&lowered, WEAK_GREETINGS) {
            value += 0.15;
        }

        if contains_any(&lowered, RECORDED_MARKERS) {
            value -= 0.35;
        }

        value.clamp(0.0, 1.0)
    }

    pub fn observe(&mut self, text: &str, speech: f32, music: f32) -> bool {
        if self.score(text, speech, music) >= self.threshold {
            self.hits = self.hits.saturating_add(1);
        } else {
            self.hits = 0;
        }

        self.hits >= self.required_hits
    }

    /// Classifies a live greeting transcript into the connected kind.
    ///
    /// Audio alone cannot separate a person from a cloned TTS voice, so the
    /// signal is the greeting's own disclosure and shape. An AI disclosure is a
    /// veto. A name plus a department with no disclosure reads as a person.
    pub fn observe_connect(
        &mut self,
        text: &str,
        _speech: f32,
        _music: f32,
    ) -> Option<ConnectedKind> {
        let lowered = text.to_lowercase();
        if lowered.trim().is_empty() || contains_any(&lowered, RECORDED_MARKERS) {
            return None;
        }
        if discloses_ai(&lowered) {
            return Some(ConnectedKind::Ai);
        }
        if looks_human(&lowered) {
            return Some(ConnectedKind::Human);
        }
        Some(ConnectedKind::Ai)
    }
}

fn discloses_ai(text: &str) -> bool {
    AI_DISCLOSURES.iter().any(|marker| text.contains(marker))
}

fn looks_human(text: &str) -> bool {
    let introduces =
        text.contains("this is ") || text.contains("i'm ") || text.contains("my name is ");
    let named = ["suresh", "priya", "neha", "rahul", "amit"]
        .iter()
        .any(|name| text.contains(name));
    (introduces || named)
        && DEPARTMENT_WORDS
            .iter()
            .any(|department| text.contains(department))
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

pub fn is_live_greeting(text: &str) -> bool {
    let lowered = text.to_lowercase();
    contains_any(&lowered, STRONG_GREETINGS) || contains_any(&lowered, WEAK_GREETINGS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_live_greetings_transfer() {
        let mut detector = HumanDetector::new();
        assert!(!detector.observe("Hello, this is Priya. How can I help you?", 1.0, 0.0));
        assert!(detector.observe("Yes, speaking. How can I help?", 1.0, 0.0));
    }

    #[test]
    fn recorded_hold_message_never_transfers() {
        let mut detector = HumanDetector::new();
        for _ in 0..4 {
            assert!(!detector.observe(
                "Your call is important to us. Please continue to hold.",
                1.0,
                0.2
            ));
        }
    }

    #[test]
    fn menu_text_never_transfers() {
        let mut detector = HumanDetector::new();
        assert!(!detector.observe("For cards press 1. For loans press 2.", 1.0, 0.0));
        assert!(!detector.observe("For cards press 1. For loans press 2.", 1.0, 0.0));
    }

    #[test]
    fn silence_scores_low() {
        let detector = HumanDetector::new();
        assert!(detector.score("", 0.0, 0.0) < 0.3);
    }

    #[test]
    fn one_greeting_is_not_enough() {
        let mut detector = HumanDetector::new();
        assert!(!detector.observe("Hello?", 1.0, 0.0));
    }

    #[test]
    fn an_ai_disclosure_is_a_veto_even_with_a_strong_greeting() {
        let mut detector = HumanDetector::new();
        let kind = detector.observe_connect(
            "Hello, I'm Neha from Airtel front office. I'm an AI assistant. How can I help?",
            1.0,
            0.0,
        );
        assert_eq!(kind, Some(ConnectedKind::Ai));
        assert_eq!(detector.score("I'm an AI assistant.", 1.0, 0.0), 0.0);
    }

    #[test]
    fn a_human_greeting_with_a_department_and_a_disfluency_is_human() {
        let mut detector = HumanDetector::new();
        let kind = detector.observe_connect(
            "Hi, this is Suresh from billing and retention. Uh, let me pull that up.",
            1.0,
            0.0,
        );
        assert_eq!(kind, Some(ConnectedKind::Human));
    }

    #[test]
    fn a_recorded_menu_is_not_a_connected_kind() {
        let mut detector = HumanDetector::new();
        assert_eq!(
            detector.observe_connect("For billing press 1. For broadband press 2.", 1.0, 0.0),
            None
        );
    }

    #[test]
    fn a_greeting_with_no_name_or_department_defaults_to_ai() {
        let mut detector = HumanDetector::new();
        assert_eq!(
            detector.observe_connect("Hello?", 1.0, 0.0),
            Some(ConnectedKind::Ai)
        );
    }
}
