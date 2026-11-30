//! Live two-agent call through the real line protocol.
//!
//! The caller and care are separate processes. The line owns the media path,
//! the detector, the turn grants, the holds, and the transfers. This test never
//! reaches into either agent; it drives the line's privileged observer API.
//!
//! Pick the scenario with `E2E_SCENARIO` (broadband, cancel, new, billing,
//! status, visit, dth, address, upgrade, generic, jio, subscription,
//! wifi_fault, wifi_slow, mobile_signal, mobile_slow). The default is the
//! broadband outage. Set `E2E_BARGE=1` when the stack runs with `LINE_BARGE_IN=1`.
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
const DEFAULT_TIMEOUT_S: u64 = 900;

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
    company: &'static str,
    label: &'static str,
    reference: &'static str,
    extra_label: &'static str,
    extra_reference: &'static str,
    detail: &'static str,
    follow_up: &'static str,
    transfers: u64,
    wait: u64,
    holds: &'static [u64],
    speakers: &'static [&'static str],
    digits: &'static [&'static str],
    roles: &'static [&'static str],
    checks: &'static [&'static str],
    tools: &'static [&'static str],
    greeting: &'static str,
    first_answer_any: &'static [&'static str],
    first_answer_all: &'static [&'static str],
    first_answer_forbidden: &'static [&'static str],
    plan_facts: &'static [&'static str],
    department: &'static str,
}

fn scenario() -> Scenario {
    scenario_for(&std::env::var("E2E_SCENARIO").unwrap_or_else(|_| "broadband".into()))
}

