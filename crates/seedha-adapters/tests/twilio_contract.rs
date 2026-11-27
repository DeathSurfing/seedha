use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use seedha_adapters::telephony::twilio::{
    twiml, CreateCall, TwilioConfig, TwilioHttp, TwilioTelephony,
};
use seedha_adapters::telephony::{AudioClip, Telephony, TelephonyError, TelephonyEvent};
use seedha_core::menu::MenuItem;
use seedha_core::{EndReason, EntryPoint, EscalationLevel, IssueKind};
use serde_json::json;
use uuid::Uuid;

#[derive(Default)]
struct FakeState {
    created: Vec<(CreateCall, String)>,
    redirects: Vec<(String, String)>,
    completed: Vec<String>,
}

#[derive(Default)]
struct FakeTwilioHttp {
    state: Mutex<FakeState>,
}

impl FakeTwilioHttp {
    fn created(&self) -> Vec<(CreateCall, String)> {
        self.state.lock().expect("fake twilio").created.clone()
    }

    fn redirects(&self) -> Vec<(String, String)> {
        self.state.lock().expect("fake twilio").redirects.clone()
    }

    fn completed(&self) -> Vec<String> {
        self.state.lock().expect("fake twilio").completed.clone()
    }
}

#[async_trait]
impl TwilioHttp for FakeTwilioHttp {
    async fn create_call(&self, call: &CreateCall) -> Result<String, TelephonyError> {
        let mut state = self.state.lock().expect("fake twilio");
        let call_sid = format!("CA{:04}", state.created.len() + 1);
        state.created.push((call.clone(), call_sid.clone()));
        Ok(call_sid)
    }

    async fn redirect_call(&self, call_sid: &str, twiml: &str) -> Result<(), TelephonyError> {
        self.state
            .lock()
            .expect("fake twilio")
            .redirects
            .push((call_sid.to_string(), twiml.to_string()));
        Ok(())
    }

    async fn complete_call(&self, call_sid: &str) -> Result<(), TelephonyError> {
        self.state
            .lock()
            .expect("fake twilio")
            .completed
            .push(call_sid.to_string());
        Ok(())
    }
}

fn telephony() -> (TwilioTelephony, Arc<FakeTwilioHttp>) {
    let http = Arc::new(FakeTwilioHttp::default());
    let telephony = TwilioTelephony::with_http(
        TwilioConfig {
            account_sid: "AC_test".into(),
            auth_token: "test_token".into(),
            from_number: "+911800000000".into(),
            webhook_base_url: "https://seedha.example/".into(),
            numbers: std::collections::HashMap::new(),
        },
        http.clone(),
    );

    (telephony, http)
}

