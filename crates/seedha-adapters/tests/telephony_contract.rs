use seedha_adapters::telephony::mock::MockTelephony;
use seedha_adapters::telephony::{AudioClip, Telephony, TelephonyEvent};
use seedha_core::{EntryPoint, EscalationLevel, IssueKind};
use uuid::Uuid;

const TRACE: &str = r#"
{"leg":"a","at_ms":100,"kind":"answered"}
{"leg":"a","at_ms":200,"kind":"prompt","text":"For billing press 1. For broadband technical support press 2.","options":[{"digit":"1","label":"billing"},{"digit":"2","label":"broadband technical support"}]}
{"leg":"a","at_ms":5000,"kind":"ended","reason":"completed"}
"#;

fn entry() -> EntryPoint {
    EntryPoint {
        id: Uuid::new_v4(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        channel: "a".into(),
        department: "broadband technical".into(),
        level: EscalationLevel::FrontLine,
        expected_wait_s: 420,
        opens_at: 0,
        closes_at: 24,
        ask_template: "a line test and a credit note".into(),
        active: true,
    }
}

#[tokio::test]
async fn the_mock_speaks_the_telephony_contract() {
    let telephony = MockTelephony::from_jsonl("contract", TRACE, 1_000.0).expect("valid trace");
    let mut events = telephony.subscribe();

    let handle = telephony
        .dial(Uuid::new_v4(), &entry())
        .await
        .expect("dial returns a handle");

    let (text, options) = loop {
        match events.recv().await.expect("telephony stream stays open") {
            TelephonyEvent::Prompt { leg, text, options } => {
                assert_eq!(leg, handle);
                break (text, options);
            }
            TelephonyEvent::Answered { .. } => continue,
            other => panic!("expected the first prompt, got {other:?}"),
        }
    };

    assert_eq!(
        text,
        "For billing press 1. For broadband technical support press 2."
    );
    assert_eq!(options.len(), 2);
    assert_eq!(options[1].digit, '2');
    assert_eq!(options[1].label, "broadband technical support");

    telephony.press(&handle, '2').await.expect("press");
    assert_eq!(telephony.pressed_digits(&handle), vec!['2']);

    telephony
        .speak(
            &handle,
            AudioClip {
                bytes: b"hello".to_vec(),
                sample_rate: 8_000,
            },
        )
        .await
        .expect("speak");
    assert_eq!(telephony.spoken_clips(&handle).len(), 1);

    telephony.hangup(&handle).await.expect("hangup");

    loop {
        match events.recv().await.expect("stream still has the end event") {
            TelephonyEvent::Ended { leg, reason } => {
                assert_eq!(leg, handle);
                assert_eq!(reason, seedha_core::EndReason::Cancelled);
                break;
            }
            _ => continue,
        }
    }
}

#[tokio::test]
async fn the_mock_rejects_an_unknown_leg() {
    let telephony = MockTelephony::from_jsonl("contract", TRACE, 1_000.0).expect("valid trace");
    let unknown = seedha_adapters::telephony::LegHandle::new(Uuid::new_v4());

    let error = telephony
        .press(&unknown, '1')
        .await
        .expect_err("unknown leg");

    assert_eq!(
        error,
        seedha_adapters::telephony::TelephonyError::UnknownLeg(unknown)
    );
}

#[tokio::test]
async fn the_mock_dials_the_user_without_a_trace() {
    let telephony = MockTelephony::from_jsonl("contract", TRACE, 1_000.0).expect("valid trace");
    let mut events = telephony.subscribe();

    let user = telephony
        .dial_user(Uuid::new_v4(), "+919812345678")
        .await
        .expect("a user handle");

    assert_eq!(
        telephony.user_legs(),
        vec![(user, "+919812345678".to_string())]
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), events.recv())
            .await
            .is_err()
    );

    telephony
        .speak(
            &user,
            AudioClip {
                bytes: b"hello".to_vec(),
                sample_rate: 8_000,
            },
        )
        .await
        .expect("speak to the user");
    assert_eq!(telephony.spoken_clips(&user).len(), 1);

    let agent = telephony
        .dial(Uuid::new_v4(), &entry())
        .await
        .expect("the agent leg");
    telephony.bridge(&agent, &user).await.expect("bridge");

    assert_eq!(telephony.bridges(), vec![(agent, user)]);
}
