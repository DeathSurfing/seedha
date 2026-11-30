use crate::agent::belief::Goal;
use crate::routing::IssueKind;

pub fn generate_brief(
    goal: &Goal,
    department: &str,
    complaint_id: Option<&str>,
    ask: &str,
) -> String {
    let mut brief = format!(
        "{} {}. {}.",
        goal.company,
        issue_phrase(&goal.issue),
        capitalize(department)
    );

    if let Some(complaint_id) = complaint_id.filter(|id| !id.is_empty()) {
        brief.push_str(&format!(" Complaint {complaint_id}."));
    }

    brief.push_str(&format!(" Ask for {ask}."));
    brief
}

fn issue_phrase(issue: &IssueKind) -> &'static str {
    match issue {
        IssueKind::BroadbandOutage => "broadband outage",
        IssueKind::MobileBilling => "mobile billing",
        IssueKind::SimSwap => "SIM swap",
        IssueKind::DthSignal => "DTH signal",
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal() -> Goal {
        Goal {
            company: "Airtel".into(),
            issue: IssueKind::BroadbandOutage,
            target_department: "broadband technical".into(),
            desired_outcome: "a line test and a credit note".into(),
        }
    }

    #[test]
    fn brief_names_the_department_complaint_and_ask() {
        let brief = generate_brief(
            &goal(),
            "broadband technical",
            Some("AIRTEL-4821"),
            "a line test and a credit note",
        );

        assert_eq!(
            brief,
            "Airtel broadband outage. Broadband technical. Complaint AIRTEL-4821. Ask for a line test and a credit note."
        );
    }

    #[test]
    fn brief_omits_a_missing_complaint_id() {
        let brief = generate_brief(&goal(), "broadband technical", None, "a line test");

        assert_eq!(
            brief,
            "Airtel broadband outage. Broadband technical. Ask for a line test."
        );
    }

    #[test]
    fn brief_omits_an_empty_complaint_id() {
        let brief = generate_brief(&goal(), "retention", Some(""), "a credit note");

        assert_eq!(
            brief,
            "Airtel broadband outage. Retention. Ask for a credit note."
        );
    }
}
