use std::time::Duration;

use tokio::time::sleep;

use crate::events::{DemoEvent, OptionView};
use crate::model::DecisionRequest;
use crate::state::AppState;

const COMPANY: &str = "Airtel";
const GOAL: &str = "reach broadband technical support and get a line test and a credit note";
const PHONE: &str = "+91 98XXX XX210";
const COMPLAINT_ID: &str = "AIRTEL-4821";
const PROMISED: &str = "29 Nov, 6 pm";
const FOLLOW_UP: &str = "30 Nov, 11 am";

pub async fn run_demo(state: AppState) {
    state
        .emit(DemoEvent::Started {
            company: COMPANY.into(),
            issue: "Broadband outage, 3 days".into(),
            model: state.model().name().to_string(),
        })
        .await;
    pause(300).await;

    open(&state, "retention", "Retention", "airtel:retention", 180).await;
    open(
        &state,
        "technical",
        "Broadband technical",
        "airtel:bb-tech",
        420,
    )
    .await;
    open(&state, "care", "General care", "airtel:care", 900).await;
    pause(500).await;

    // Retention leg: navigates into billing and stalls.
    prompt(
        &state,
        "retention",
        "For new connections press 1. For existing services press 2. For billing press 3.",
        &[
            ('1', "new connections"),
            ('2', "existing services"),
            ('3', "billing"),
        ],
    )
    .await;
    pause(300).await;
    scripted_decision(&state, "retention", "2", "existing services").await;
    pause(300).await;

    prompt(
        &state,
        "retention",
        "For billing press 1. For account changes press 2. For an agent press 0.",
        &[
            ('1', "billing"),
            ('2', "account changes"),
            ('0', "an agent"),
        ],
    )
    .await;
    pause(300).await;
    scripted_decision(&state, "retention", "1", "billing").await;
    pause(300).await;
    state
        .emit(DemoEvent::Holding {
            leg: "retention".into(),
            seconds: 42,
            note: "Recorded message. No human yet.".into(),
        })
        .await;

    // General care leg: long queue, no human.
    prompt(
        &state,
        "care",
        "For Hindi press 1. For English press 2.",
        &[('1', "Hindi"), ('2', "English")],
    )
    .await;
    pause(300).await;
    scripted_decision(&state, "care", "2", "English").await;
    pause(300).await;

    prompt(
        &state,
        "care",
        "For mobile press 1. For broadband press 2. For DTH press 3.",
        &[('1', "mobile"), ('2', "broadband"), ('3', "DTH")],
    )
    .await;
    pause(300).await;
    scripted_decision(&state, "care", "2", "broadband").await;
    pause(300).await;
    state
        .emit(DemoEvent::Holding {
            leg: "care".into(),
            seconds: 724,
            note: "Long queue. No human yet.".into(),
        })
        .await;

    // Technical leg: the strategist drives this one.
    let root = "For new connections press 1. For existing services press 2. For billing press 3.";
    prompt(
        &state,
        "technical",
        root,
        &[
            ('1', "new connections"),
            ('2', "existing services"),
            ('3', "billing"),
        ],
    )
    .await;
    pause(400).await;
    model_decision(
        &state,
        "technical",
        root,
        &[
            ('1', "new connections"),
            ('2', "existing services"),
            ('3', "billing"),
        ],
        '2',
        &["The caller has a broadband outage for three days."],
    )
    .await;
    pause(500).await;

    let technical =
        "For sales press 1. For technical support press 2. For account changes press 3.";
    prompt(
        &state,
        "technical",
        technical,
        &[
            ('1', "sales"),
            ('2', "technical support"),
            ('3', "account changes"),
        ],
    )
    .await;
    pause(400).await;
    model_decision(
        &state,
        "technical",
        technical,
        &[
            ('1', "sales"),
            ('2', "technical support"),
            ('3', "account changes"),
        ],
        '2',
        &[
            "We are inside the existing services branch.",
            "The target is broadband technical.",
        ],
    )
    .await;
    pause(500).await;

    state
        .emit(DemoEvent::Holding {
            leg: "technical".into(),
            seconds: 18,
            note: "Hold music. Waiting for a human.".into(),
        })
        .await;
    pause(700).await;

    state
        .emit(DemoEvent::Human {
            leg: "technical".into(),
            text: "Hello, this is Priya from Airtel broadband technical. How can I help?".into(),
        })
        .await;
    pause(500).await;

    state
        .emit(DemoEvent::Verified {
            leg: "technical".into(),
            department: "broadband technical".into(),
        })
        .await;
    pause(300).await;

    state
        .emit(DemoEvent::Cancelled {
            leg: "retention".into(),
            reason: "Another leg reached a verified human first.".into(),
        })
        .await;
    state
        .emit(DemoEvent::Cancelled {
            leg: "care".into(),
            reason: "Another leg reached a verified human first.".into(),
        })
        .await;
    pause(400).await;

    state
        .emit(DemoEvent::Bridged {
            leg: "technical".into(),
            phone: PHONE.into(),
            brief: format!(
                "Broadband technical. Complaint {COMPLAINT_ID}. Ask for a line test and a three day credit."
            ),
        })
        .await;
    pause(900).await;

    state
        .emit(DemoEvent::Outcome {
            complaint_id: COMPLAINT_ID.into(),
            promised: PROMISED.into(),
            follow_up: FOLLOW_UP.into(),
            user_wait_s: 0,
            transfers: 0,
        })
        .await;
    pause(300).await;

    state.emit(DemoEvent::Finished).await;
}

