//! The only types the caller and care agents share.
//!
//! The protocol carries speech, the other side's transcript, line state, and a
//! turn grant. It has no field for a prompt, a tool, a model, or a future line.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_LINE_URL: &str = "http://127.0.0.1:8080";
pub const OBSERVER_HEADER: &str = "x-observer-token";
pub const AGENT_HEADER: &str = "x-line-token";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    Caller,
    Care,
}

impl AgentRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Caller => "caller",
            Self::Care => "care",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineState {
    Ivr,
    Transferring,
    Hold,
    OtherSpeaking,
    Listening,
    Waiting,
    YourTurn,
    Speaking,
    AiConnected,
    HumanConnected,
    Ended,
}

impl LineState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ivr => "IVR",
            Self::Transferring => "TRANSFERRING",
            Self::Hold => "HOLD",
            Self::OtherSpeaking => "OTHER SPEAKING",
            Self::Listening => "LISTENING",
            Self::Waiting => "WAITING",
            Self::YourTurn => "YOUR TURN",
            Self::Speaking => "SPEAKING",
            Self::AiConnected => "AI CONNECTED",
            Self::HumanConnected => "HUMAN CONNECTED",
            Self::Ended => "ENDED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectedKind {
    Ai,
    Human,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    Caller,
    Care,
    Ivr,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnReason {
    Connect,
    Reply,
    Reprompt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnContext {
    pub state: LineState,
    pub connected: Option<ConnectedKind>,
    pub hold_ms: u64,
    pub far_end_speech_end_ms: u64,
    pub gap_ms: u64,
    pub reason: TurnReason,
}

/// What the caller is allowed to know: the customer's request, the customer's
/// own facts, the desired outcome, and hashes of the references to verify. The
/// care plan (names, departments, tools, flow order, and expected statuses) is
/// deliberately absent, and there is no plan-authored opening line: the caller
/// states the request from the customer's own words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallerBrief {
    pub request: String,
    pub company: String,
    pub goal: String,
    pub customer_name: String,
    pub facts: BTreeMap<String, String>,
    pub checks: Vec<ReferenceCheck>,
}

/// A reference the caller may verify after hearing it. Only the FNV-1a hash
/// travels to the caller, so the caller cannot speak an ID it never heard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceCheck {
    pub kind: String,
    pub hash: u64,
    pub pair_hash: Option<u64>,
}

/// The role the line casts for one leg. The line owns the route and the role
/// choice; the care process acts the role from this brief.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleBrief {
    pub key: String,
    pub name: String,
    pub department: String,
    pub voice: String,
    pub human: bool,
    pub persona: String,
    pub task: String,
    pub greeting: String,
    pub tools: Vec<ToolPlan>,
    pub facts: BTreeMap<String, String>,
    pub reference_tools: BTreeMap<String, String>,
    pub transfer_to: Option<String>,
    /// The hold the line plays before this role joins. The first leg connects
    /// after the initial queue hold, so its value is ignored there.
    pub wait_s: u32,
}

