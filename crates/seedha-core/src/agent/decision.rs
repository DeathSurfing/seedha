use serde::{Deserialize, Serialize};

use crate::routing::EscalationLevel;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    AccountLast4,
    AccountNumber,
    Dob,
    Otp,
    Name,
    Pincode,
    ComplaintId,
    Other(String),
}

impl Field {
    pub fn key(&self) -> &str {
        match self {
            Self::AccountLast4 => "account_last4",
            Self::AccountNumber => "account_number",
            Self::Dob => "dob",
            Self::Otp => "otp",
            Self::Name => "name",
            Self::Pincode => "pincode",
            Self::ComplaintId => "complaint_id",
            Self::Other(value) => value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnKind {
    Menu,
    Hold,
    Human,
    Voicemail,
    DataRequest { field: Field },
    Confirmation,
    Dead,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Press {
        digit: char,
    },
    PressSequence {
        digits: String,
        gap_ms: u32,
    },
    Say {
        text: String,
    },
    Wait {
        reason: String,
    },
    Repeat,
    Back,
    RequestTransfer {
        department: String,
    },
    Escalate {
        level: EscalationLevel,
    },
    AskUser {
        field: Field,
        prompt: String,
        timeout_s: u32,
    },
    Bridge,
    Hangup {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Decision {
    Press {
        digit: char,
        confidence: f32,
        reason: String,
    },
    Operator {
        confidence: f32,
    },
    Wait {
        reason: String,
    },
    Human {
        confidence: f32,
    },
    AskUser {
        field: Field,
        prompt: String,
    },
    Hangup {
        reason: String,
    },
}
