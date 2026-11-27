use chrono::{DateTime, TimeZone, Utc};
use seedha_core::leg::{EndReason, LegAction, LegEvent, LegState, LegStateMachine};
use seedha_core::{parse_menu, Decision, EscalationLevel, Menu};

fn at() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 27, 18, 0, 0)
        .single()
        .expect("fixed timestamp")
}

fn menu(prompt: &str) -> Menu {
    parse_menu(prompt)
}

fn listening() -> LegStateMachine {
    let mut machine = LegStateMachine::new();
    machine.on_event(LegEvent::Answered { at: at() });
    machine
}

fn prompt(machine: &mut LegStateMachine, text: &str) {
    let parsed = menu(text);
    machine.on_event(LegEvent::Prompt {
        text: text.to_string(),
        options: parsed.items,
    });
}

fn press(machine: &mut LegStateMachine, digit: char, confidence: f32) -> Vec<LegAction> {
    machine.on_event(LegEvent::Decision {
        decision: Decision::Press {
            digit,
            confidence,
            reason: "test".into(),
        },
    })
}

fn reach_human(machine: &mut LegStateMachine) {
    machine.on_event(LegEvent::HoldStarted);
    for _ in 0..2 {
        machine.on_event(LegEvent::AudioWindow {
            speech: 1.0,
            music: 0.0,
            transcript: "Hello, this is Priya. How can I help you?".into(),
        });
    }
}

#[test]
fn leg_starts_dialing() {
    let machine = LegStateMachine::new();
    assert_eq!(machine.state(), LegState::Dialing);
}

#[test]
fn answered_moves_to_listening() {
    let mut machine = LegStateMachine::new();

    let actions = machine.on_event(LegEvent::Answered { at: at() });

    assert_eq!(actions, vec![]);
    assert_eq!(machine.state(), LegState::Listening);
}

#[test]
fn prompt_and_press_sends_the_digit() {
    let mut machine = listening();
    prompt(
        &mut machine,
        "For cards press 1. For loans press 2. For complaints press 3.",
    );

    let actions = press(&mut machine, '3', 0.9);

    assert_eq!(actions, vec![LegAction::Press('3')]);
    assert_eq!(machine.state(), LegState::Pressing);
}

#[test]
fn wait_decision_waits_one_prompt_window() {
    let mut machine = listening();

    let actions = machine.on_event(LegEvent::Decision {
        decision: Decision::Wait {
            reason: "recorded apology".into(),
        },
    });

    assert_eq!(actions, vec![LegAction::Wait(8)]);
}

#[test]
fn operator_decision_presses_zero_when_the_menu_has_one() {
    let mut machine = listening();
    prompt(
        &mut machine,
        "Press 1 for billing. Press 0 for an operator.",
    );

    let actions = machine.on_event(LegEvent::Decision {
        decision: Decision::Operator { confidence: 0.9 },
    });

    assert_eq!(actions, vec![LegAction::Press('0')]);
}

#[test]
fn operator_decision_without_a_zero_waits() {
    let mut machine = listening();
    prompt(
        &mut machine,
        "Press 1 for billing. Press 2 for technical support.",
    );

    let actions = machine.on_event(LegEvent::Decision {
        decision: Decision::Operator { confidence: 0.9 },
    });

    assert_eq!(actions, vec![LegAction::Wait(8)]);
}

#[test]
fn press_outside_the_menu_falls_back_to_operator() {
    let mut machine = listening();
    prompt(
        &mut machine,
        "Press 1 for billing. Press 2 for technical support. Press 0 for an operator.",
    );

    let actions = press(&mut machine, '9', 0.95);

    assert_eq!(actions, vec![LegAction::Press('0')]);
}

#[test]
fn low_confidence_press_falls_back_to_operator() {
    let mut machine = listening();
    prompt(
        &mut machine,
        "Press 1 for billing. Press 2 for technical support. Press 0 for an operator.",
    );

    let actions = press(&mut machine, '2', 0.4);

    assert_eq!(actions, vec![LegAction::Press('0')]);
}

#[test]
fn low_confidence_without_an_operator_waits() {
    let mut machine = listening();
    prompt(
        &mut machine,
        "Press 1 for billing. Press 2 for technical support.",
    );

    let actions = press(&mut machine, '2', 0.4);

    assert_eq!(actions, vec![LegAction::Wait(8)]);
}

#[test]
fn a_repeated_menu_forces_the_operator() {
    let mut machine = listening();
    let text = "Press 1 for billing. Press 2 for technical support. Press 0 for an operator.";
    prompt(&mut machine, text);
    assert_eq!(press(&mut machine, '2', 0.95), vec![LegAction::Press('2')]);

    prompt(&mut machine, text);
    let actions = press(&mut machine, '2', 0.95);

    assert_eq!(actions, vec![LegAction::Press('0')]);
}

#[test]
fn two_live_windows_detect_a_human_while_holding() {
    let mut machine = listening();
    machine.on_event(LegEvent::HoldStarted);

    let first = machine.on_event(LegEvent::AudioWindow {
        speech: 1.0,
        music: 0.0,
        transcript: "Hello, this is Priya. How can I help you?".into(),
    });
    assert_eq!(first, vec![]);
    assert_eq!(machine.state(), LegState::Holding);

    let second = machine.on_event(LegEvent::AudioWindow {
        speech: 1.0,
        music: 0.0,
        transcript: "Yes, speaking. How can I help?".into(),
    });

    assert_eq!(second, vec![]);
    assert_eq!(machine.state(), LegState::HumanDetected);
}

