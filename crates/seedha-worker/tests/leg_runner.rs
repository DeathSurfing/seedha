use std::sync::{Arc, Mutex};

use chrono::Utc;
use seedha_adapters::model::{ModelClient, ModelError};
use seedha_adapters::speech::mock::MockSpeech;
use seedha_adapters::telephony::mock::MockTelephony;
use seedha_core::{
    CallBelief, ConsentRecord, Decision, EntryPoint, EscalationLevel, IssueKind, Menu,
};
use seedha_worker::leg_runner::{LegOutcome, LegRunner};
use seedha_worker::writer::{CallEventKind, CallEventRecord};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TRACE: &str = include_str!("../../../tests/traces/airtel-broadband-01.jsonl");
const MENU_PROMPT: &str =
    "For billing press 1. For broadband plans press 2. For general care press 0.";

#[derive(Default)]
struct ScriptedModel {
    prompts: Mutex<Vec<String>>,
}

impl ScriptedModel {
    fn prompts(&self) -> Vec<String> {
        self.prompts.lock().expect("model prompt log").clone()
    }
}

#[async_trait::async_trait]
impl ModelClient for ScriptedModel {
    async fn decide(
        &self,
        belief: &CallBelief,
        menu: Option<&Menu>,
    ) -> Result<Decision, ModelError> {
        assert_eq!(belief.goal.target_department, "broadband technical");

        let prompt = menu
            .expect("a menu decision always has a menu")
            .prompt
            .clone();
        self.prompts.lock().expect("model prompt log").push(prompt);

        Ok(Decision::Press {
            digit: '2',
            confidence: 0.92,
            reason: "broadband plans".into(),
        })
    }
}

