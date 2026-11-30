use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agent::decision::{Field, TurnKind};
use crate::agent::plan::CallPlan;
use crate::routing::IssueKind;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Goal {
    pub company: String,
    pub issue: IssueKind,
    pub target_department: String,
    pub desired_outcome: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Navigating,
    Holding,
    Verifying,
    Bridging,
    Done,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Navigating => "navigating",
            Self::Holding => "holding",
            Self::Verifying => "verifying",
            Self::Bridging => "bridging",
            Self::Done => "done",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IvrPosition {
    pub node_fingerprint: String,
    pub path: Vec<char>,
    pub depth: u8,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub prompt: String,
    pub kind: TurnKind,
    pub action: String,
    pub outcome: String,
    pub latency_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub turns_left: u8,
    pub seconds_left: u32,
    pub model_calls_left: u8,
    pub rupees_left: f32,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            turns_left: 12,
            seconds_left: 900,
            model_calls_left: 20,
            rupees_left: 25.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallBelief {
    pub goal: Goal,
    pub phase: Phase,
    pub ivr: IvrPosition,
    pub turns: Vec<Turn>,
    pub facts: BTreeMap<Field, String>,
    pub dead_ends: Vec<String>,
    pub plan: CallPlan,
    pub budget: Budget,
}

impl CallBelief {
    pub fn new(goal: Goal) -> Self {
        Self {
            goal,
            phase: Phase::Navigating,
            ivr: IvrPosition {
                node_fingerprint: "root".into(),
                path: Vec::new(),
                depth: 0,
                language: "hi-en".into(),
            },
            turns: Vec::new(),
            facts: BTreeMap::new(),
            dead_ends: Vec::new(),
            plan: CallPlan::new(),
            budget: Budget::default(),
        }
    }

    pub fn record_turn(&mut self, turn: Turn) {
        self.turns.push(turn);
        self.budget.turns_left = self.budget.turns_left.saturating_sub(1);
    }

    pub fn note_dead_end(&mut self, fingerprint: impl Into<String>) {
        let fingerprint = fingerprint.into();
        if !self.dead_ends.contains(&fingerprint) {
            self.dead_ends.push(fingerprint);
        }
    }

    pub fn is_dead_end(&self, fingerprint: &str) -> bool {
        self.dead_ends.iter().any(|known| known == fingerprint)
    }

    pub fn add_fact(&mut self, field: Field, value: impl Into<String>) {
        self.facts.insert(field, value.into());
    }

    pub fn fact(&self, field: &Field) -> Option<&str> {
        self.facts.get(field).map(String::as_str)
    }

    pub fn exhausted(&self) -> bool {
        self.budget.turns_left == 0
            || self.budget.seconds_left == 0
            || self.budget.model_calls_left == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn belief() -> CallBelief {
        CallBelief::new(Goal {
            company: "Airtel".into(),
            issue: IssueKind::BroadbandOutage,
            target_department: "broadband technical".into(),
            desired_outcome: "a line test and a credit note".into(),
        })
    }

    #[test]
    fn new_belief_has_a_budget() {
        let belief = belief();
        assert_eq!(belief.budget.turns_left, 12);
        assert_eq!(belief.budget.seconds_left, 900);
        assert_eq!(belief.phase, Phase::Navigating);
    }

    #[test]
    fn recording_a_turn_spends_budget() {
        let mut belief = belief();
        belief.record_turn(Turn {
            prompt: "For cards press 1".into(),
            kind: TurnKind::Menu,
            action: "press 1".into(),
            outcome: "billing menu".into(),
            latency_ms: 900,
        });

        assert_eq!(belief.budget.turns_left, 11);
        assert_eq!(belief.turns.len(), 1);
    }

    #[test]
    fn dead_ends_are_deduplicated() {
        let mut belief = belief();
        belief.note_dead_end("billing");
        belief.note_dead_end("billing");
        assert_eq!(belief.dead_ends.len(), 1);
        assert!(belief.is_dead_end("billing"));
    }

    #[test]
    fn facts_are_available_to_the_agent() {
        let mut belief = belief();
        belief.add_fact(Field::AccountLast4, "4821");
        assert_eq!(belief.fact(&Field::AccountLast4), Some("4821"));
    }

    #[test]
    fn budget_exhausts() {
        let mut belief = belief();
        belief.budget.turns_left = 0;
        assert!(belief.exhausted());
    }
}
