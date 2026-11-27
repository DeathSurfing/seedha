use std::sync::Arc;

use chrono::Utc;
use seedha_adapters::model::{ModelClient, ModelError};
use seedha_adapters::speech::mock::MockSpeech;
use seedha_adapters::telephony::mock::MockTelephony;
use seedha_adapters::telephony::{Telephony, TelephonyError};
use seedha_core::{
    disclosure, CallBelief, ConsentRecord, Decision, EntryPoint, EscalationLevel, IssueKind, Menu,
};
use seedha_worker::leg_runner::LegOutcome;
use seedha_worker::supervisor::{supervise, CallContext, LegSpec};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TRACE: &str = include_str!("../../../tests/traces/airtel-broadband-01.jsonl");

struct ScriptedModel;

#[async_trait::async_trait]
impl ModelClient for ScriptedModel {
    async fn decide(
        &self,
        belief: &CallBelief,
        menu: Option<&Menu>,
    ) -> Result<Decision, ModelError> {
        assert_eq!(belief.goal.target_department, "broadband technical");
        assert!(menu.is_some());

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
async fn leg_b_wins_at_ninety_seconds_and_cancels_a_and_c() {
    let telephony = Arc::new(
        MockTelephony::from_jsonl("airtel-broadband-01", TRACE, 1_000.0).expect("valid trace"),
    );

    let legs = [
        entry("a", "general care"),
        entry("b", "broadband technical"),
        entry("c", "general care"),
    ]
    .into_iter()
    .map(|entry| LegSpec::new(Uuid::new_v4(), entry))
    .collect();

    let consent = ConsentRecord::granted(Utc::now(), false);

    let result = supervise(
        CallContext {
            request_id: Uuid::new_v4(),
            user_phone: "+919812345678".into(),
            consent: Some(consent),
        },
        legs,
        telephony.clone(),
        Arc::new(MockSpeech::new()),
        Arc::new(ScriptedModel),
        CancellationToken::new(),
        None,
    )
    .await;

    assert_eq!(result.outcomes.len(), 3);
    assert!(result.bridged());

    let users = telephony.user_legs();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].1, "+919812345678");
    let clips = telephony.spoken_clips(&users[0].0);
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0].bytes, disclosure().as_bytes());
    assert_eq!(
        clips[1].bytes,
        b"Airtel broadband outage. Broadband technical. Ask for a line test and a credit note."
            .to_vec()
    );

    let LegOutcome::Bridged {
        entry,
        elapsed_s,
        brief,
        outcome,
        ..
    } = result.winner.clone().expect("a winner")
    else {
        panic!("the winner must be bridged");
    };

    assert_eq!(entry.channel, "b");
    assert_eq!(elapsed_s, 92);
    assert_eq!(
        brief.as_deref(),
        Some(
            "Airtel broadband outage. Broadband technical. Ask for a line test and a credit note."
        )
    );
    assert_eq!(
        outcome.and_then(|outcome| outcome.complaint_id),
        Some("AIRTEL-4821".into())
    );
    assert_eq!(result.cancelled, 2);

    let mut cancelled: Vec<&str> = result
        .outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            LegOutcome::Cancelled { entry, .. } => Some(entry.channel.as_str()),
            _ => None,
        })
        .collect();
    cancelled.sort_unstable();

    assert_eq!(cancelled, vec!["a", "c"]);

    for outcome in &result.outcomes {
        if let LegOutcome::Cancelled { leg: Some(leg), .. } = outcome {
            assert_eq!(
                telephony.press(leg, '1').await.expect_err("cancelled leg"),
                TelephonyError::Ended(*leg)
            );
        }
    }
}
