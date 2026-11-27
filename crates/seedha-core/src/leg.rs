use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::decision::Decision;
use crate::agent::guard::guard_decision;
use crate::human::HumanDetector;
use crate::menu::{Menu, MenuItem};
use crate::routing::EscalationLevel;

pub const CALLBACK_OFFER: &str =
    "This call is taking longer than expected. I can call you back instead of waiting.";

const HOLD_CALLBACK_S: u32 = 900;
const PROMPT_WAIT_S: u32 = 8;
const DIGIT_GAP_MS: u32 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegState {
    Queued,
    Dialing,
    Listening,
    Pressing,
    AwaitingUser,
    Holding,
    HumanDetected,
    VerifyingDepartment,
    Bridging,
    Bridged,
    Ended,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Completed,
    BudgetExhausted,
    Voicemail,
    NoHuman,
    Dropped,
    Cancelled,
    Abandoned,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LegEvent {
    Answered {
        at: DateTime<Utc>,
    },
    Prompt {
        text: String,
        options: Vec<MenuItem>,
    },
    Decision {
        decision: Decision,
    },
    HoldStarted,
    AudioWindow {
        speech: f32,
        music: f32,
        transcript: String,
    },
    DepartmentVerified {
        ok: bool,
    },
    Bridged,
    UserReply {
        value: String,
    },
    Tick {
        elapsed_s: u32,
    },
    BudgetExhausted,
    Ended {
        reason: EndReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegAction {
    Press(char),
    PressSequence { digits: String, gap_ms: u32 },
    Speak(String),
    Wait(u32),
    RequestTransfer { department: String },
    Escalate(EscalationLevel),
    Bridge,
    End(EndReason),
}

#[derive(Debug, Clone)]
pub struct LegStateMachine {
    state: LegState,
    detector: HumanDetector,
    menu: Option<Menu>,
    seen_menus: BTreeSet<String>,
    current_menu_repeated: bool,
    department: String,
    level: EscalationLevel,
    last_elapsed_s: u32,
    hold_started_s: u32,
    callback_offered: bool,
    transfer_requested: bool,
    human_seen: bool,
    pending_human: bool,
}

impl Default for LegStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl LegStateMachine {
    pub fn new() -> Self {
        Self {
            state: LegState::Dialing,
            detector: HumanDetector::new(),
            menu: None,
            seen_menus: BTreeSet::new(),
            current_menu_repeated: false,
            department: String::new(),
            level: EscalationLevel::FrontLine,
            last_elapsed_s: 0,
            hold_started_s: 0,
            callback_offered: false,
            transfer_requested: false,
            human_seen: false,
            pending_human: false,
        }
    }

    pub fn with_department(mut self, department: impl Into<String>) -> Self {
        self.department = department.into();
        self
    }

    pub fn with_level(mut self, level: EscalationLevel) -> Self {
        self.level = level;
        self
    }

    pub fn state(&self) -> LegState {
        self.state
    }

    pub fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    pub fn on_event(&mut self, event: LegEvent) -> Vec<LegAction> {
        if self.state == LegState::Ended {
            return Vec::new();
        }

        if let LegEvent::Ended { .. } = event {
            self.state = LegState::Ended;
            return Vec::new();
        }

        if self.state == LegState::Failed {
            return Vec::new();
        }

        match event {
            LegEvent::Answered { .. } => {
                if self.state == LegState::Dialing {
                    self.state = LegState::Listening;
                }
                Vec::new()
            }
            LegEvent::Prompt { text, options } => self.on_prompt(text, options),
            LegEvent::Decision { decision } => self.on_decision(decision),
            LegEvent::HoldStarted => self.on_hold_started(),
            LegEvent::AudioWindow {
                speech,
                music,
                transcript,
            } => self.on_audio(&transcript, speech, music),
            LegEvent::DepartmentVerified { ok } => self.on_department_verified(ok),
            LegEvent::Bridged => {
                if self.state == LegState::Bridging {
                    self.state = LegState::Bridged;
                }
                Vec::new()
            }
            LegEvent::UserReply { value } => self.on_user_reply(&value),
            LegEvent::Tick { elapsed_s } => self.on_tick(elapsed_s),
            LegEvent::BudgetExhausted => {
                self.state = LegState::Failed;
                vec![LegAction::End(EndReason::BudgetExhausted)]
            }
            LegEvent::Ended { .. } => Vec::new(),
        }
    }

    fn on_prompt(&mut self, text: String, options: Vec<MenuItem>) -> Vec<LegAction> {
        if matches!(self.state, LegState::Dialing | LegState::Queued) {
            return Vec::new();
        }

        let menu = Menu {
            prompt: text,
            items: options,
        };
        self.current_menu_repeated = !self.seen_menus.insert(menu.fingerprint());
        self.menu = Some(menu);

        if matches!(
            self.state,
            LegState::Listening
                | LegState::Pressing
                | LegState::Holding
                | LegState::VerifyingDepartment
        ) {
            self.state = LegState::Listening;
        }

        Vec::new()
    }

    fn on_decision(&mut self, decision: Decision) -> Vec<LegAction> {
        if matches!(decision, Decision::Human { .. }) {
            self.pending_human = true;
            if self.human_seen {
                self.state = LegState::VerifyingDepartment;
            }
            return Vec::new();
        }

        if !matches!(self.state, LegState::Listening | LegState::Pressing) {
            return Vec::new();
        }

        let guarded = guard_decision(self.menu.as_ref(), decision, self.current_menu_repeated);

        match guarded {
            Decision::Press { digit, .. } => {
                self.state = LegState::Pressing;
                vec![LegAction::Press(digit)]
            }
            Decision::Operator { .. } => {
                if self.menu.as_ref().is_some_and(|menu| menu.has('0')) {
                    self.state = LegState::Pressing;
                    vec![LegAction::Press('0')]
                } else {
                    vec![LegAction::Wait(PROMPT_WAIT_S)]
                }
            }
            Decision::Wait { .. } => vec![LegAction::Wait(PROMPT_WAIT_S)],
            Decision::Human { .. } => Vec::new(),
            Decision::AskUser { prompt, .. } => {
                self.state = LegState::AwaitingUser;
                vec![LegAction::Speak(prompt)]
            }
            Decision::SendFact { value, .. } => {
                if value.is_empty() {
                    return Vec::new();
                }

                if value.chars().all(|ch| ch.is_ascii_digit()) {
                    self.state = LegState::Pressing;
                    vec![LegAction::PressSequence {
                        digits: value,
                        gap_ms: DIGIT_GAP_MS,
                    }]
                } else {
                    vec![LegAction::Speak(value)]
                }
            }
            Decision::Hangup { .. } => {
                self.state = LegState::Ended;
                vec![LegAction::End(EndReason::Abandoned)]
            }
        }
    }

    fn on_hold_started(&mut self) -> Vec<LegAction> {
        if matches!(self.state, LegState::Listening | LegState::Pressing) {
            self.state = LegState::Holding;
            self.hold_started_s = self.last_elapsed_s;
            self.detector = HumanDetector::new();
        }
        Vec::new()
    }

    fn on_audio(&mut self, transcript: &str, speech: f32, music: f32) -> Vec<LegAction> {
        if !matches!(
            self.state,
            LegState::Listening
                | LegState::Pressing
                | LegState::Holding
                | LegState::VerifyingDepartment
        ) {
            return Vec::new();
        }

        if self.detector.observe(transcript, speech, music) {
            self.human_seen = true;
            if self.pending_human {
                self.state = LegState::VerifyingDepartment;
            } else {
                self.state = LegState::HumanDetected;
            }
        }

        Vec::new()
    }

    fn on_department_verified(&mut self, ok: bool) -> Vec<LegAction> {
        if !self.human_seen {
            return Vec::new();
        }

        if ok {
            if matches!(
                self.state,
                LegState::HumanDetected | LegState::VerifyingDepartment | LegState::Listening
            ) {
                self.state = LegState::Bridging;
                return vec![LegAction::Bridge];
            }
            return Vec::new();
        }

        if !self.transfer_requested {
            self.transfer_requested = true;
            self.state = LegState::Listening;
            return vec![LegAction::RequestTransfer {
                department: self.department.clone(),
            }];
        }

        self.state = LegState::Failed;
        vec![LegAction::Escalate(self.level.next())]
    }

    fn on_tick(&mut self, elapsed_s: u32) -> Vec<LegAction> {
        self.last_elapsed_s = elapsed_s;

        if self.state == LegState::Holding
            && !self.callback_offered
            && elapsed_s.saturating_sub(self.hold_started_s) >= HOLD_CALLBACK_S
        {
            self.callback_offered = true;
            return vec![LegAction::Speak(CALLBACK_OFFER.to_string())];
        }

        Vec::new()
    }

    fn on_user_reply(&mut self, value: &str) -> Vec<LegAction> {
        if self.state != LegState::AwaitingUser {
            return Vec::new();
        }

        self.state = LegState::Listening;

        if value.is_empty() {
            return Vec::new();
        }

        if value.chars().all(|ch| ch.is_ascii_digit()) {
            return vec![LegAction::PressSequence {
                digits: value.to_string(),
                gap_ms: DIGIT_GAP_MS,
            }];
        }

        vec![LegAction::Speak(value.to_string())]
    }
}