fn scenario_for(name: &str) -> Scenario {
    match name.to_lowercase().as_str() {
        "cancel" => Scenario {
            key: "cancel_broadband",
            request: "Please cancel my Airtel wifi. I'm moving out, and I want the cancellation reference and the final bill date.",
            company: "Airtel",
            label: "CANCELLATION",
            reference: "CANCEL-7788",
            extra_label: "",
            extra_reference: "",
            detail: "15 December 2026",
            follow_up: "Final bill emailed",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "suresh"],
            digits: &["2", "1"],
            roles: &["retention"],
            checks: &["cancellation"],
            tools: &["cancel_service"],
            greeting: "retention",
            first_answer_any: &["cancel", "account", "retention", "subscription", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200"],
            department: "Airtel retention",
        },
        "new" => Scenario {
            key: "new_connection",
            request: "I want a new Airtel broadband connection at my new flat in Indiranagar. What plans are available and when can it be installed?",
            company: "Airtel",
            label: "ORDER",
            reference: "ORDER-5521",
            extra_label: "",
            extra_reference: "",
            detail: "2 December 2026, 10:00-12:00",
            follow_up: "Installation confirmed by SMS",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "neha"],
            digits: &["1", "1"],
            roles: &["sales"],
            checks: &["order"],
            tools: &["create_order"],
            greeting: "new connections",
            first_answer_any: &["order", "install", "plan", "connection", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["300"],
            department: "Airtel new connections",
        },
        "billing" => Scenario {
            key: "billing_dispute",
            request: "There is an extra 450 rupees on my Airtel bill this month. I want a billing dispute and a credit.",
            company: "Airtel",
            label: "CREDIT",
            reference: "CREDIT-9911",
            extra_label: "",
            extra_reference: "",
            detail: "450 rupees",
            follow_up: "Credit on the next bill",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "suresh"],
            digits: &["3", "1"],
            roles: &["billing-dispute"],
            checks: &["credit"],
            tools: &["issue_credit"],
            greeting: "billing",
            first_answer_any: &["charge", "credit", "bill", "450", "dispute", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200", "450"],
            department: "Airtel billing",
        },
        "status" => Scenario {
            key: "complaint_status",
            request: "What is the status of my complaint from last week about my Airtel broadband?",
            company: "Airtel",
            label: "STATUS",
            reference: "CMP-3391",
            extra_label: "",
            extra_reference: "",
            detail: "resolved, 27 November 2026",
            follow_up: "No further action",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["7", "1"],
            roles: &["complaint-desk"],
            checks: &["complaint"],
            tools: &["check_complaint"],
            greeting: "complaint",
            first_answer_any: &["complaint", "status", "resolved", "cmp", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200"],
            department: "Airtel complaint desk",
        },
        "visit" => Scenario {
            key: "engineer_visit",
            request: "My Airtel broadband is working but slow. Please book an engineer.",
            company: "Airtel",
            label: "VISIT",
            reference: "VISIT-2210",
            extra_label: "",
            extra_reference: "",
            detail: "30 November 2026, 14:00-16:00",
            follow_up: "Engineer will call before arriving",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["5", "2"],
            roles: &["technical-visit"],
            checks: &["visit"],
            tools: &["run_line_test", "book_visit"],
            greeting: "technical",
            first_answer_any: &[
                "visit", "engineer", "line", "slow", "test", "speed", "mobile",
            ],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200"],
            department: "Airtel broadband technical",
        },
        "dth" => Scenario {
            key: "dth_no_signal",
            request: "My Airtel DTH set-top box shows no signal and the TV is blank. Please fix it.",
            company: "Airtel",
            label: "COMPLAINT",
            reference: "AIRTEL-6221",
            extra_label: "",
            extra_reference: "",
            detail: "30 November 2026, 16:00-18:00",
            follow_up: "Engineer will call before arriving",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["6"],
            roles: &["dth-support"],
            checks: &["complaint"],
            tools: &["create_complaint", "book_visit"],
            greeting: "dth",
            first_answer_any: &["signal", "complaint", "visit", "dish", "set", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &[],
            department: "Airtel DTH support",
        },
        "mobile_signal" => Scenario {
            key: "mobile_no_signal",
            request: "My mobile has no signal.",
            company: "Airtel",
            label: "NETWORK FIX",
            reference: "AIRTEL-NET-6221",
            extra_label: "",
            extra_reference: "",
            detail: "no service on the mobile network, refreshed the network registration and re-seated the SIM profile",
            follow_up: "Signal rechecked in 15 minutes",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["5", "1"],
            roles: &["mobile-network"],
            checks: &["network"],
            tools: &["check_network_status", "refresh_network_profile"],
            greeting: "mobile network support",
            first_answer_any: &[],
            first_answer_all: &["signal"],
            first_answer_forbidden: &[
                "dth", "set-top", "tv", "wi-fi", "wifi", "router", "broadband", "2.4 ghz",
                "channel", "data", "speed",
            ],
            plan_facts: &[],
            department: "Airtel mobile network support",
        },
        "mobile_slow" => Scenario {
            key: "mobile_data_slow",
            request: "My mobile internet is slow.",
            company: "Airtel",
            label: "DATA FIX",
            reference: "AIRTEL-DATA-5140",
            extra_label: "",
            extra_reference: "",
            detail: "11 Mbps on 4G, moved the data session to 4G+ and refreshed the data profile",
            follow_up: "Data speed rechecked in 24 hours",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["5", "1"],
            roles: &["mobile-data"],
            checks: &["data"],
            tools: &["run_data_speed_test", "apply_data_fix"],
            greeting: "mobile data support",
            first_answer_any: &[],
            first_answer_all: &["data", "speed"],
            first_answer_forbidden: &[
                "dth", "set-top", "tv", "wi-fi", "wifi", "router", "broadband", "2.4 ghz",
                "channel",
            ],
            plan_facts: &[],
            department: "Airtel mobile data support",
        },
        "address" => Scenario {
            key: "address_change",
            request: "I need to change my address on my Airtel account to Whitefield, Bengaluru.",
            company: "Airtel",
            label: "ADDRESS",
            reference: "ADDR-3310",
            extra_label: "",
            extra_reference: "",
            detail: "2 December 2026",
            follow_up: "Address update confirmed by SMS",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "neha"],
            digits: &["8"],
            roles: &["account-changes"],
            checks: &["address"],
            tools: &["update_address"],
            greeting: "account changes",
            first_answer_any: &["address", "update", "whitefield", "account", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200"],
            department: "Airtel account changes",
        },
        "upgrade" => Scenario {
            key: "plan_change",
            request: "I want to upgrade my broadband plan to a higher speed.",
            company: "Airtel",
            label: "PLAN CHANGE",
            reference: "CHANGE-6642",
            extra_label: "",
            extra_reference: "",
            detail: "Airtel broadband 300 Mbps, 3 December 2026",
            follow_up: "New plan active from 3 December 2026",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "suresh"],
            digits: &["2", "2"],
            roles: &["plan-changes"],
            checks: &["plan"],
            tools: &["change_plan"],
            greeting: "plan changes",
            first_answer_any: &["plan", "change", "upgrade", "speed", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200", "300"],
            department: "Airtel plan changes",
        },
        "generic" => Scenario {
            key: "generic_support",
            request: "My corporate VPN keeps disconnecting every ten minutes.",
            company: "Airtel",
            label: "CASE",
            reference: "CASE-9000",
            extra_label: "",
            extra_reference: "",
            detail: "open",
            follow_up: "A specialist will call back within 24 hours",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "neha"],
            digits: &["2"],
            roles: &["customer-care"],
            checks: &["case"],
            tools: &["open_case"],
            greeting: "customer care",
            first_answer_any: &["case", "specialist", "vpn", "help", "service", "mobile"],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &[],
            department: "Airtel customer care",
        },
        "subscription" => Scenario {
            key: "cancel_broadband",
            request: "Cancel my subscription from airtel",
            company: "Airtel",
            label: "CANCELLATION",
            reference: "CANCEL-7788",
            extra_label: "",
            extra_reference: "",
            detail: "15 December 2026",
            follow_up: "Final bill emailed",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "suresh"],
            digits: &["2", "1"],
            roles: &["retention"],
            checks: &["cancellation"],
            tools: &["cancel_service"],
            greeting: "retention",
            first_answer_any: &[],
            first_answer_all: &["verify", "account"],
            first_answer_forbidden: &[
                "transferred", "2.4 ghz", "set-top", "signal", "speed", "broadband", "data",
            ],
            plan_facts: &["200"],
            department: "Airtel retention",
        },
        "wifi_fault" => Scenario {
            key: "broadband_outage",
            request: "My wifi isn't working please help",
            company: "Airtel",
            label: "COMPLAINT",
            reference: "AIRTEL-4821",
            extra_label: "",
            extra_reference: "",
            detail: "29 November 2026, 10:00-12:00",
            follow_up: "30 Nov, 11 am",
            transfers: 1,
            wait: 30,
            holds: &[30],
            speakers: &["agent", "neha", "priya"],
            digits: &["5", "2"],
            roles: &["front-office", "technical"],
            checks: &["complaint"],
            tools: &["run_line_test", "create_complaint", "book_visit"],
            greeting: "front office",
            first_answer_any: &[],
            first_answer_all: &["broadband"],
            first_answer_forbidden: &[
                "2.4 ghz", "set-top", "cancel", "verify", "speed", "data",
            ],
            plan_facts: &["200"],
            department: "Airtel broadband technical",
        },
        "wifi_slow" => Scenario {
            key: "slow_speed",
            request: "My wifi is slow please fix",
            company: "Airtel",
            label: "SPEED FIX",
            reference: "SPEED-5140",
            extra_label: "",
            extra_reference: "",
            detail: "42 Mbps on the 2.4 GHz band, moved the router to the 5 GHz band and changed the channel",
            follow_up: "Speed rechecked in 24 hours",
            transfers: 0,
            wait: 0,
            holds: &[],
            speakers: &["agent", "priya"],
            digits: &["5", "8"],
            roles: &["speed-support"],
            checks: &["fix"],
            tools: &["run_speed_test", "apply_speed_fix"],
            greeting: "speed support",
            first_answer_any: &[],
            first_answer_all: &["speed"],
            first_answer_forbidden: &[
                "transferred", "verify", "set-top", "dth", "cancel", "data", "mobile",
                "broadband",
            ],
            plan_facts: &["200", "42"],
            department: "Airtel broadband speed support",
        },
        "jio" => Scenario {
            key: "broadband_outage",
            request: "My Jio broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.",
            company: "Jio",
            label: "COMPLAINT",
            reference: "JIO-4821",
            extra_label: "credit",
            extra_reference: "CR-3DAY-4821",
            detail: "29 November 2026, 10:00-12:00",
            follow_up: "30 Nov, 11 am",
            transfers: 2,
            wait: 120,
            holds: &[30, 90],
            speakers: &["agent", "neha", "priya", "suresh"],
            digits: &["5", "2"],
            roles: &["front-office", "technical", "billing"],
            checks: &["complaint", "credit"],
            tools: &["create_complaint", "book_visit", "issue_credit"],
            greeting: "front office",
            first_answer_any: &[
                "line", "test", "router", "credit", "complaint", "broadband", "fault", "mobile",
            ],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200"],
            department: "Jio billing and retention",
        },
        _ => Scenario {
            key: "broadband_outage",
            request: "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.",
            company: "Airtel",
            label: "COMPLAINT",
            reference: "AIRTEL-4821",
            extra_label: "credit",
            extra_reference: "CR-3DAY-4821",
            detail: "29 November 2026, 10:00-12:00",
            follow_up: "30 Nov, 11 am",
            transfers: 2,
            wait: 120,
            holds: &[30, 90],
            speakers: &["agent", "neha", "priya", "suresh"],
            digits: &["5", "2"],
            roles: &["front-office", "technical", "billing"],
            checks: &["complaint", "credit"],
            tools: &["create_complaint", "book_visit", "issue_credit"],
            greeting: "front office",
            first_answer_any: &[
                "line", "test", "router", "credit", "complaint", "broadband", "fault", "mobile",
            ],
            first_answer_all: &[],
            first_answer_forbidden: &[],
            plan_facts: &["200"],
            department: "Airtel billing and retention",
        },
    }
}

