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