fn entry(channel: &str) -> EntryPoint {
    EntryPoint {
        id: Uuid::new_v4(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        channel: channel.into(),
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
async fn dial_posts_the_call_and_the_webhooks() {
    let (telephony, http) = telephony();

    let handle = telephony
        .dial(Uuid::new_v4(), &entry("+911800123456"))
        .await
        .expect("dial");

    assert_eq!(
        http.created(),
        vec![(
            CreateCall {
                to: "+911800123456".into(),
                from: "+911800000000".into(),
                url: format!("https://seedha.example/twilio/voice?leg={handle}"),
                status_callback: format!("https://seedha.example/twilio/status?leg={handle}"),
            },
            "CA0001".into(),
        )]
    );
}

#[tokio::test]
async fn dial_user_posts_the_call_to_the_users_number() {
    let (telephony, http) = telephony();

    let handle = telephony
        .dial_user(Uuid::new_v4(), "+919812345678")
        .await
        .expect("dial the user");

    assert_eq!(
        http.created(),
        vec![(
            CreateCall {
                to: "+919812345678".into(),
                from: "+911800000000".into(),
                url: format!("https://seedha.example/twilio/voice?leg={handle}"),
                status_callback: format!("https://seedha.example/twilio/status?leg={handle}"),
            },
            "CA0001".into(),
        )]
    );
}

#[tokio::test]
async fn dial_resolves_a_logical_channel_to_an_e164_number() {
    let http = Arc::new(FakeTwilioHttp::default());
    let telephony = TwilioTelephony::with_http(
        TwilioConfig {
            account_sid: "AC_test".into(),
            auth_token: "test_token".into(),
            from_number: "+911800000000".into(),
            webhook_base_url: "https://seedha.example/".into(),
            numbers: std::collections::HashMap::from([(
                "airtel:bb-tech".into(),
                "+911800123456".into(),
            )]),
        },
        http.clone(),
    );

    let handle = telephony
        .dial(Uuid::new_v4(), &entry("airtel:bb-tech"))
        .await
        .expect("dial");

    assert_eq!(
        http.created()[0].0.to,
        "+911800123456",
        "the logical channel must resolve to a dialable number"
    );
    assert!(handle.to_string().contains('-'));
}

#[tokio::test]
async fn dial_refuses_an_unmapped_logical_channel() {
    let (telephony, _) = telephony();

    let error = telephony
        .dial(Uuid::new_v4(), &entry("airtel:bb-tech"))
        .await
        .expect_err("no number is mapped");

    assert!(error.to_string().contains("no number mapped"));
}

#[tokio::test]
async fn press_redirects_the_call_with_play_digits() {
    let (telephony, http) = telephony();
    let handle = telephony
        .dial(Uuid::new_v4(), &entry("+911800123456"))
        .await
        .expect("dial");

    telephony.press(&handle, '2').await.expect("press");

    assert_eq!(
        http.redirects(),
        vec![(
            "CA0001".into(),
            r#"<Response><Play digits="2"/></Response>"#.into(),
        )]
    );
}

#[tokio::test]
async fn speak_redirects_the_call_with_say() {
    let (telephony, http) = telephony();
    let handle = telephony
        .dial(Uuid::new_v4(), &entry("+911800123456"))
        .await
        .expect("dial");

    telephony
        .speak(
            &handle,
            AudioClip {
                bytes: br#"This call is assisted by Seedha & it is <not> a "human"."#.to_vec(),
                sample_rate: 8_000,
            },
        )
        .await
        .expect("speak");

    assert_eq!(
        http.redirects(),
        vec![(
            "CA0001".into(),
            "<Response><Say>This call is assisted by Seedha &amp; it is &lt;not&gt; a \
             &quot;human&quot;.</Say></Response>"
                .into(),
        )]
    );
}

#[tokio::test]
async fn bridge_puts_both_calls_in_one_conference() {
    let (telephony, http) = telephony();
    let agent = telephony
        .dial(Uuid::new_v4(), &entry("+911800123456"))
        .await
        .expect("dial the agent leg");
    let user = telephony
        .dial(Uuid::new_v4(), &entry("+919812345678"))
        .await
        .expect("dial the user leg");

    telephony.bridge(&agent, &user).await.expect("bridge");

    let conference =
        format!(r#"<Response><Dial><Conference>seedha-{agent}</Conference></Dial></Response>"#);
    assert_eq!(
        http.redirects(),
        vec![
            ("CA0001".into(), conference.clone()),
            ("CA0002".into(), conference),
        ]
    );
}

#[tokio::test]
async fn hangup_completes_the_call() {
    let (telephony, http) = telephony();
    let handle = telephony
        .dial(Uuid::new_v4(), &entry("+911800123456"))
        .await
        .expect("dial");

    telephony.hangup(&handle).await.expect("hangup");

    assert_eq!(http.completed(), vec!["CA0001".to_string()]);
}

#[tokio::test]
async fn press_rejects_an_unknown_leg() {
    let (telephony, _) = telephony();
    let unknown = seedha_adapters::telephony::LegHandle::new(Uuid::new_v4());

    let error = telephony
        .press(&unknown, '1')
        .await
        .expect_err("unknown leg");

    assert_eq!(error, TelephonyError::UnknownLeg(unknown));
}

#[tokio::test]
async fn a_prompt_webhook_reaches_the_events() {
    let (telephony, http) = telephony();
    let handle = telephony
        .dial(Uuid::new_v4(), &entry("+911800123456"))
        .await
        .expect("dial");
    let mut events = telephony.subscribe();

    telephony
        .handle_webhook(
            &json!({
                "CallSid": "CA0001",
                "CallStatus": "in-progress",
                "prompt": {
                    "text": "For billing press 1. For broadband technical support press 2.",
                    "options": [
                        {"digit": "1", "label": "billing"},
                        {"digit": "2", "label": "broadband technical support"}
                    ]
                }
            })
            .to_string(),
        )
        .expect("webhook");

    assert_eq!(
        events.recv().await.expect("a prompt event"),
        TelephonyEvent::Prompt {
            leg: handle,
            text: "For billing press 1. For broadband technical support press 2.".into(),
            options: vec![
                MenuItem {
                    digit: '1',
                    label: "billing".into(),
                },
                MenuItem {
                    digit: '2',
                    label: "broadband technical support".into(),
                },
            ],
        }
    );
    assert_eq!(http.created().len(), 1);
}

#[tokio::test]
async fn the_call_status_webhooks_report_answered_and_ended() {
    let (telephony, _) = telephony();
    let handle = telephony
        .dial(Uuid::new_v4(), &entry("+911800123456"))
        .await
        .expect("dial");
    let mut events = telephony.subscribe();

    telephony
        .handle_webhook(&json!({"CallSid": "CA0001", "CallStatus": "in-progress"}).to_string())
        .expect("answered webhook");

    match events.recv().await.expect("an answered event") {
        TelephonyEvent::Answered { leg, .. } => assert_eq!(leg, handle),
        other => panic!("expected answered, got {other:?}"),
    }

    telephony
        .handle_webhook(
            &json!({
                "CallSid": "CA0001",
                "CallStatus": "completed",
                "reason": "no_human"
            })
            .to_string(),
        )
        .expect("ended webhook");

    assert_eq!(
        events.recv().await.expect("an ended event"),
        TelephonyEvent::Ended {
            leg: handle,
            reason: EndReason::NoHuman,
        }
    );
}

#[tokio::test]
async fn a_webhook_for_an_unknown_call_is_rejected() {
    let (telephony, _) = telephony();

    let error = telephony
        .handle_webhook(&json!({"CallSid": "CA9999", "CallStatus": "completed"}).to_string())
        .expect_err("unknown call");

    assert_eq!(error.to_string(), "telephony: unknown twilio call CA9999");
}

#[test]
fn the_twiml_builders_emit_exact_xml() {
    assert_eq!(
        twiml::play_digits('#'),
        r##"<Response><Play digits="#"/></Response>"##
    );
    assert_eq!(
        twiml::say(r#"A & B < C > "D" 'E'"#),
        "<Response><Say>A &amp; B &lt; C &gt; &quot;D&quot; &apos;E&apos;</Say></Response>"
    );
    assert_eq!(
        twiml::conference("seedha-1"),
        "<Response><Dial><Conference>seedha-1</Conference></Dial></Response>"
    );
}
