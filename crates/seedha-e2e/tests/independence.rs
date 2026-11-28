//! Independence checks that run with the normal workspace suite.

use std::process::Command;

fn tree(package: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("cargo")
        .args(["tree", "-p", package, "--edges", "normal", "--depth", "1"])
        .current_dir(root)
        .output()
        .expect("cargo tree runs");
    assert!(
        output.status.success(),
        "cargo tree {package} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

#[test]
fn neither_agent_depends_on_the_other_or_on_core() {
    let caller = tree("seedha-caller");
    let care = tree("seedha-care");

    for other in ["seedha-care", "seedha-core"] {
        assert!(
            !caller.contains(other),
            "caller tree contains {other}:\n{caller}"
        );
    }
    for other in ["seedha-caller", "seedha-core"] {
        assert!(!care.contains(other), "care tree contains {other}:\n{care}");
    }
    assert!(caller.contains("seedha-line-protocol"), "{caller}");
    assert!(care.contains("seedha-line-protocol"), "{care}");
}

#[test]
fn an_unknown_line_event_is_rejected_by_the_protocol() {
    let result = serde_json::from_str::<seedha_line_protocol::LineEvent>(
        r#"{"type":"care_next_line","text":"the credit is approved"}"#,
    );
    assert!(result.is_err(), "an unknown event type was accepted");
}

#[test]
fn the_line_log_schema_is_closed() {
    assert_eq!(
        seedha_line_protocol::LINE_LOG_KINDS,
        &[
            "audio",
            "transcript",
            "dtmf",
            "state",
            "connect",
            "turn",
            "interrupt"
        ]
    );
}

const RAW_INTAKE: &str = "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.";
const CALLER_PROMPT: &str = include_str!("../../seedha-caller/src/prompt.rs");
const CALLER_GUARD: &str = include_str!("../../seedha-caller/src/guard.rs");
const CALLER_MAIN: &str = include_str!("../../seedha-caller/src/main.rs");
const CALLER_TOOLS: &str = include_str!("../../seedha-caller/src/tools.rs");
const CARE_PROMPTS: &str = include_str!("../../seedha-care/src/prompts.rs");
const CARE_GUARD: &str = include_str!("../../seedha-care/src/guard.rs");
const CARE_MAIN: &str = include_str!("../../seedha-care/src/main.rs");
const CARE_TOOLS: &str = include_str!("../../seedha-care/src/tools.rs");

fn production(source: &str) -> &str {
    source.split("#[cfg(test)]").next().unwrap_or(source)
}

#[test]
fn the_caller_sources_carry_no_care_plan() {
    for source in [
        CALLER_PROMPT,
        production(CALLER_TOOLS),
        production(CALLER_GUARD),
        production(CALLER_MAIN),
    ] {
        for forbidden in [
            "Neha",
            "Priya",
            "Suresh",
            "front office",
            "broadband technical",
            "billing and retention",
            "retention",
            "billing",
            "10 and 12",
            "10:00-12:00",
            "29 November",
            "tomorrow",
            "CR-3DAY",
            "AIRTEL-",
            "transfer_to_",
        ] {
            assert!(
                !source.contains(forbidden),
                "caller source contains the care-side plan: {forbidden}"
            );
        }
    }
}

#[test]
fn the_care_sources_carry_no_raw_intake() {
    for source in [
        production(CARE_PROMPTS),
        production(CARE_GUARD),
        production(CARE_MAIN),
        production(CARE_TOOLS),
    ] {
        assert!(
            !source.contains(RAW_INTAKE),
            "care source contains the raw intake"
        );
        for forbidden in [
            "I have restarted it twice. Please get me a line test",
            "red light. I have restarted it twice",
            "Please get me a line test and a credit note",
        ] {
            assert!(
                !source.contains(forbidden),
                "care source contains the raw intake: {forbidden}"
            );
        }
    }
}

#[test]
fn the_wire_events_carry_no_prompt_or_tool_field() {
    let turn = seedha_line_protocol::LineEvent::Turn {
        at_ms: 1,
        context: seedha_line_protocol::TurnContext {
            state: seedha_line_protocol::LineState::YourTurn,
            connected: None,
            hold_ms: 0,
            far_end_speech_end_ms: 0,
            gap_ms: 650,
            reason: seedha_line_protocol::TurnReason::Reply,
        },
    };
    let json = serde_json::to_string(&turn).expect("serializable");
    for forbidden in ["prompt", "tool", "model", "history", "telemetry"] {
        assert!(
            !json.contains(forbidden),
            "turn event carries {forbidden}: {json}"
        );
    }
}
