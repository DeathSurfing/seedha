//! The conversation line state machine.
//!
//! Every state change is an event. The demo and production both feed the same
//! machine, and the only clock is the `at_ms` carried by the event or tick.

use seedha_line_protocol::{ConnectedKind, LineState, TurnReason};
use serde::Serialize;

pub const DEFAULT_AI_GAP_MS: u64 = 650;
pub const DEFAULT_HUMAN_GAP_MS: u64 = 1_050;
pub const DEFAULT_IVR_GAP_MS: u64 = 900;
pub const DEFAULT_CALLER_GAP_MS: u64 = 600;
pub const DEFAULT_REPROMPT_MS: u64 = 6_000;
pub const DEFAULT_CLOSE_MS: u64 = 12_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnPolicy {
    pub ai_gap_ms: u64,
    pub human_gap_ms: u64,
    pub ivr_gap_ms: u64,
    pub caller_gap_ms: u64,
    pub reprompt_ms: u64,
    pub close_ms: u64,
}

impl Default for TurnPolicy {
    fn default() -> Self {
        Self {
            ai_gap_ms: DEFAULT_AI_GAP_MS,
            human_gap_ms: DEFAULT_HUMAN_GAP_MS,
            ivr_gap_ms: DEFAULT_IVR_GAP_MS,
            caller_gap_ms: DEFAULT_CALLER_GAP_MS,
            reprompt_ms: DEFAULT_REPROMPT_MS,
            close_ms: DEFAULT_CLOSE_MS,
        }
    }
}

