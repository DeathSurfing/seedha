use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DemoEvent {
    Started {
        company: String,
        issue: String,
        model: String,
    },
    LegOpened {
        leg: String,
        department: String,
        channel: String,
        expected_wait_s: u32,
    },
    Prompt {
        leg: String,
        text: String,
        options: Vec<OptionView>,
        #[serde(skip_serializing_if = "Option::is_none")]
        audio: Option<AudioView>,
    },
    Thinking {
        leg: String,
        note: String,
    },
    Decision {
        leg: String,
        action: String,
        digit: Option<String>,
        assessment: String,
        plan: Vec<String>,
        confidence: f32,
        source: String,
        latency_ms: u32,
    },
    Holding {
        leg: String,
        seconds: u32,
        note: String,
    },
    Speech {
        leg: String,
        speaker: String,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        ms: u64,
        source: String,
        latency_ms: u32,
    },
    Tool {
        leg: String,
        agent: String,
        name: String,
        args: String,
        result: String,
    },
    Human {
        leg: String,
        text: String,
    },
    Verified {
        leg: String,
        department: String,
    },
    Cancelled {
        leg: String,
        reason: String,
    },
    Bridged {
        leg: String,
        phone: String,
        brief: String,
    },
    Outcome {
        complaint_id: String,
        promised: String,
        follow_up: String,
        user_wait_s: u32,
        transfers: u32,
    },
    Finished,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioView {
    pub url: String,
    pub ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OptionView {
    pub digit: String,
    pub label: String,
}

impl OptionView {
    pub fn new(digit: char, label: &str) -> Self {
        Self {
            digit: digit.to_string(),
            label: label.to_string(),
        }
    }
}
