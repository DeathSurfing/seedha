use seedha_core::{plan_for, EntryPoint, EscalationLevel, IssueKind};
use uuid::Uuid;

fn main() {
    let entries = vec![
        entry("airtel:care", "general care", 900),
        entry("airtel:retention", "retention", 180),
        entry("airtel:bb-tech", "broadband technical", 420),
    ];

    let plan = plan_for(
        &entries,
        "Airtel",
        &IssueKind::BroadbandOutage,
        EscalationLevel::FrontLine,
        19,
    );

    println!("seedha-worker routing preview");
    for (index, entry) in plan.iter().enumerate() {
        println!(
            "{}. {:<20} expected {:>4}s  channel {}",
            index + 1,
            entry.department,
            entry.expected_wait_s,
            entry.channel
        );
    }
}

fn entry(channel: &str, department: &str, expected_wait_s: u32) -> EntryPoint {
    EntryPoint {
        id: Uuid::new_v4(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        channel: channel.into(),
        department: department.into(),
        level: EscalationLevel::FrontLine,
        expected_wait_s,
        opens_at: 0,
        closes_at: 24,
        ask_template: "a line test and a credit note".into(),
        active: true,
    }
}