#[test]
fn a_recorded_hold_message_never_detects_a_human() {
    let mut machine = listening();
    machine.on_event(LegEvent::HoldStarted);

    for _ in 0..4 {
        machine.on_event(LegEvent::AudioWindow {
            speech: 1.0,
            music: 0.2,
            transcript: "Your call is important to us. Please continue to hold.".into(),
        });
    }

    assert_eq!(machine.state(), LegState::Holding);
}

#[test]
fn a_verified_department_bridges() {
    let mut machine = listening();
    reach_human(&mut machine);

    let actions = machine.on_event(LegEvent::DepartmentVerified { ok: true });

    assert_eq!(actions, vec![LegAction::Bridge]);
    assert_eq!(machine.state(), LegState::Bridging);

    machine.on_event(LegEvent::Bridged);
    assert_eq!(machine.state(), LegState::Bridged);
}

#[test]
fn a_wrong_department_requests_one_transfer_then_escalates() {
    let mut machine = listening().with_department("broadband technical");
    reach_human(&mut machine);

    let transfer = machine.on_event(LegEvent::DepartmentVerified { ok: false });
    assert_eq!(
        transfer,
        vec![LegAction::RequestTransfer {
            department: "broadband technical".into(),
        }]
    );
    assert_eq!(machine.state(), LegState::Listening);

    let escalate = machine.on_event(LegEvent::DepartmentVerified { ok: false });
    assert_eq!(escalate, vec![LegAction::Escalate(EscalationLevel::Nodal)]);
    assert_eq!(machine.state(), LegState::Failed);
}

#[test]
fn nine_hundred_seconds_of_hold_offers_one_callback() {
    let mut machine = listening();
    machine.on_event(LegEvent::HoldStarted);

    assert_eq!(machine.on_event(LegEvent::Tick { elapsed_s: 899 }), vec![]);
    assert_eq!(
        machine.on_event(LegEvent::Tick { elapsed_s: 900 }),
        vec![LegAction::Speak(
            "This call is taking longer than expected. I can call you back instead of waiting."
                .to_string()
        )]
    );
    assert_eq!(machine.on_event(LegEvent::Tick { elapsed_s: 960 }), vec![]);
    assert_eq!(machine.state(), LegState::Holding);
}

#[test]
fn budget_exhaustion_fails_the_leg_and_ends_it() {
    let mut machine = listening();

    let actions = machine.on_event(LegEvent::BudgetExhausted);

    assert_eq!(actions, vec![LegAction::End(EndReason::BudgetExhausted)]);
    assert_eq!(machine.state(), LegState::Failed);
}

#[test]
fn ended_is_terminal() {
    let mut machine = listening();
    machine.on_event(LegEvent::Ended {
        reason: EndReason::Cancelled,
    });
    assert_eq!(machine.state(), LegState::Ended);

    assert_eq!(machine.on_event(LegEvent::Answered { at: at() }), vec![]);
    assert_eq!(machine.on_event(LegEvent::HoldStarted), vec![]);
    assert_eq!(machine.on_event(LegEvent::Tick { elapsed_s: 900 }), vec![]);
    assert_eq!(machine.on_event(LegEvent::BudgetExhausted), vec![]);
    assert_eq!(machine.state(), LegState::Ended);
}

#[test]
fn a_user_reply_types_digits_back_into_the_call() {
    let mut machine = listening();
    machine.on_event(LegEvent::Decision {
        decision: Decision::AskUser {
            field: seedha_core::Field::AccountLast4,
            prompt: "What are the last four digits?".into(),
        },
    });
    assert_eq!(machine.state(), LegState::AwaitingUser);

    let actions = machine.on_event(LegEvent::UserReply {
        value: "4821".into(),
    });

    assert_eq!(
        actions,
        vec![LegAction::PressSequence {
            digits: "4821".into(),
            gap_ms: 120,
        }]
    );
    assert_eq!(machine.state(), LegState::Listening);
}

#[test]
fn a_known_fact_with_digits_is_entered_as_one_sequence() {
    let mut machine = listening();

    let actions = machine.on_event(LegEvent::Decision {
        decision: Decision::SendFact {
            field: seedha_core::Field::AccountLast4,
            value: "4821".into(),
        },
    });

    assert_eq!(
        actions,
        vec![LegAction::PressSequence {
            digits: "4821".into(),
            gap_ms: 120,
        }]
    );
}

#[test]
fn a_known_fact_with_text_is_spoken() {
    let mut machine = listening();

    let actions = machine.on_event(LegEvent::Decision {
        decision: Decision::SendFact {
            field: seedha_core::Field::Name,
            value: "Asha".into(),
        },
    });

    assert_eq!(actions, vec![LegAction::Speak("Asha".into())]);
}

#[test]
fn a_model_human_waits_for_the_audio_detector() {
    let mut machine = listening();

    let actions = machine.on_event(LegEvent::Decision {
        decision: Decision::Human { confidence: 0.9 },
    });

    assert_eq!(actions, vec![]);
    assert_eq!(machine.state(), LegState::Listening);

    machine.on_event(LegEvent::AudioWindow {
        speech: 1.0,
        music: 0.0,
        transcript: "Hello, this is Priya. How can I help you?".into(),
    });
    machine.on_event(LegEvent::AudioWindow {
        speech: 1.0,
        music: 0.0,
        transcript: "Yes, speaking. How can I help?".into(),
    });

    assert_eq!(machine.state(), LegState::VerifyingDepartment);
}

#[test]
fn audio_then_a_human_decision_starts_verification() {
    let mut machine = listening();
    reach_human(&mut machine);

    let actions = machine.on_event(LegEvent::Decision {
        decision: Decision::Human { confidence: 0.9 },
    });

    assert_eq!(actions, vec![]);
    assert_eq!(machine.state(), LegState::VerifyingDepartment);
}
