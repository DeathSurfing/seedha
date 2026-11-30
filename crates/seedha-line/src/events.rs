//! Events the privileged demo observer receives.

use seedha_line_protocol::LineState;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiEvent {
    Started {
        company: String,
        issue: String,
        model: String,
        plan: String,
        department: String,
        source: String,
        assessment: String,
        latency_ms: u32,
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
        at_ms: u64,
        far_end: bool,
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
        name: String,
        department: String,
        text: String,
    },
    Transfer {
        from: String,
        to: String,
        department: String,
        wait_s: u32,
        note: String,
        hold_offset_ms: u64,
        silent: bool,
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
        label: String,
        reference: String,
        extra_label: String,
        extra_reference: String,
        detail: String,
        follow_up: String,
        user_wait_s: u32,
        transfers: u32,
        verified: Vec<String>,
    },
    Line {
        state: LineState,
        at_ms: u64,
        since_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Interrupt {
        at_ms: u64,
        remaining_ms: u64,
        reason: String,
    },
    Reprompt {
        at_ms: u64,
        text: String,
    },
    Detector {
        enabled: bool,
        ok: bool,
        model: String,
        license: String,
        url: String,
    },
    Ended {
        at_ms: u64,
        reason: String,
        text: String,
    },
    Error {
        message: String,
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
