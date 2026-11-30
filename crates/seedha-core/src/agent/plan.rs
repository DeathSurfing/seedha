use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubgoalStatus {
    Pending,
    InProgress,
    Done,
    Failed,
}

impl SubgoalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subgoal {
    pub name: String,
    pub status: SubgoalStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallPlan {
    pub subgoals: Vec<Subgoal>,
}

impl Default for CallPlan {
    fn default() -> Self {
        Self::new()
    }
}

impl CallPlan {
    pub fn new() -> Self {
        let names = [
            "reach_department",
            "verify_department",
            "state_issue",
            "capture_complaint_id",
            "confirm_timeline",
        ];

        Self {
            subgoals: names
                .into_iter()
                .map(|name| Subgoal {
                    name: name.into(),
                    status: SubgoalStatus::Pending,
                })
                .collect(),
        }
    }

    pub fn mark(&mut self, name: &str, status: SubgoalStatus) {
        if let Some(subgoal) = self.subgoals.iter_mut().find(|s| s.name == name) {
            subgoal.status = status;
        }
    }

    pub fn current(&self) -> Option<&Subgoal> {
        self.subgoals
            .iter()
            .find(|s| matches!(s.status, SubgoalStatus::Pending | SubgoalStatus::InProgress))
    }

    pub fn is_complete(&self) -> bool {
        self.subgoals
            .iter()
            .all(|s| matches!(s.status, SubgoalStatus::Done | SubgoalStatus::Failed))
    }

    pub fn remaining(&self) -> usize {
        self.subgoals
            .iter()
            .filter(|s| matches!(s.status, SubgoalStatus::Pending | SubgoalStatus::InProgress))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_subgoal_is_current() {
        let plan = CallPlan::new();
        assert_eq!(
            plan.current().map(|s| s.name.as_str()),
            Some("reach_department")
        );
    }

    #[test]
    fn marking_done_advances_the_plan() {
        let mut plan = CallPlan::new();
        plan.mark("reach_department", SubgoalStatus::Done);
        assert_eq!(
            plan.current().map(|s| s.name.as_str()),
            Some("verify_department")
        );
    }

    #[test]
    fn plan_completes_when_all_are_resolved() {
        let mut plan = CallPlan::new();
        for name in [
            "reach_department",
            "verify_department",
            "state_issue",
            "capture_complaint_id",
        ] {
            plan.mark(name, SubgoalStatus::Done);
        }
        plan.mark("confirm_timeline", SubgoalStatus::Failed);

        assert!(plan.is_complete());
        assert_eq!(plan.remaining(), 0);
    }

    #[test]
    fn unknown_subgoal_is_ignored() {
        let mut plan = CallPlan::new();
        plan.mark("does_not_exist", SubgoalStatus::Done);
        assert_eq!(plan.remaining(), 5);
    }
}
