use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationLevel {
    FrontLine = 1,
    Nodal = 2,
    Appellate = 3,
}

impl EscalationLevel {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn next(self) -> Self {
        match self {
            Self::FrontLine => Self::Nodal,
            Self::Nodal => Self::Appellate,
            Self::Appellate => Self::Appellate,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    BroadbandOutage,
    MobileBilling,
    SimSwap,
    DthSignal,
}

impl IssueKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::BroadbandOutage => "broadband_outage",
            Self::MobileBilling => "mobile_billing",
            Self::SimSwap => "sim_swap",
            Self::DthSignal => "dth_signal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntryPoint {
    pub id: Uuid,
    pub company: String,
    pub issue_kind: IssueKind,
    pub channel: String,
    pub department: String,
    pub level: EscalationLevel,
    pub expected_wait_s: u32,
    pub opens_at: u8,
    pub closes_at: u8,
    pub ask_template: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutePlan {
    pub request_id: Uuid,
    pub entries: Vec<EntryPoint>,
}

impl RoutePlan {
    pub fn winner(&self) -> Option<&EntryPoint> {
        self.entries.first()
    }
}

pub fn plan(entries: &[EntryPoint], stage: EscalationLevel, hour_ist: u8) -> Vec<EntryPoint> {
    let mut eligible: Vec<EntryPoint> = entries
        .iter()
        .filter(|entry| entry.active)
        .filter(|entry| entry.level.as_u8() <= stage.as_u8())
        .filter(|entry| entry.opens_at <= hour_ist && hour_ist < entry.closes_at)
        .cloned()
        .collect();

    eligible.sort_by_key(|entry| {
        (
            entry.expected_wait_s,
            std::cmp::Reverse(entry.level.as_u8()),
        )
    });
    eligible
}

pub fn plan_for(
    entries: &[EntryPoint],
    company: &str,
    issue: &IssueKind,
    stage: EscalationLevel,
    hour_ist: u8,
) -> Vec<EntryPoint> {
    let matching: Vec<EntryPoint> = entries
        .iter()
        .filter(|entry| entry.company == company && &entry.issue_kind == issue)
        .cloned()
        .collect();

    plan(&matching, stage, hour_ist)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(channel: &str, level: EscalationLevel, wait: u32) -> EntryPoint {
        EntryPoint {
            id: Uuid::new_v4(),
            company: "Airtel".into(),
            issue_kind: IssueKind::BroadbandOutage,
            channel: channel.into(),
            department: channel.into(),
            level,
            expected_wait_s: wait,
            opens_at: 0,
            closes_at: 24,
            ask_template: "a line test".into(),
            active: true,
        }
    }

    #[test]
    fn front_line_stops_before_nodal() {
        let entries = vec![
            entry("care", EscalationLevel::FrontLine, 900),
            entry("nodal", EscalationLevel::Nodal, 60),
        ];

        let plan = plan(&entries, EscalationLevel::FrontLine, 10);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].channel, "care");
    }

    #[test]
    fn nodal_is_available_at_stage_two() {
        let entries = vec![
            entry("care", EscalationLevel::FrontLine, 900),
            entry("nodal", EscalationLevel::Nodal, 60),
        ];

        let plan = plan(&entries, EscalationLevel::Nodal, 10);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].channel, "nodal");
    }

    #[test]
    fn faster_entry_ranks_first() {
        let entries = vec![
            entry("care", EscalationLevel::FrontLine, 900),
            entry("retention", EscalationLevel::FrontLine, 180),
            entry("technical", EscalationLevel::FrontLine, 420),
        ];

        let plan = plan(&entries, EscalationLevel::FrontLine, 10);
        let order: Vec<&str> = plan.iter().map(|e| e.channel.as_str()).collect();
        assert_eq!(order, vec!["retention", "technical", "care"]);
    }

    #[test]
    fn closed_entry_is_filtered_out() {
        let mut night = entry("night-desk", EscalationLevel::FrontLine, 60);
        night.opens_at = 22;
        night.closes_at = 6;

        let plan = plan(&[night], EscalationLevel::FrontLine, 10);
        assert!(plan.is_empty());
    }

    #[test]
    fn inactive_entry_is_filtered_out() {
        let mut disabled = entry("disabled", EscalationLevel::FrontLine, 60);
        disabled.active = false;

        let plan = plan(&[disabled], EscalationLevel::FrontLine, 10);
        assert!(plan.is_empty());
    }

    #[test]
    fn unknown_company_returns_empty() {
        let entries = vec![entry("care", EscalationLevel::FrontLine, 900)];
        let plan = plan_for(
            &entries,
            "Unknown",
            &IssueKind::BroadbandOutage,
            EscalationLevel::FrontLine,
            10,
        );
        assert!(plan.is_empty());
    }
}
