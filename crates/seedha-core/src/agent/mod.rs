use std::collections::BTreeSet;

use crate::agent::ask::{AskRegistry, InputType, UserQuestion};
use crate::agent::belief::{Budget, CallBelief, Goal, Phase, Turn};
use crate::agent::decision::{Decision, Field, TurnKind};
use crate::agent::fast_path::fast_path;
use crate::agent::guard::{guard_decision, operator_or_wait};
use crate::agent::plan::SubgoalStatus;
use crate::menu::Menu;

pub mod ask;
pub mod belief;
pub mod decision;
pub mod eval;
pub mod fast_path;
pub mod guard;
pub mod plan;
pub mod prompt;
pub mod verify;

const LOW_BUDGET_TURNS: u8 = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum AgentOutcome {
    Act(Decision),
    Ask(UserQuestion),
    Done,
}

#[derive(Debug, Clone)]
pub struct CallAgent {
    belief: CallBelief,
    asks: AskRegistry,
    seen_menus: BTreeSet<String>,
}

impl CallAgent {
    pub fn new(goal: Goal) -> Self {
        Self {
            belief: CallBelief::new(goal),
            asks: AskRegistry::default(),
            seen_menus: BTreeSet::new(),
        }
    }

    pub fn with_budget(mut self, budget: Budget) -> Self {
        self.belief.budget = budget;
        self
    }

    pub fn with_ask_timeout(mut self, timeout_s: u32) -> Self {
        self.asks = AskRegistry::new(timeout_s);
        self
    }

    pub fn belief(&self) -> &CallBelief {
        &self.belief
    }

    pub fn asks(&self) -> &AskRegistry {
        &self.asks
    }

    pub fn seen_menus(&self) -> &BTreeSet<String> {
        &self.seen_menus
    }

    pub fn tick(&mut self, elapsed_s: u32) {
        self.belief.budget.seconds_left = self.belief.budget.seconds_left.saturating_sub(elapsed_s);
    }

    pub fn note_model_call(&mut self) {
        self.belief.budget.model_calls_left = self.belief.budget.model_calls_left.saturating_sub(1);
    }

    pub fn on_turn(
        &mut self,
        transcript: &str,
        turn: &TurnKind,
        menu: Option<&Menu>,
        proposed: Option<Decision>,
    ) -> AgentOutcome {
        if self.belief.exhausted() {
            return AgentOutcome::Done;
        }

        match turn {
            TurnKind::Voicemail => {
                self.belief.note_dead_end("voicemail");
                self.belief.phase = Phase::Done;
                self.record(transcript, turn, "hangup", "voicemail");
                AgentOutcome::Done
            }
            TurnKind::Human => {
                self.belief.phase = Phase::Verifying;
                self.belief
                    .plan
                    .mark("reach_department", SubgoalStatus::Done);
                self.belief
                    .plan
                    .mark("verify_department", SubgoalStatus::InProgress);
                self.record(transcript, turn, "human", "verify department");
                AgentOutcome::Act(Decision::Human { confidence: 1.0 })
            }
            TurnKind::DataRequest { field } => self.on_data_request(transcript, turn, field, menu),
            TurnKind::Hold => {
                self.belief.phase = Phase::Holding;
                self.record(transcript, turn, "wait", "hold");
                AgentOutcome::Act(Decision::Wait {
                    reason: "hold".into(),
                })
            }
            TurnKind::Confirmation => {
                let decision = match proposed {
                    Some(decision) => guard_decision(menu, decision, false),
                    None => Decision::Wait {
                        reason: "confirmation needs evidence".into(),
                    },
                };
                self.record(transcript, turn, &describe(&decision), "confirmation");
                AgentOutcome::Act(decision)
            }
            TurnKind::Dead => {
                self.belief.note_dead_end("dead line");
                self.belief.phase = Phase::Done;
                self.record(transcript, turn, "hangup", "dead line");
                AgentOutcome::Act(Decision::Hangup {
                    reason: "dead line".into(),
                })
            }
            TurnKind::Menu => self.on_menu(transcript, turn, menu, proposed),
            TurnKind::Unknown => {
                let decision = match proposed {
                    Some(decision) => guard_decision(menu, decision, false),
                    None => Decision::Wait {
                        reason: "no decision supplied".into(),
                    },
                };
                self.record(transcript, turn, &describe(&decision), "unknown");
                AgentOutcome::Act(decision)
            }
        }
    }

    pub fn answer(&mut self, field: Field, value: impl Into<String>) -> bool {
        let value = value.into();

        if matches!(field, Field::Otp) || !self.asks.record(field.clone(), value.clone()) {
            return false;
        }

        self.belief.add_fact(field, value);
        true
    }

