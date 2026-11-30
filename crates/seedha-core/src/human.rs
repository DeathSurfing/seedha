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
];

const WEAK_GREETINGS: &[&str] = &[
    "hello",
    "namaste",
    "good morning",
    "good afternoon",
    "good evening",
    "thank you for calling",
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
}