impl TurnPolicy {
    pub fn gap_for(&self, connected: Option<ConnectedKind>) -> u64 {
        match connected {
            Some(ConnectedKind::Human) => self.human_gap_ms,
            Some(ConnectedKind::Ai) | None => self.ai_gap_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechKind {
    Ivr,
    Care,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineEvent {
    IvrStarted { at_ms: u64 },
    IvrSpeechEnded { at_ms: u64 },
    DtmfPressed { at_ms: u64 },
    TransferRequested { at_ms: u64 },
    HoldMusicConfirmed { at_ms: u64, since_ms: u64 },
    ConnectRequested { at_ms: u64 },
    FarEndSpeechStart { at_ms: u64, kind: SpeechKind },
    FarEndSpeechEnd { at_ms: u64 },
    SelfSpeechStart { at_ms: u64, reprompt: bool },
    SelfSpeechEnd { at_ms: u64 },
    Connected { at_ms: u64, kind: ConnectedKind },
    BargeIn { at_ms: u64 },
    Ended { at_ms: u64 },
    Tick { at_ms: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineAction {
    GrantTurn {
        at_ms: u64,
        since_ms: u64,
        reason: TurnReason,
    },
    Reprompt {
        at_ms: u64,
    },
    Close {
        at_ms: u64,
    },
    StopSelfSpeech {
        at_ms: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StateRecord {
    pub at_ms: u64,
    pub since_ms: u64,
    pub state: LineState,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct ConversationMachine {
    state: LineState,
    since_ms: u64,
    connected: Option<ConnectedKind>,
    policy: TurnPolicy,
    last_far_end_end: Option<u64>,
    wait_since: Option<u64>,
    reprompted: bool,
    in_reprompt: bool,
    closed: bool,
    transitions: Vec<StateRecord>,
}

impl ConversationMachine {
    pub fn new(policy: TurnPolicy) -> Self {
        let first = StateRecord {
            at_ms: 0,
            since_ms: 0,
            state: LineState::Ivr,
            detail: "call starts on the recorded IVR".into(),
        };
        Self {
            state: LineState::Ivr,
            since_ms: 0,
            connected: None,
            policy,
            last_far_end_end: None,
            wait_since: None,
            reprompted: false,
            in_reprompt: false,
            closed: false,
            transitions: vec![first],
        }
    }

    pub fn state(&self) -> LineState {
        self.state
    }

    pub fn connected(&self) -> Option<ConnectedKind> {
        self.connected
    }

    pub fn policy(&self) -> TurnPolicy {
        self.policy
    }

    pub fn transitions(&self) -> &[StateRecord] {
        &self.transitions
    }

    pub fn turn_gap_ms(&self) -> u64 {
        self.policy.gap_for(self.connected)
    }

    pub fn on(&mut self, event: MachineEvent) -> Vec<MachineAction> {
        if self.state == LineState::Ended {
            return Vec::new();
        }
        match event {
            MachineEvent::IvrStarted { at_ms } => {
                self.go(at_ms, at_ms, LineState::Ivr, "recorded menu started");
                Vec::new()
            }
            MachineEvent::IvrSpeechEnded { at_ms } => {
                self.last_far_end_end = Some(at_ms);
                self.go(
                    at_ms,
                    at_ms,
                    LineState::Ivr,
                    "menu prompt ended; DTMF is due after the gap",
                );
                Vec::new()
            }
            MachineEvent::DtmfPressed { at_ms } => {
                self.go(
                    at_ms,
                    at_ms,
                    LineState::Transferring,
                    "DTMF sent after the prompt ended",
                );
                Vec::new()
            }
            MachineEvent::TransferRequested { at_ms } => {
                self.go(
                    at_ms,
                    at_ms,
                    LineState::Transferring,
                    "agent requested a transfer",
                );
                Vec::new()
            }
            MachineEvent::HoldMusicConfirmed { at_ms, since_ms } => {
                if self.state != LineState::Hold {
                    self.go(
                        at_ms,
                        since_ms,
                        LineState::Hold,
                        "two consecutive music windows confirmed the hold",
                    );
                }
                Vec::new()
            }
            MachineEvent::ConnectRequested { at_ms } => {
                self.wait_since = Some(at_ms);
                self.reprompted = false;
                self.closed = false;
                self.go(
                    at_ms,
                    at_ms,
                    LineState::Waiting,
                    "transfer complete; waiting for the far-end greeting",
                );
                Vec::new()
            }
            MachineEvent::FarEndSpeechStart { at_ms, kind } => {
                if kind == SpeechKind::Ivr {
                    self.go(at_ms, at_ms, LineState::Ivr, "recorded menu speaking");
                    return Vec::new();
                }

                self.wait_since = None;
                self.reprompted = false;
                self.in_reprompt = false;

                if self.state == LineState::Speaking {
                    self.go(
                        at_ms,
                        at_ms,
                        LineState::Listening,
                        "far end spoke during our speech; barge-in",
                    );
                    return vec![MachineAction::StopSelfSpeech { at_ms }];
                }

                self.go(at_ms, at_ms, LineState::OtherSpeaking, "far-end speech");
                Vec::new()
            }
            MachineEvent::FarEndSpeechEnd { at_ms } => {
                self.last_far_end_end = Some(at_ms);
                if matches!(
                    self.state,
                    LineState::OtherSpeaking | LineState::Speaking | LineState::YourTurn
                ) {
                    self.go(
                        at_ms,
                        at_ms,
                        LineState::Listening,
                        "far-end speech ended; inside the turn gap",
                    );
                }
                Vec::new()
            }
            MachineEvent::SelfSpeechStart { at_ms, reprompt } => {
                self.in_reprompt = reprompt;
                if self.state != LineState::Ended {
                    self.go(at_ms, at_ms, LineState::Speaking, "our speech");
                }
                Vec::new()
            }
            MachineEvent::SelfSpeechEnd { at_ms } => {
                if !self.in_reprompt {
                    self.wait_since = Some(at_ms);
                    self.reprompted = false;
                }
                self.in_reprompt = false;
                self.go(
                    at_ms,
                    at_ms,
                    LineState::Waiting,
                    "our speech ended; expecting a reply",
                );
                Vec::new()
            }
            MachineEvent::Connected { at_ms, kind } => {
                self.connected = Some(kind);
                let state = match kind {
                    ConnectedKind::Ai => LineState::AiConnected,
                    ConnectedKind::Human => LineState::HumanConnected,
                };
                self.go(
                    at_ms,
                    at_ms,
                    state,
                    match kind {
                        ConnectedKind::Ai => "greeting disclosed an AI",
                        ConnectedKind::Human => "greeting looked like a person",
                    },
                );
                Vec::new()
            }
            MachineEvent::BargeIn { at_ms } => {
                self.go(
                    at_ms,
                    at_ms,
                    LineState::Listening,
                    "barge-in stopped our speech",
                );
                vec![MachineAction::StopSelfSpeech { at_ms }]
            }
            MachineEvent::Ended { at_ms } => {
                self.closed = true;
                self.go(at_ms, at_ms, LineState::Ended, "call ended");
                Vec::new()
            }
            MachineEvent::Tick { at_ms } => self.tick(at_ms),
        }
    }

    fn tick(&mut self, at_ms: u64) -> Vec<MachineAction> {
        match self.state {
            LineState::Listening | LineState::AiConnected | LineState::HumanConnected => {
                let Some(end) = self.last_far_end_end else {
                    return Vec::new();
                };
                let due = end.saturating_add(self.turn_gap_ms());
                if at_ms < due {
                    return Vec::new();
                }
                self.go(
                    at_ms,
                    due,
                    LineState::YourTurn,
                    "turn gap elapsed after the far-end speech",
                );
                self.wait_since = Some(due);
                self.reprompted = false;
                vec![MachineAction::GrantTurn {
                    at_ms: due,
                    since_ms: due,
                    reason: TurnReason::Reply,
                }]
            }
            LineState::Waiting | LineState::YourTurn => {
                let Some(base) = self.wait_since else {
                    return Vec::new();
                };
                let elapsed = at_ms.saturating_sub(base);
                if elapsed >= self.policy.close_ms && !self.closed {
                    self.closed = true;
                    self.go(
                        at_ms,
                        at_ms,
                        LineState::Ended,
                        "no response past the close timeout",
                    );
                    return vec![MachineAction::Close { at_ms }];
                }
                if elapsed >= self.policy.reprompt_ms && !self.reprompted {
                    self.reprompted = true;
                    return vec![MachineAction::Reprompt { at_ms }];
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn go(&mut self, at_ms: u64, since_ms: u64, state: LineState, detail: impl Into<String>) {
        if self.state == state {
            return;
        }
        self.state = state;
        self.since_ms = since_ms;
        self.transitions.push(StateRecord {
            at_ms,
            since_ms,
            state,
            detail: detail.into(),
        });
    }

    #[cfg(test)]
    fn force(
        &mut self,
        state: LineState,
        connected: Option<ConnectedKind>,
        far_end_end: Option<u64>,
        wait_since: Option<u64>,
    ) {
        self.state = state;
        self.connected = connected;
        self.last_far_end_end = far_end_end;
        self.wait_since = wait_since;
        self.transitions.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> ConversationMachine {
        ConversationMachine::new(TurnPolicy::default())
    }

    #[test]
    fn the_transition_table_is_explicit_and_closed() {
        let cases: &[(LineState, MachineEvent, LineState)] = &[
            (
                LineState::Ivr,
                MachineEvent::IvrStarted { at_ms: 1 },
                LineState::Ivr,
            ),
            (
                LineState::Ivr,
                MachineEvent::DtmfPressed { at_ms: 2 },
                LineState::Transferring,
            ),
            (
                LineState::Transferring,
                MachineEvent::HoldMusicConfirmed {
                    at_ms: 3,
                    since_ms: 1,
                },
                LineState::Hold,
            ),
            (
                LineState::Hold,
                MachineEvent::FarEndSpeechStart {
                    at_ms: 4,
                    kind: SpeechKind::Care,
                },
                LineState::OtherSpeaking,
            ),
            (
                LineState::OtherSpeaking,
                MachineEvent::FarEndSpeechEnd { at_ms: 5 },
                LineState::Listening,
            ),
            (
                LineState::Listening,
                MachineEvent::Connected {
                    at_ms: 6,
                    kind: ConnectedKind::Ai,
                },
                LineState::AiConnected,
            ),
            (
                LineState::Listening,
                MachineEvent::Connected {
                    at_ms: 6,
                    kind: ConnectedKind::Human,
                },
                LineState::HumanConnected,
            ),
            (
                LineState::Listening,
                MachineEvent::FarEndSpeechStart {
                    at_ms: 7,
                    kind: SpeechKind::Care,
                },
                LineState::OtherSpeaking,
            ),
            (
                LineState::YourTurn,
                MachineEvent::SelfSpeechStart {
                    at_ms: 8,
                    reprompt: false,
                },
                LineState::Speaking,
            ),
            (
                LineState::Speaking,
                MachineEvent::SelfSpeechEnd { at_ms: 9 },
                LineState::Waiting,
            ),
            (
                LineState::Waiting,
                MachineEvent::FarEndSpeechStart {
                    at_ms: 10,
                    kind: SpeechKind::Care,
                },
                LineState::OtherSpeaking,
            ),
            (
                LineState::Speaking,
                MachineEvent::BargeIn { at_ms: 11 },
                LineState::Listening,
            ),
            (
                LineState::AiConnected,
                MachineEvent::SelfSpeechStart {
                    at_ms: 12,
                    reprompt: false,
                },
                LineState::Speaking,
            ),
            (
                LineState::HumanConnected,
                MachineEvent::SelfSpeechStart {
                    at_ms: 13,
                    reprompt: false,
                },
                LineState::Speaking,
            ),
            (
                LineState::Hold,
                MachineEvent::Ended { at_ms: 14 },
                LineState::Ended,
            ),
        ];

        for (from, event, to) in cases {
            let mut machine = machine();
            machine.force(*from, Some(ConnectedKind::Ai), Some(0), Some(0));
            machine.on(*event);
            assert_eq!(
                machine.state(),
                *to,
                "transition {from:?} + {event:?} should reach {to:?}"
            );
        }
    }

    #[test]
    fn an_ended_line_rejects_further_speech() {
        let mut machine = machine();
        machine.on(MachineEvent::Ended { at_ms: 10 });
        machine.on(MachineEvent::FarEndSpeechStart {
            at_ms: 11,
            kind: SpeechKind::Care,
        });
        machine.on(MachineEvent::SelfSpeechStart {
            at_ms: 12,
            reprompt: false,
        });
        assert_eq!(machine.state(), LineState::Ended);
    }

    #[test]
    fn the_ai_gap_and_human_gap_come_from_the_connected_kind() {
        assert_eq!(machine().turn_gap_ms(), DEFAULT_AI_GAP_MS);

        let mut ai = machine();
        ai.on(MachineEvent::Connected {
            at_ms: 1,
            kind: ConnectedKind::Ai,
        });
        assert_eq!(ai.turn_gap_ms(), 650);

        let mut human = machine();
        human.on(MachineEvent::Connected {
            at_ms: 1,
            kind: ConnectedKind::Human,
        });
        assert_eq!(human.turn_gap_ms(), 1_050);
    }

    #[test]
    fn a_far_end_speech_end_grants_the_turn_only_after_the_gap() {
        let mut machine = machine();
        machine.force(
            LineState::Listening,
            Some(ConnectedKind::Ai),
            Some(5_000),
            None,
        );

        assert!(machine.on(MachineEvent::Tick { at_ms: 5_649 }).is_empty());
        assert_eq!(machine.state(), LineState::Listening);

        let actions = machine.on(MachineEvent::Tick { at_ms: 5_650 });
        assert_eq!(
            actions,
            vec![MachineAction::GrantTurn {
                at_ms: 5_650,
                since_ms: 5_650,
                reason: TurnReason::Reply,
            }]
        );
        assert_eq!(machine.state(), LineState::YourTurn);
    }

    #[test]
    fn a_connected_line_grants_the_turn_after_the_gap() {
        let mut machine = machine();
        machine.force(
            LineState::AiConnected,
            Some(ConnectedKind::Ai),
            Some(4_000),
            None,
        );
        let actions = machine.on(MachineEvent::Tick { at_ms: 4_650 });
        assert!(matches!(
            actions.as_slice(),
            [MachineAction::GrantTurn { .. }]
        ));
        assert_eq!(machine.state(), LineState::YourTurn);
    }

    #[test]
    fn a_mid_turn_pause_shorter_than_the_human_gap_does_not_grant_a_turn() {
        let mut machine = machine();
        machine.on(MachineEvent::Connected {
            at_ms: 1,
            kind: ConnectedKind::Human,
        });
        machine.force(
            LineState::Listening,
            Some(ConnectedKind::Human),
            Some(10_000),
            None,
        );

        machine.on(MachineEvent::FarEndSpeechStart {
            at_ms: 10_800,
            kind: SpeechKind::Care,
        });
        assert_eq!(machine.state(), LineState::OtherSpeaking);
        machine.on(MachineEvent::FarEndSpeechEnd { at_ms: 12_000 });
        assert_eq!(machine.state(), LineState::Listening);
        assert!(machine.on(MachineEvent::Tick { at_ms: 13_049 }).is_empty());
        let actions = machine.on(MachineEvent::Tick { at_ms: 13_050 });
        assert!(matches!(
            actions.as_slice(),
            [MachineAction::GrantTurn { .. }]
        ));
    }

    #[test]
    fn barge_in_stops_our_speech_and_returns_to_listening() {
        let mut machine = machine();
        machine.force(LineState::Speaking, Some(ConnectedKind::Ai), None, None);
        let actions = machine.on(MachineEvent::FarEndSpeechStart {
            at_ms: 2_000,
            kind: SpeechKind::Care,
        });
        assert_eq!(
            actions,
            vec![MachineAction::StopSelfSpeech { at_ms: 2_000 }]
        );
        assert_eq!(machine.state(), LineState::Listening);
    }

    #[test]
    fn no_response_reprompts_once_then_closes() {
        let mut machine = machine();
        machine.force(
            LineState::Waiting,
            Some(ConnectedKind::Ai),
            None,
            Some(1_000),
        );

        assert!(machine.on(MachineEvent::Tick { at_ms: 6_999 }).is_empty());
        let actions = machine.on(MachineEvent::Tick { at_ms: 7_000 });
        assert_eq!(actions, vec![MachineAction::Reprompt { at_ms: 7_000 }]);

        assert!(machine.on(MachineEvent::Tick { at_ms: 8_000 }).is_empty());

        let actions = machine.on(MachineEvent::Tick { at_ms: 13_000 });
        assert_eq!(actions, vec![MachineAction::Close { at_ms: 13_000 }]);
        assert_eq!(machine.state(), LineState::Ended);
    }

    #[test]
    fn a_reprompt_does_not_reset_the_close_clock() {
        let mut machine = machine();
        machine.force(
            LineState::Waiting,
            Some(ConnectedKind::Ai),
            None,
            Some(1_000),
        );
        assert_eq!(
            machine.on(MachineEvent::Tick { at_ms: 7_000 }),
            vec![MachineAction::Reprompt { at_ms: 7_000 }]
        );

        machine.on(MachineEvent::SelfSpeechStart {
            at_ms: 7_100,
            reprompt: true,
        });
        machine.on(MachineEvent::SelfSpeechEnd { at_ms: 8_000 });
        assert_eq!(machine.state(), LineState::Waiting);

        assert_eq!(
            machine.on(MachineEvent::Tick { at_ms: 13_000 }),
            vec![MachineAction::Close { at_ms: 13_000 }]
        );
    }

    #[test]
    fn no_frames_means_no_far_end_end_and_no_guessed_turn() {
        let mut machine = machine();
        machine.force(LineState::Listening, Some(ConnectedKind::Ai), None, None);
        for at_ms in [1_000, 5_000, 30_000] {
            assert!(machine.on(MachineEvent::Tick { at_ms }).is_empty());
        }
        assert_eq!(machine.state(), LineState::Listening);
    }

    #[test]
    fn the_hold_state_keeps_the_detector_start_time() {
        let mut machine = machine();
        machine.on(MachineEvent::HoldMusicConfirmed {
            at_ms: 1_440,
            since_ms: 960,
        });
        assert_eq!(machine.state(), LineState::Hold);
        assert_eq!(machine.transitions().last().expect("record").since_ms, 960);
    }
}