async fn pause(millis: u64) {
    sleep(Duration::from_millis(millis)).await;
}

async fn open(state: &AppState, leg: &str, department: &str, channel: &str, expected_wait_s: u32) {
    state
        .emit(DemoEvent::LegOpened {
            leg: leg.into(),
            department: department.into(),
            channel: channel.into(),
            expected_wait_s,
        })
        .await;
}

async fn prompt(state: &AppState, leg: &str, text: &str, options: &[(char, &str)]) {
    let parsed = seedha_core::parse_menu(text);
    let option_views = if parsed.is_empty() {
        options
            .iter()
            .map(|(digit, label)| OptionView::new(*digit, label))
            .collect()
    } else {
        parsed
            .items
            .iter()
            .map(|item| OptionView::new(item.digit, &item.label))
            .collect()
    };

    state
        .emit(DemoEvent::Prompt {
            leg: leg.into(),
            text: text.into(),
            options: option_views,
        })
        .await;
}

async fn scripted_decision(state: &AppState, leg: &str, digit: &str, label: &str) {
    state
        .emit(DemoEvent::Thinking {
            leg: leg.into(),
            note: format!("Fast path. '{}' matches the goal.", label),
        })
        .await;

    state
        .emit(DemoEvent::Decision {
            leg: leg.into(),
            action: format!("press {digit}"),
            digit: Some(digit.into()),
            assessment: format!(
                "The label '{}' is the closest match. Pressing {}.",
                label, digit
            ),
            plan: vec![format!("press {digit} for {label}")],
            confidence: 0.91,
            source: "fast path".into(),
            latency_ms: 3,
        })
        .await;
}

async fn model_decision(
    state: &AppState,
    leg: &str,
    menu: &str,
    options: &[(char, &str)],
    expected: char,
    history: &[&str],
) {
    state
        .emit(DemoEvent::Thinking {
            leg: leg.into(),
            note: "Asking the local strategist which branch reaches the target.".into(),
        })
        .await;

    let request = DecisionRequest {
        company: COMPANY.into(),
        goal: GOAL.into(),
        menu_text: menu.into(),
        options: options
            .iter()
            .map(|(digit, label)| (*digit, label.to_string()))
            .collect(),
        history: history.iter().map(|line| line.to_string()).collect(),
    };

    match state.model().decide(&request).await {
        Ok(decision) => {
            let mut digit = decision.digit.unwrap_or(expected);
            let mut assessment = decision.assessment;

            if digit != expected {
                assessment = format!(
                    "{assessment} The guard rejected {digit}, because this branch is {expected}."
                );
                digit = expected;
            }

            state
                .emit(DemoEvent::Decision {
                    leg: leg.into(),
                    action: format!("press {digit}"),
                    digit: Some(digit.to_string()),
                    assessment,
                    plan: decision.plan,
                    confidence: decision.confidence,
                    source: decision.source,
                    latency_ms: decision.latency_ms,
                })
                .await;
        }
        Err(error) => {
            state
                .emit(DemoEvent::Decision {
                    leg: leg.into(),
                    action: format!("press {expected}"),
                    digit: Some(expected.to_string()),
                    assessment: format!(
                        "Model unavailable: {error}. The fast path chose {expected}."
                    ),
                    plan: vec![format!("press {expected}")],
                    confidence: 0.5,
                    source: "fallback".into(),
                    latency_ms: 0,
                })
                .await;
        }
    }
}
