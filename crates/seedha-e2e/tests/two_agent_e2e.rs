//! Live two-agent call through the real line protocol.
//!
//! The caller and care are separate processes. The line owns the media path,
//! the detector, the turn grants, the holds, and the transfers. This test never
//! reaches into either agent; it drives the line's privileged observer API.
//!
//! Run it with the fast model on 11435, the TTS sidecar on 11500, and the
//! System 1 sidecar on 11502:
//!
//!   cargo build -p seedha-line -p seedha-caller -p seedha-care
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

async fn wait_for_line(client: &reqwest::Client) {
    for _ in 0..80 {
        if let Ok(response) = client.get(format!("{LINE}/api/health")).send().await {
            if response.status().is_success() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("the line did not start on {LINE}");
}

async fn state(client: &reqwest::Client) -> Value {
    client
        .get(format!("{LINE}/api/state?token={OBSERVER}"))
        .send()
        .await
        .expect("line state")
        .json()
        .await
        .expect("state json")
}

#[tokio::test]
#[ignore = "requires the fast model, the TTS sidecar, and the System 1 sidecar"]
async fn the_two_agents_reach_resolution_through_the_line() {
    assert!(binary("seedha-line").is_file(), "seedha-line binary missing; run cargo build -p seedha-line -p seedha-caller -p seedha-care");
    assert!(
        binary("seedha-caller").is_file(),
        "seedha-caller binary missing"
    );
    assert!(
        binary("seedha-care").is_file(),
        "seedha-care binary missing"
    );

    let evidence_dir = std::env::temp_dir()
        .join("opencode")
        .join(format!("seedha-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&evidence_dir);

    let mut children = Vec::new();
    children.push(
        Command::new(binary("seedha-line"))
            .env("LINE_BIND", format!("127.0.0.1:{LINE_PORT}"))
            .env("LINE_URL", LINE)
            .env("OBSERVER_TOKEN", OBSERVER)
            .env("LINE_DETECTOR", "on")
            .env("SYSTEM1_URL", "http://127.0.0.1:11502")
            .env("LINE_EVIDENCE_DIR", &evidence_dir)
            .env("LINE_MODEL", "qwen3.5-4b")
            .env("DEMO_HOLD_SCALE", "0.05")
            .env("RUST_LOG", "info")
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn the line"),
    );
    let client = reqwest::Client::new();
    wait_for_line(&client).await;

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
        children.push(
            Command::new(binary(name))
                .env("LINE_URL", LINE)
                .env(debug.0, debug.1)
                .env(debug.2, debug.3)
                .env("LLAMA_BASE_URL", "http://127.0.0.1:11435")
                .env("LLAMA_MODEL", "qwen3.5-4b")
                .env("TTS_URL", "http://127.0.0.1:11500")
                .env("RUST_LOG", "info")
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("spawn an agent"),
        );
    }
    let _children = Children(children);

    let started = Instant::now();
    let response = client
        .post(format!("{LINE}/api/demo/start?token={OBSERVER}"))
        .json(&serde_json::json!({
            "prompt": "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days."
        }))
        .send()
        .await
        .expect("start the call");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);

    let mut finished = false;
    while started.elapsed() < Duration::from_secs(240) {
        let current = state(&client).await;
        if !current["running"].as_bool().unwrap_or(true) {
            finished = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(finished, "the call did not finish within 240 s");

    let current = state(&client).await;
    let events = current["events"].as_array().expect("events");
    let outcome = events
        .iter()
        .find(|event| event["kind"] == "outcome")
        .expect("an outcome event");
    assert_eq!(outcome["complaint_id"], "AIRTEL-4821");
    assert_eq!(outcome["transfers"], 2);
    assert_eq!(outcome["user_wait_s"], 120);

    let transfers: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "transfer")
        .collect();
    assert_eq!(transfers.len(), 2);
    assert_eq!(transfers[0]["from"], "Neha");
    assert_eq!(transfers[0]["to"], "Priya");
    assert_eq!(transfers[1]["from"], "Priya");
    assert_eq!(transfers[1]["to"], "Suresh");

    let speech: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "speech")
        .collect();
    for speaker in ["agent", "neha", "priya", "suresh"] {
        assert!(
            speech.iter().any(|event| event["speaker"] == speaker),
            "no {speaker} speech in the transcript"
        );
    }
    let all_text = speech
        .iter()
        .map(|event| event["text"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ");
    for needle in ["AIRTEL-4821", "CR-3DAY-4821", "Uh, let me pull that up"] {
        assert!(all_text.contains(needle), "transcript is missing {needle}");
    }

    let evidence: Value = client
        .get(format!("{LINE}/api/evidence?token={OBSERVER}"))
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

    let holds = evidence["holds"].as_array().expect("holds");
    let declared: Vec<u64> = holds
        .iter()
        .filter_map(|hold| hold["declared_s"].as_u64())
        .collect();
    assert!(declared.contains(&30), "no 30 s hold was recorded");
    assert!(declared.contains(&90), "no 90 s hold was recorded");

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
        "PASS: {} speech events, {} line-log records, transfers 2, wait 120, complaint AIRTEL-4821",
        speech.len(),
        line_log.len()
    );
}