    fn on_data_request(
        &mut self,
        transcript: &str,
        turn: &TurnKind,
        field: &Field,
        menu: Option<&Menu>,
    ) -> AgentOutcome {
        if !matches!(field, Field::Otp) && self.belief.facts.contains_key(field) {
            let value = self.belief.fact(field).unwrap_or_default().to_string();
            let decision = Decision::SendFact {
                field: field.clone(),
                value,
            };
            self.record(transcript, turn, &describe(&decision), "known fact");
            return AgentOutcome::Act(decision);
        }

        let (prompt, input_type) = question_for(field);

        if let Some(question) = self.asks.ask(field.clone(), prompt, input_type) {
            self.record(
                transcript,
                turn,
                &format!("ask {}", field.key()),
                "waiting for the user",
            );
            return AgentOutcome::Ask(question);
        }

        let decision = operator_or_wait(menu, "question already asked");
        self.belief.note_dead_end(format!("asked:{}", field.key()));
        self.record(
            transcript,
            turn,
            &describe(&decision),
            "question already asked",
        );
        AgentOutcome::Act(decision)
    }

    fn on_menu(
        &mut self,
        transcript: &str,
        turn: &TurnKind,
        menu: Option<&Menu>,
        proposed: Option<Decision>,
    ) -> AgentOutcome {
        let Some(menu) = menu else {
            let decision = Decision::Wait {
                reason: "menu not supplied".into(),
            };
            self.record(transcript, turn, &describe(&decision), "menu");
            return AgentOutcome::Act(decision);
        };

        let fingerprint = menu.fingerprint();

        if self.seen_menus.contains(&fingerprint) {
            self.belief.note_dead_end(fingerprint);
            let decision = operator_or_wait(Some(menu), "menu repeated");
            self.record(transcript, turn, &describe(&decision), "repeated menu");
            return AgentOutcome::Act(decision);
        }

        let fast = fast_path(&goal_text(&self.belief.goal), menu, &self.seen_menus);
        self.seen_menus.insert(fingerprint);

        let decision = if self.belief.budget.turns_left <= LOW_BUDGET_TURNS {
            operator_or_wait(Some(menu), "budget low")
        } else {
            match proposed.or(fast) {
                Some(decision) => guard_decision(Some(menu), decision, false),
                None => Decision::Wait {
                    reason: "no decision supplied".into(),
                },
            }
        };

        if let Decision::Press { digit, .. } = &decision {
            self.belief.ivr.path.push(*digit);
            self.belief.ivr.depth = self.belief.ivr.path.len() as u8;
            self.belief.ivr.node_fingerprint = menu.fingerprint();
        }

        self.record(transcript, turn, &describe(&decision), "menu");
        AgentOutcome::Act(decision)
    }

    fn record(&mut self, transcript: &str, turn: &TurnKind, action: &str, outcome: &str) {
        self.belief.record_turn(Turn {
            prompt: transcript.to_string(),
            kind: turn.clone(),
            action: action.to_string(),
            outcome: outcome.to_string(),
            latency_ms: 0,
        });
    }
}

fn goal_text(goal: &Goal) -> String {
    format!(
        "{} {} {}",
        goal.issue.as_str(),
        goal.target_department,
        goal.desired_outcome
    )
}

fn question_for(field: &Field) -> (String, InputType) {
    match field {
        Field::AccountNumber => ("What is your account number?".into(), InputType::Digits),
        Field::AccountLast4 => (
            "What are the last four digits of your account number?".into(),
            InputType::Digits,
        ),
        Field::Dob => ("What is your date of birth?".into(), InputType::Digits),
        Field::Otp => (
            "Please enter the OTP on your phone. I will not store it.".into(),
            InputType::Otp,
        ),
        Field::Name => ("What is your name?".into(), InputType::Text),
        Field::Pincode => ("What is your pincode?".into(), InputType::Digits),
        Field::ComplaintId => ("What is your complaint id?".into(), InputType::Text),
        Field::Other(name) => (format!("Please provide {name}."), InputType::Text),
    }
}

fn describe(decision: &Decision) -> String {
    match decision {
        Decision::Press { digit, .. } => format!("press {digit}"),
        Decision::Operator { .. } => "operator".into(),
        Decision::Wait { .. } => "wait".into(),
        Decision::Human { .. } => "human".into(),
        Decision::AskUser { field, .. } => format!("ask {}", field.key()),
        Decision::SendFact { field, .. } => format!("send {}", field.key()),
        Decision::Hangup { .. } => "hangup".into(),
    }
}
