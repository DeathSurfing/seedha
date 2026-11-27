use std::sync::{Arc, Mutex};

use seedha_adapters::model::{ModelClient, ModelError};
use seedha_adapters::speech::mock::MockSpeech;
use seedha_adapters::telephony::mock::MockTelephony;
use seedha_core::{CallBelief, Decision, EntryPoint, EscalationLevel, IssueKind, Menu};
use seedha_worker::leg_runner::{LegOutcome, LegRunner};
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

#[tokio::test]
async fn the_runner_navigates_one_leg_to_a_human() {
    let telephony = Arc::new(
        MockTelephony::from_jsonl("airtel-broadband-01", TRACE, 1_000.0).expect("valid trace"),
    );
    let model = Arc::new(ScriptedModel::default());

    let outcome = LegRunner::new(
        Uuid::new_v4(),
        entry("b", "broadband technical"),
        telephony.clone(),
        Arc::new(MockSpeech::new()),
        model.clone(),
        CancellationToken::new(),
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

    let outcome = LegRunner::new(
        Uuid::new_v4(),
        entry("a", "broadband technical"),
        telephony.clone(),
        Arc::new(MockSpeech::new()),
        model.clone(),
        CancellationToken::new(),
    )
    .run()
    .await;

    let leg = outcome.leg().expect("a leg");

    assert_eq!(telephony.pressed_digits(&leg), vec!['2', '0']);
    assert_eq!(model.prompts().len(), 1);
}