#[tokio::test]
#[ignore = "requires the fast model, the TTS sidecar, and the System 1 sidecar"]
async fn the_two_agents_reach_resolution_through_the_line() {
    let scenario = scenario();
    let external = std::env::var("E2E_EXTERNAL").is_ok_and(|value| value == "1");
    let no_audio = std::env::var("E2E_NO_AUDIO").is_ok_and(|value| value == "1");
    let barge = std::env::var("E2E_BARGE").is_ok_and(|value| value == "1");
    let timeout_s = std::env::var("E2E_TIMEOUT_S")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_TIMEOUT_S);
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
            .env("LLAMA_BASE_URL", "http://127.0.0.1:11435")
            .env("LLAMA_MODEL", "qwen3.5-4b")
            .env("TTS_URL", "http://127.0.0.1:11500")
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
    while started.elapsed() < Duration::from_secs(timeout_s) {
        let current = state(&client, &target).await;
        if !current["running"].as_bool().unwrap_or(true) {
            finished = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(finished, "the call did not finish within {timeout_s} s");

    let current = state(&client, &target).await;
    let events = current["events"].as_array().expect("events");
    let started_event = events
        .iter()
        .find(|event| event["kind"] == "started")
        .expect("a started event");
    assert_eq!(started_event["plan"], scenario.key);
    assert_eq!(started_event["company"], scenario.company);
    assert_eq!(started_event["department"], scenario.department);
    let source = started_event["source"].as_str().unwrap_or_default();
    assert!(
        source.starts_with("system1:model:"),
        "the plan did not come from the System 1 model: {source}"
    );
    assert!(
        !started_event["assessment"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "the started event has no assessment"
    );
    let outcome = events
        .iter()
        .find(|event| event["kind"] == "outcome")
        .expect("an outcome event");
    assert_eq!(outcome["label"], scenario.label);
    assert_eq!(outcome["reference"], scenario.reference);
    assert_eq!(outcome["detail"], scenario.detail);
    assert_eq!(outcome["follow_up"], scenario.follow_up);
    assert_eq!(outcome["extra_label"], scenario.extra_label);
    assert_eq!(outcome["extra_reference"], scenario.extra_reference);
    assert_eq!(outcome["transfers"], scenario.transfers);
    assert_eq!(outcome["user_wait_s"], scenario.wait);
    let verified = outcome["verified"]
        .as_array()
        .expect("verified checks")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    for check in scenario.checks {
        assert!(
            verified.contains(check),
            "the caller did not verify the {check} reference: {verified:?}"
        );
    }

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
    for tool in scenario.tools {
        assert!(
            events.iter().any(|event| event["kind"] == "tool"
                && event["name"] == *tool
                && !event["result"].as_str().unwrap_or_default().is_empty()),
            "the care never returned a result from {tool}"
        );
    }
    let care_answers = speech
        .iter()
        .filter(|event| {
            event["speaker"] != "agent"
                && event["source"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("llama.cpp:")
        })
        .map(|event| event["text"].as_str().unwrap_or_default().to_lowercase())
        .collect::<Vec<_>>();
    assert!(
        care_answers.len() >= 2,
        "the care did not answer the caller: {care_answers:?}"
    );
    assert!(
        care_answers[0].contains(scenario.greeting),
        "the first care answer is not the {} greeting: {}",
        scenario.greeting,
        care_answers[0]
    );
    let first_substantive = &care_answers[1];
    if !scenario.first_answer_any.is_empty() {
        assert!(
            scenario
                .first_answer_any
                .iter()
                .any(|marker| first_substantive.contains(marker)),
            "the first substantive care answer does not name the {} plan: {}",
            scenario.key,
            first_substantive
        );
    }
    for marker in scenario.first_answer_all {
        assert!(
            first_substantive.contains(marker),
            "the first substantive care answer for {} is missing {marker:?}: {}",
            scenario.key,
            first_substantive
        );
    }
    for marker in scenario.first_answer_forbidden {
        assert!(
            !first_substantive.contains(marker),
            "the first substantive care answer for {} carries another plan's {marker:?}: {}",
            scenario.key,
            first_substantive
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

    let tool_results = events
        .iter()
        .filter(|event| event["kind"] == "tool")
        .map(|event| event["result"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ");
    let amount_source = format!(
        "{} {} {}",
        scenario.request,
        tool_results,
        scenario.plan_facts.join(" ")
    )
    .to_lowercase();
    for event in &speech {
        let source = event["source"].as_str().unwrap_or_default();
        let text = event["text"].as_str().unwrap_or_default();
        assert!(
            source != "guard" && source != "scripted",
            "a verified agent line came from the {source} fallback: {text}"
        );
        match source {
            "recorded" => assert!(
                text.contains("assisted by Seedha"),
                "the recorded source is not the line disclosure: {text}"
            ),
            "barge" => assert!(
                text.starts_with("Before I finish")
                    || text.starts_with("Wait, before you complete"),
                "the barge source is not a plan interjection: {text}"
            ),
            other => assert!(
                other.starts_with("llama.cpp:"),
                "an agent line is not model-generated: source {other}, text {text}"
            ),
        }
        for amount in spoken_amounts(text) {
            assert!(
                amount_source.contains(&amount),
                "a spoken amount is not in any tool result or the request: {amount} in {text}"
            );
        }
    }
    for speaker in scenario.speakers {
        assert!(
            speech.iter().any(|event| event["speaker"] == *speaker
                && event["source"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("llama.cpp:")),
            "no model-generated {speaker} line in the transcript"
        );
    }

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

    if barge {
        let interrupts = evidence["interrupts"].as_array().expect("interrupts");
        assert!(
            interrupts.len() >= 2,
            "the barge produced only {} interrupts",
            interrupts.len()
        );
        let interrupted_speakers = interrupts
            .iter()
            .filter_map(|record| record["speaker"].as_str())
            .collect::<Vec<_>>();
        assert!(
            interrupted_speakers.contains(&"care"),
            "the care line was not interrupted: {interrupted_speakers:?}"
        );
        assert!(
            interrupted_speakers.contains(&"agent"),
            "the caller line was not interrupted: {interrupted_speakers:?}"
        );
        let barged_turns = evidence["turns"]
            .as_array()
            .expect("turns")
            .iter()
            .filter(|turn| turn["reason"] == "Barge")
            .filter(|turn| turn["context"]["gap_ms"] == 500)
            .count();
        assert!(
            barged_turns >= 2,
            "the 500 ms barge turns were not recorded: {barged_turns}"
        );
    }

    println!(
        "PASS {}: {} speech events, {} line-log records, {} transfers, {} wait, {} {}, verified {:?}",
        scenario.key,
        speech.len(),
        line_log.len(),
        scenario.transfers,
        scenario.wait,
        scenario.label,
        scenario.reference,
        verified
    );
}

fn number_at(text: &str) -> Option<String> {
    let start = text.find(|ch: char| ch.is_ascii_digit())?;
    let digits: String = text[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == ',')
        .filter(char::is_ascii_digit)
        .collect();
    (digits.len() >= 2).then_some(digits)
}

fn number_before(text: &str) -> Option<String> {
    let end = text.rfind(|ch: char| ch.is_ascii_digit())?;
    let reversed: String = text[..=end]
        .chars()
        .rev()
        .take_while(|ch| ch.is_ascii_digit() || *ch == ',')
        .filter(char::is_ascii_digit)
        .collect();
    let digits: String = reversed.chars().rev().collect();
    (digits.len() >= 2).then_some(digits)
}

const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "lakh",
    "lakhs",
    "million",
    "crore",
];

fn spelled_before(text: &str) -> Option<String> {
    let mut words: Vec<&str> = text
        .split(|ch: char| !ch.is_ascii_alphabetic())
        .filter(|token| !token.is_empty())
        .collect();
    let mut number_words = Vec::new();
    while let Some(word) = words.pop() {
        if NUMBER_WORDS.contains(&word) {
            number_words.push(word);
        } else {
            break;
        }
    }
    number_words.reverse();
    if number_words.is_empty() {
        None
    } else {
        Some(number_words.join(" "))
    }
}

/// The amounts an e2e row can verify: a rupee figure after ₹, Rs, INR, or
/// "amount", a figure or a spelled amount before "rupees", or a plan speed
/// before Mbps/Gbps.
fn spoken_amounts(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut amounts = Vec::new();
    for (index, _) in lower.match_indices('₹') {
        if let Some(amount) = number_at(&lower[index + '₹'.len_utf8()..]) {
            amounts.push(amount);
        }
    }
    for marker in ["rs", "inr"] {
        for (index, _) in lower.match_indices(marker) {
            let before = lower[..index].chars().next_back();
            let after_char = lower[index + marker.len()..].chars().next();
            if before.is_some_and(char::is_alphanumeric)
                || after_char.is_some_and(char::is_alphanumeric)
            {
                continue;
            }
            let after = &lower[index + marker.len()..];
            let after = after.strip_prefix('.').unwrap_or(after);
            if let Some(amount) = number_at(after) {
                amounts.push(amount);
            } else {
                let rest = after.trim_start_matches(|ch: char| !ch.is_ascii_alphabetic());
                if let Some(word) = rest
                    .split(|ch: char| !ch.is_ascii_alphabetic())
                    .find(|word| !word.is_empty())
                {
                    if NUMBER_WORDS.contains(&word) {
                        amounts.push(word.to_string());
                    }
                }
            }
        }
    }
    for marker in ["rupees", "mbps", "gbps"] {
        for (index, _) in lower.match_indices(marker) {
            if let Some(amount) = number_before(&lower[..index]) {
                amounts.push(amount);
            } else if marker == "rupees" {
                if let Some(amount) = spelled_before(&lower[..index]) {
                    amounts.push(amount);
                }
            }
        }
    }
    if let Some(index) = lower.find("amount") {
        if let Some(amount) = number_at(&lower[index + "amount".len()..]) {
            amounts.push(amount);
        }
    }
    amounts.sort();
    amounts.dedup();
    amounts
}

#[test]
fn the_named_rows_require_pairwise_distinct_first_answers() {
    let rows = [
        "subscription",
        "wifi_fault",
        "wifi_slow",
        "mobile_signal",
        "mobile_slow",
    ]
    .map(scenario_for);
    for (index, row) in rows.iter().enumerate() {
        assert!(
            !row.first_answer_all.is_empty(),
            "{} has no required first-answer markers",
            row.key
        );
        for (other_index, other) in rows.iter().enumerate() {
            if index == other_index {
                continue;
            }
            let answer = other.first_answer_all.join(" ");
            let passes = row
                .first_answer_all
                .iter()
                .all(|marker| answer.contains(marker))
                && !row
                    .first_answer_forbidden
                    .iter()
                    .any(|marker| answer.contains(marker));
            assert!(
                !passes,
                "{}'s proof-of-plan answer {:?} would pass {}'s gate",
                other.key, answer, row.key
            );
        }
    }
}

#[test]
fn the_amount_scanner_catches_rs_and_spelled_amounts() {
    assert_eq!(spoken_amounts("Rs 1300 is the credit."), vec!["1300"]);
    assert_eq!(spoken_amounts("Amount: ₹1,300."), vec!["1300"]);
    assert!(
        spoken_amounts("The credit is one thousand three hundred rupees.")
            .iter()
            .any(|amount| amount == "one thousand three hundred")
    );
    assert!(spoken_amounts("The bill is three hundred rupees.")
        .iter()
        .any(|amount| amount == "three hundred"));
    assert_eq!(spoken_amounts("The credit is fifty rupees."), vec!["fifty"]);
    assert_eq!(spoken_amounts("A credit of Rs fifty."), vec!["fifty"]);
}