fn entry(channel: &str, department: &str) -> EntryPoint {
    EntryPoint {
        id: Uuid::new_v4(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        channel: channel.into(),
        department: department.into(),
        level: EscalationLevel::FrontLine,
        expected_wait_s: 420,
        opens_at: 0,
        closes_at: 24,
        ask_template: "a line test and a credit note".into(),
        active: true,
    }
}

fn consent() -> Option<ConsentRecord> {
    Some(ConsentRecord::granted(Utc::now(), false))
}

fn runner(
    request_id: Uuid,
    leg_id: Uuid,
    entry: EntryPoint,
    telephony: Arc<MockTelephony>,
    model: Arc<ScriptedModel>,
) -> LegRunner {
    LegRunner::new(
        request_id,
        leg_id,
        entry,
        telephony,
        Arc::new(MockSpeech::new()),
        model,
        CancellationToken::new(),
    )
    .with_consent(consent())
    .with_user_phone("+919812345678")
}

#[tokio::test]
async fn the_runner_navigates_one_leg_to_a_human() {
    let telephony = Arc::new(
        MockTelephony::from_jsonl("airtel-broadband-01", TRACE, 1_000.0).expect("valid trace"),
    );
    let model = Arc::new(ScriptedModel::default());

    let outcome = runner(
        Uuid::new_v4(),
        Uuid::new_v4(),
        entry("b", "broadband technical"),
        telephony.clone(),
        model.clone(),
    )
    .run()
    .await;

    let LegOutcome::Human {
        leg,
        entry,
        elapsed_s,
        ..
    } = outcome
    else {
        panic!("expected a human, got {outcome:?}");
    };

    assert_eq!(elapsed_s, 90);
    assert_eq!(entry.channel, "b");
    assert_eq!(entry.department, "broadband technical");
    assert_eq!(telephony.pressed_digits(&leg), vec!['2']);
    assert_eq!(model.prompts(), vec![MENU_PROMPT]);
}

const REPEAT_TRACE: &str = r#"{"leg":"a","at_ms":500,"kind":"answered"}
{"leg":"a","at_ms":1000,"kind":"prompt","text":"For billing press 1. For broadband plans press 2. For an agent press 0.","options":[{"digit":"1","label":"billing"},{"digit":"2","label":"broadband plans"},{"digit":"0","label":"an agent"}]}
{"leg":"a","at_ms":2000,"kind":"media","text":"For billing press 1. For broadband plans press 2. For an agent press 0.","speech":1.0,"music":0.0}
{"leg":"a","at_ms":3000,"kind":"ended","reason":"completed"}
"#;

#[tokio::test]
async fn a_repeated_menu_after_a_press_is_not_ignored() {
    let telephony =
        Arc::new(MockTelephony::from_jsonl("repeat", REPEAT_TRACE, 1_000.0).expect("valid trace"));
    let model = Arc::new(ScriptedModel::default());

    let outcome = runner(
        Uuid::new_v4(),
        Uuid::new_v4(),
        entry("a", "broadband technical"),
        telephony.clone(),
        model.clone(),
    )
    .run()
    .await;

    let leg = outcome.leg().expect("a leg");

    assert_eq!(telephony.pressed_digits(&leg), vec!['2', '0']);
    assert_eq!(model.prompts().len(), 1);
}

#[tokio::test]
async fn the_runner_streams_ordered_events_to_the_request() {
    let request_id = Uuid::new_v4();
    let leg_id = Uuid::new_v4();
    let telephony = Arc::new(
        MockTelephony::from_jsonl("airtel-broadband-01", TRACE, 1_000.0).expect("valid trace"),
    );
    let (sender, mut receiver) = mpsc::unbounded_channel();

    let outcome = runner(
        request_id,
        leg_id,
        entry("b", "broadband technical"),
        telephony,
        Arc::new(ScriptedModel::default()),
    )
    .with_events(sender)
    .run()
    .await;

    assert!(matches!(outcome, LegOutcome::Human { .. }));

    let mut records = Vec::new();
    while let Ok(record) = receiver.try_recv() {
        records.push(record);
    }

    let kinds: Vec<CallEventKind> = records.iter().map(|record| record.kind).collect();
    assert_eq!(
        &kinds[..5],
        &[
            CallEventKind::Answered,
            CallEventKind::Prompt,
            CallEventKind::Decision,
            CallEventKind::Action,
            CallEventKind::Hold,
        ]
    );
    assert!(kinds.contains(&CallEventKind::HumanDetected));
    assert!(!kinds.contains(&CallEventKind::Verified));
    assert!(!kinds.contains(&CallEventKind::Ended));
    assert!(records.iter().all(|record| record.request_id == request_id));
    assert!(records.iter().all(|record| record.leg_id == leg_id));

    let human = records
        .iter()
        .find(|record| record.kind == CallEventKind::HumanDetected)
        .expect("a human event");
    assert_eq!(human.payload["target_department"], "broadband technical");
    assert_eq!(human.payload["elapsed_s"], 90);
    assert_eq!(
        human.payload["transcript"],
        "Yes, speaking. How can I help?"
    );
}

#[tokio::test]
async fn a_leg_that_never_reaches_a_human_ends_with_its_reason() {
    let telephony = Arc::new(
        MockTelephony::from_jsonl("airtel-broadband-01", TRACE, 1_000.0).expect("valid trace"),
    );
    let (sender, mut receiver) = mpsc::unbounded_channel();

    let outcome = runner(
        Uuid::new_v4(),
        Uuid::new_v4(),
        entry("c", "general care"),
        telephony,
        Arc::new(ScriptedModel::default()),
    )
    .with_events(sender)
    .run()
    .await;

    assert!(matches!(
        outcome,
        LegOutcome::Ended {
            reason: seedha_core::EndReason::NoHuman,
            ..
        }
    ));

    let mut records: Vec<CallEventRecord> = Vec::new();
    while let Ok(record) = receiver.try_recv() {
        records.push(record);
    }

    let last = records.last().expect("an ended record");
    assert_eq!(last.kind, CallEventKind::Ended);
    assert_eq!(last.payload["reason"], "no_human");
    assert_eq!(last.payload["state"], "ended");
}

#[tokio::test]
async fn a_runner_without_consent_does_not_dial() {
    let telephony = Arc::new(
        MockTelephony::from_jsonl("airtel-broadband-01", TRACE, 1_000.0).expect("valid trace"),
    );

    let outcome = LegRunner::new(
        Uuid::new_v4(),
        Uuid::new_v4(),
        entry("b", "broadband technical"),
        telephony.clone(),
        Arc::new(MockSpeech::new()),
        Arc::new(ScriptedModel::default()),
        CancellationToken::new(),
    )
    .with_user_phone("+919812345678")
    .run()
    .await;

    let LegOutcome::Failed { error, .. } = outcome else {
        panic!("a missing consent must fail the leg, got {outcome:?}");
    };

    assert_eq!(error, "consent gate: no consent record");
    assert!(telephony.agent_legs().is_empty());
    assert!(telephony.user_legs().is_empty());
}
