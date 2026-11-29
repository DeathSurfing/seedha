//! Live two-agent call through the real line protocol.
//!
//! The caller and care are separate processes. The line owns the media path,
//! the detector, the turn grants, the holds, and the transfers. This test never
//! reaches into either agent; it drives the line's privileged observer API.
//!
//! Pick the scenario with `E2E_SCENARIO` (broadband, cancel, new, billing,
//! status, visit). The default is the broadband outage.
//!
//! Run it with the fast model on 11435, the TTS sidecar on 11500, and the
//! System 1 sidecar on 11502:
//!
//!   cargo build -p seedha-line -p seedha-caller -p seedha-care
//!   $env:E2E_SCENARIO = "cancel"
//!   cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::Value;

const LINE: &str = "http://127.0.0.1:18080";
const OBSERVER: &str = "e2e-observer";
const LINE_PORT: &str = "18080";
const CALLER_PORT: &str = "18091";
const CARE_PORT: &str = "18092";

struct Target {
    line: String,
    observer: String,
}

fn target() -> Target {
    if std::env::var("E2E_EXTERNAL").is_ok_and(|value| value == "1") {
        Target {
            line: std::env::var("E2E_LINE").unwrap_or_else(|_| "http://127.0.0.1:8080".into()),
            observer: std::env::var("E2E_OBSERVER").unwrap_or_else(|_| "dev-observer-token".into()),
        }
    } else {
        Target {
            line: LINE.into(),
            observer: OBSERVER.into(),
        }
    }
}

struct Children(Vec<Child>);

impl Drop for Children {
    fn drop(&mut self) {
        for child in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn binary(name: &str) -> PathBuf {
    workspace()
        .join("target")
        .join("debug")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

async fn wait_for_line(client: &reqwest::Client, target: &Target) {
    for _ in 0..80 {
        if let Ok(response) = client
            .get(format!("{}/api/health", target.line))
            .send()
            .await
        {
            if response.status().is_success() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("the line did not start on {}", target.line);
}

async fn state(client: &reqwest::Client, target: &Target) -> Value {
    client
        .get(format!(
            "{}/api/state?token={}",
            target.line, target.observer
        ))
        .send()
        .await
        .expect("line state")
        .json()
        .await
        .expect("state json")
}

struct Scenario {
    key: &'static str,
    request: &'static str,
    label: &'static str,
    reference: &'static str,
    transfers: u64,
    wait: u64,
    holds: &'static [u64],
    speakers: &'static [&'static str],
    digits: &'static [&'static str],
    roles: &'static [&'static str],
}

fn scenario() -> Scenario {
    match std::env::var("E2E_SCENARIO")
        .unwrap_or_else(|_| "broadband".into())
        .to_lowercase()
        .as_str()
    {
        "cancel" => Scenario {
            key: "cancel_broadband",
            request: "Please cancel my Airtel wifi. I'm moving out, and I want the cancellation reference and the final bill date.",
            label: "CANCELLATION",
            reference: "CANCEL-7788",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "suresh"],
            digits: &["2", "1"],
            roles: &["retention"],
        },
        "new" => Scenario {
            key: "new_connection",
            request: "I want a new Airtel broadband connection at my new flat in Indiranagar. What plans are available and when can it be installed?",
            label: "ORDER",
            reference: "ORDER-5521",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "neha"],
            digits: &["1", "1"],
            roles: &["sales"],
        },
        "billing" => Scenario {
            key: "billing_dispute",
            request: "There is an extra 450 rupees on my Airtel bill this month. I want a billing dispute and a credit.",
            label: "CREDIT",
            reference: "CREDIT-9911",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "suresh"],
            digits: &["3", "1"],
            roles: &["billing-dispute"],
        },
        "status" => Scenario {
            key: "complaint_status",
            request: "What is the status of my complaint from last week about my broadband?",
            label: "STATUS",
            reference: "CMP-3391",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["7", "1"],
            roles: &["complaint-desk"],
        },
        "visit" => Scenario {
            key: "engineer_visit",
            request: "My Airtel broadband is working but slow. Please book an engineer.",
            label: "VISIT",
            reference: "VISIT-2210",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["5", "2"],
            roles: &["technical-visit"],
        },
        _ => Scenario {
            key: "broadband_outage",
            request: "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.",
            label: "COMPLAINT",
            reference: "AIRTEL-4821",
            transfers: 2,
            wait: 120,
            holds: &[30, 90],
            speakers: &["agent", "neha", "priya", "suresh"],
            digits: &["5", "2"],
            roles: &["front-office", "technical", "billing"],
        },
    }
}