/// One tool the role may use, the gates that must hold before it is offered,
/// static arguments, and the words that let the line execute the action from a
/// spoken line when the model omits the tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolPlan {
    pub name: String,
    pub requires: Vec<ToolGate>,
    pub args: BTreeMap<String, String>,
    pub say: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolGate {
    Always,
    Mobile,
    Agreement,
    CallerTurn {
        min: usize,
    },
    After {
        tool: String,
    },
    CallerSays {
        words: Vec<String>,
    },
    /// The role must have spoken the named plan fact in an accepted line.
    Spoken {
        fact: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LineEvent {
    Welcome {
        protocol: u32,
        call_id: String,
        role: AgentRole,
        token: String,
        started_ms: u64,
    },
    /// Delivered only to the caller. The care side never receives this event.
    Request {
        brief: CallerBrief,
    },
    State {
        at_ms: u64,
        since_ms: u64,
        state: LineState,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Transcript {
        at_ms: u64,
        speaker: Speaker,
        text: String,
    },
    Turn {
        at_ms: u64,
        context: TurnContext,
    },
    Connect {
        at_ms: u64,
        role: RoleBrief,
        brief: String,
    },
    Transfer {
        at_ms: u64,
        from: String,
        to: String,
        department: String,
        wait_s: u32,
    },
    Interrupt {
        at_ms: u64,
        reason: String,
    },
    Ended {
        at_ms: u64,
        reason: String,
    },
    Error {
        at_ms: u64,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentCommand {
    Say {
        text: String,
        audio_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_b64: Option<String>,
        #[serde(default = "one")]
        final_segment: bool,
        #[serde(default)]
        source: String,
        #[serde(default)]
        latency_ms: u32,
    },
    Transfer {
        department: String,
        reason: String,
    },
    Telemetry {
        agent: String,
        kind: String,
        name: String,
        args: String,
        result: String,
        #[serde(default)]
        data: serde_json::Value,
    },
    Leave,
}

const fn one() -> bool {
    true
}

pub fn encode_audio(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn decode_audio(text: &str) -> Result<Vec<u8>, base64::DecodeError> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(text)
}

/// The line log is a closed schema. Anything outside this list is a protocol
/// violation, not an extension point.
pub const LINE_LOG_KINDS: &[&str] = &[
    "audio",
    "transcript",
    "dtmf",
    "state",
    "connect",
    "turn",
    "interrupt",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_event_round_trips() {
        let events = vec![
            LineEvent::Welcome {
                protocol: PROTOCOL_VERSION,
                call_id: "call-1".into(),
                role: AgentRole::Caller,
                token: "tok".into(),
                started_ms: 0,
            },
            LineEvent::Request {
                brief: CallerBrief {
                    request: "the broadband is down".into(),
                    company: "Airtel".into(),
                    goal: "get it fixed".into(),
                    customer_name: "Ravi Kumar".into(),
                    facts: BTreeMap::new(),
                    checks: Vec::new(),
                },
            },
            LineEvent::State {
                at_ms: 10,
                since_ms: 5,
                state: LineState::Hold,
                detail: Some("music".into()),
            },
            LineEvent::Transcript {
                at_ms: 20,
                speaker: Speaker::Care,
                text: "hello".into(),
            },
            LineEvent::Turn {
                at_ms: 30,
                context: TurnContext {
                    state: LineState::YourTurn,
                    connected: Some(ConnectedKind::Human),
                    hold_ms: 90_000,
                    far_end_speech_end_ms: 29_000,
                    gap_ms: 1_000,
                    reason: TurnReason::Reply,
                },
            },
            LineEvent::Connect {
                at_ms: 40,
                role: RoleBrief {
                    key: "technical".into(),
                    name: "Priya".into(),
                    department: "Airtel broadband technical".into(),
                    voice: "priya".into(),
                    human: false,
                    persona: "a broadband technician".into(),
                    task: "fix the line".into(),
                    greeting: "Hello.".into(),
                    tools: Vec::new(),
                    facts: BTreeMap::new(),
                    reference_tools: BTreeMap::new(),
                    transfer_to: None,
                    wait_s: 0,
                },
                brief: "the caller said the line is down".into(),
            },
            LineEvent::Transfer {
                at_ms: 50,
                from: "Neha".into(),
                to: "Priya".into(),
                department: "broadband technical".into(),
                wait_s: 30,
            },
            LineEvent::Interrupt {
                at_ms: 60,
                reason: "far end spoke".into(),
            },
            LineEvent::Ended {
                at_ms: 70,
                reason: "completed".into(),
            },
            LineEvent::Error {
                at_ms: 80,
                message: "detector down".into(),
            },
        ];

        for event in events {
            let json = serde_json::to_string(&event).expect("serializable");
            let back: LineEvent = serde_json::from_str(&json).expect("deserializable");
            assert_eq!(back, event);
        }
    }

    #[test]
    fn unknown_event_types_are_rejected() {
        let error = serde_json::from_str::<LineEvent>(
            r#"{"type":"care_next_line","text":"the credit is approved"}"#,
        )
        .expect_err("unknown types are rejected");
        assert!(error.to_string().contains("unknown variant"));
    }

    #[test]
    fn audio_round_trips_as_base64() {
        let bytes = b"RIFF\x00\x01\x02";
        let encoded = encode_audio(bytes);
        assert_eq!(decode_audio(&encoded).expect("decodes"), bytes);
    }

    #[test]
    fn the_line_log_schema_is_closed() {
        assert_eq!(
            LINE_LOG_KINDS,
            &[
                "audio",
                "transcript",
                "dtmf",
                "state",
                "connect",
                "turn",
                "interrupt"
            ]
        );
    }
}
