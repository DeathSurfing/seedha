use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, Utc};
use seedha_adapters::model::{ModelClient, ModelError};
use seedha_adapters::speech::mock::MockSpeech;
use seedha_adapters::telephony::mock::MockTelephony;
use seedha_adapters::telephony::Telephony;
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

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 27).expect("fixed date")
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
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
    .with_today(today())
}

#[tokio::test]
async fn the_runner_verifies_the_department_and_bridges() {
    let telephony = Arc::new(
        MockTelephony::from_jsonl("airtel-broadband-01", TRACE, 1_000.0).expect("valid trace"),
    );
    let user = telephony
        .dial_user(Uuid::new_v4(), "+919812345678")
        .await
        .expect("the user leg");
    let model = Arc::new(ScriptedModel::default());

    let outcome = runner(
        Uuid::new_v4(),
        Uuid::new_v4(),
        entry("b", "broadband technical"),
        telephony.clone(),
        model.clone(),
    )
    .with_user_leg(user)
    .run()
    .await;

    let LegOutcome::Bridged {
        leg,
        entry,
        elapsed_s,
        brief,
        outcome,
    } = outcome
    else {
        panic!("expected a bridge, got {outcome:?}");
    };

    let brief = brief.expect("a generated brief");
    assert_eq!(
        brief,
        "Airtel broadband outage. Broadband technical. Ask for a line test and a credit note."
    );
    assert_eq!(elapsed_s, 92);
    assert_eq!(entry.channel, "b");
    assert_eq!(entry.department, "broadband technical");
    let outcome = outcome.expect("a captured outcome");
    assert_eq!(outcome.complaint_id.as_deref(), Some("AIRTEL-4821"));
    assert_eq!(outcome.promised_at, Some(date(2026, 11, 29)));
    assert_eq!(telephony.pressed_digits(&leg), vec!['2']);
    assert_eq!(model.prompts(), vec![MENU_PROMPT]);
    assert_eq!(telephony.bridges(), vec![(leg, user)]);
    assert_eq!(
        telephony.spoken_clips(&leg)[0].bytes,
        b"Am I through to the broadband technical team?".to_vec()
    );
    assert_eq!(
        telephony.spoken_clips(&user)[0].bytes,
        brief.as_bytes(),
        "the user hears the brief before joining"
    );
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
    let user = telephony
        .dial_user(Uuid::new_v4(), "+919812345678")
        .await
        .expect("the user leg");
    let (sender, mut receiver) = mpsc::unbounded_channel();

    let outcome = runner(
        request_id,
        leg_id,
        entry("b", "broadband technical"),
        telephony,
        Arc::new(ScriptedModel::default()),
    )
    .with_user_leg(user)
    .with_events(sender)
    .run()
    .await;

    assert!(matches!(outcome, LegOutcome::Bridged { .. }));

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
    assert!(kinds.contains(&CallEventKind::Verified));
    assert!(kinds.contains(&CallEventKind::Brief));
    assert!(kinds.contains(&CallEventKind::Bridged));
    assert!(kinds.contains(&CallEventKind::Outcome));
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

    let verified = records
        .iter()
        .find(|record| record.kind == CallEventKind::Verified)
        .expect("a verified event");
    assert_eq!(verified.payload["ok"], true);
    assert_eq!(
        verified.payload["reply"],
        "Yes, this is Priya from broadband technical. How can I help?"
    );

    let brief = records
        .iter()
        .find(|record| record.kind == CallEventKind::Brief)
        .expect("a brief event");
    assert_eq!(
        brief.payload["text"],
        "Airtel broadband outage. Broadband technical. Ask for a line test and a credit note."
    );

    let outcome = records
        .iter()
        .find(|record| record.kind == CallEventKind::Outcome)
        .expect("an outcome event");
    assert_eq!(outcome.payload["outcome"]["complaint_id"], "AIRTEL-4821");
    assert_eq!(outcome.payload["outcome"]["promised_at"], "2026-11-29");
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

const WRONG_DEPARTMENT_TRACE: &str = r#"{"leg":"a","at_ms":500,"kind":"answered"}
{"leg":"a","at_ms":1000,"kind":"media","text":"Hello, this is Priya. How can I help you?","speech":1.0,"music":0.0}
{"leg":"a","at_ms":1500,"kind":"media","text":"Yes, speaking. How can I help?","speech":1.0,"music":0.0}
{"leg":"a","at_ms":2000,"kind":"media","text":"No, this is billing.","speech":1.0,"music":0.0}
{"leg":"a","at_ms":2500,"kind":"ended","reason":"completed"}
"#;

#[tokio::test]
async fn a_wrong_department_never_bridges() {
    let telephony = Arc::new(
        MockTelephony::from_jsonl("wrong-department", WRONG_DEPARTMENT_TRACE, 1_000.0)
            .expect("valid trace"),
    );
    let user = telephony
        .dial_user(Uuid::new_v4(), "+919812345678")
        .await
        .expect("the user leg");
    let (sender, mut receiver) = mpsc::unbounded_channel();

    let outcome = runner(
        Uuid::new_v4(),
        Uuid::new_v4(),
        entry("a", "broadband technical"),
        telephony.clone(),
        Arc::new(ScriptedModel::default()),
    )
    .with_user_leg(user)
    .with_events(sender)
    .run()
    .await;

    let LegOutcome::Ended { leg, .. } = outcome else {
        panic!("a wrong department must not bridge, got {outcome:?}");
    };

    assert!(telephony.bridges().is_empty());
    assert!(telephony.spoken_clips(&leg).iter().any(|clip| clip.bytes
        == b"Could you transfer me to the broadband technical team, please?".to_vec()));

    let mut records = Vec::new();
    while let Ok(record) = receiver.try_recv() {
        records.push(record);
    }

    let verified = records
        .iter()
        .find(|record| record.kind == CallEventKind::Verified)
        .expect("a verified event");
    assert_eq!(verified.payload["ok"], false);
    assert_eq!(verified.payload["reply"], "No, this is billing.");
    assert_eq!(verified.payload["reason"], "rejected");
    assert!(!records
        .iter()
        .any(|record| record.kind == CallEventKind::Bridged));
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