#[tokio::test]
#[ignore = "requires the fast model, the TTS sidecar, and the System 1 sidecar"]
async fn the_two_agents_reach_resolution_through_the_line() {
    let scenario = scenario();
    let external = std::env::var("E2E_EXTERNAL").is_ok_and(|value| value == "1");
    let no_audio = std::env::var("E2E_NO_AUDIO").is_ok_and(|value| value == "1");
    let target = target();
    println!(
        "E2E scenario {}: {} -> {} / {} ({})",
        scenario.key, scenario.request, scenario.label, scenario.reference, target.line
    );

    let evidence_dir = std::env::temp_dir().join("opencode").join(format!(
        "seedha-e2e-{}-{}",
        scenario.key,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&evidence_dir);

    let mut children = Vec::new();
    if !external {
        assert!(binary("seedha-line").is_file(), "seedha-line binary missing; run cargo build -p seedha-line -p seedha-caller -p seedha-care");
        assert!(
            binary("seedha-caller").is_file(),
            "seedha-caller binary missing"
        );
        assert!(
            binary("seedha-care").is_file(),
            "seedha-care binary missing"
        );

        let mut line = Command::new(binary("seedha-line"));
        line.env("LINE_BIND", format!("127.0.0.1:{LINE_PORT}"))
            .env("LINE_URL", LINE)
            .env("OBSERVER_TOKEN", OBSERVER)
            .env("LINE_DETECTOR", "on")
            .env("SYSTEM1_URL", "http://127.0.0.1:11502")
            .env("LINE_EVIDENCE_DIR", &evidence_dir)
            .env("LINE_MODEL", "qwen3.5-4b")
            .env("DEMO_HOLD_SCALE", "0.05")
            .env("RUST_LOG", "info")
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        if no_audio {
            line.env("DEMO_NO_AUDIO", "1").env("DEMO_HOLD_SCALE", "0");
        }
        children.push(line.spawn().expect("spawn the line"));
        let client = reqwest::Client::new();
        wait_for_line(&client, &target).await;

        for (name, token) in [("seedha-caller", "e2e-caller"), ("seedha-care", "e2e-care")] {
            let debug = if name == "seedha-caller" {
                (
                    "CALLER_DEBUG_PORT",
                    CALLER_PORT.to_string(),
                    "CALLER_DEBUG_TOKEN",
                    token,
                )
            } else {
                (
                    "CARE_DEBUG_PORT",
                    CARE_PORT.to_string(),
                    "CARE_DEBUG_TOKEN",
                    token,
                )
            };
            let mut agent = Command::new(binary(name));
            agent
                .env("LINE_URL", LINE)
                .env(debug.0, debug.1)
                .env(debug.2, debug.3)
                .env("LLAMA_BASE_URL", "http://127.0.0.1:11435")
                .env("LLAMA_MODEL", "qwen3.5-4b")
                .env("TTS_URL", "http://127.0.0.1:11500")
                .env("RUST_LOG", "info")
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit());
            if no_audio {
                agent.env("DEMO_NO_AUDIO", "1");
            }
            children.push(agent.spawn().expect("spawn an agent"));
        }
    }
    let _children = Children(children);

    let client = reqwest::Client::new();
    wait_for_line(&client, &target).await;
    let started = Instant::now();
    let response = client
        .post(format!(
            "{}/api/demo/start?token={}",
            target.line, target.observer
        ))
        .json(&serde_json::json!({ "prompt": scenario.request }))
        .send()
        .await
        .expect("start the call");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);

    let mut finished = false;
    while started.elapsed() < Duration::from_secs(420) {
        let current = state(&client, &target).await;
        if !current["running"].as_bool().unwrap_or(true) {
            finished = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(finished, "the call did not finish within 420 s");

    let current = state(&client, &target).await;
    let events = current["events"].as_array().expect("events");
    let started_event = events
        .iter()
        .find(|event| event["kind"] == "started")
        .expect("a started event");
    assert_eq!(started_event["plan"], scenario.key);
    let outcome = events
        .iter()
        .find(|event| event["kind"] == "outcome")
        .expect("an outcome event");
    assert_eq!(outcome["label"], scenario.label);
    assert_eq!(outcome["reference"], scenario.reference);
    assert_eq!(outcome["transfers"], scenario.transfers);
    assert_eq!(outcome["user_wait_s"], scenario.wait);

    let transfers: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "transfer")
        .collect();
    assert_eq!(transfers.len() as u64, scenario.transfers);

    let speech: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "speech")
        .collect();
    for speaker in scenario.speakers {
        assert!(
            speech.iter().any(|event| event["speaker"] == *speaker),
            "no {speaker} speech in the transcript"
        );
    }
    let all_text = speech
        .iter()
        .map(|event| event["text"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        all_text.contains(scenario.reference),
        "transcript is missing {}",
        scenario.reference
    );

    let evidence: Value = client
        .get(format!(
            "{}/api/evidence?token={}",
            target.line, target.observer
        ))
        .send()
        .await
        .expect("evidence")
        .json()
        .await
        .expect("evidence json");
    assert_eq!(evidence["end"]["reason"], "completed");

    let line_log = evidence["line_log"].as_array().expect("line log");
    let allowed = seedha_line_protocol::LINE_LOG_KINDS;
    for record in line_log {
        let kind = record["kind"].as_str().expect("record kind");
        assert!(
            allowed.contains(&kind),
            "line log contains non-whitelisted kind {kind}"
        );
    }
    assert!(line_log.iter().any(|record| record["kind"] == "turn"));
    assert!(line_log.iter().any(|record| record["kind"] == "state"));

    let digits: Vec<String> = line_log
        .iter()
        .filter(|record| record["kind"] == "dtmf")
        .map(|record| record["digit"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        digits, scenario.digits,
        "the IVR digits differ from the plan"
    );

    let roles: Vec<String> = line_log
        .iter()
        .filter(|record| record["kind"] == "connect")
        .map(|record| record["role"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(roles, scenario.roles, "the care cast differs from the plan");

    let holds = evidence["holds"].as_array().expect("holds");
    let declared: Vec<u64> = holds
        .iter()
        .filter_map(|hold| hold["declared_s"].as_u64())
        .collect();
    assert!(declared.contains(&11), "no initial queue hold was recorded");
    for hold in scenario.holds {
        assert!(declared.contains(hold), "no {hold} s hold was recorded");
    }
    if scenario.holds.is_empty() {
        assert!(
            !declared.contains(&30) && !declared.contains(&90),
            "a transfer hold appeared on a single-leg plan"
        );
    }

    let speech_records = evidence["speech"].as_array().expect("speech records");
    let near: Vec<(u64, u64)> = speech_records
        .iter()
        .filter(|record| record["far_end"] == false)
        .map(|record| {
            (
                record["start_ms"].as_u64().unwrap_or_default(),
                record["end_ms"].as_u64().unwrap_or_default(),
            )
        })
        .collect();
    let far: Vec<(u64, u64)> = speech_records
        .iter()
        .filter(|record| record["far_end"] == true)
        .map(|record| {
            (
                record["start_ms"].as_u64().unwrap_or_default(),
                record["end_ms"].as_u64().unwrap_or_default(),
            )
        })
        .collect();
    for (near_start, near_end) in &near {
        for (far_start, far_end) in &far {
            assert!(
                !(near_start < far_end && far_start < near_end),
                "near/far speech overlap: near {near_start}-{near_end}, far {far_start}-{far_end}"
            );
        }
    }

    println!(
        "PASS {}: {} speech events, {} line-log records, {} transfers, {} wait, {} {}",
        scenario.key,
        speech.len(),
        line_log.len(),
        scenario.transfers,
        scenario.wait,
        scenario.label,
        scenario.reference
    );
}
