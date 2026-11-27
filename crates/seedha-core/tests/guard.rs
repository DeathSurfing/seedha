use seedha_core::{guard_decision, parse_menu, Decision, Menu};

fn menu(prompt: &str) -> Menu {
    parse_menu(prompt)
}

fn press(digit: char, confidence: f32) -> Decision {
    Decision::Press {
        digit,
        confidence,
        reason: "closest label".into(),
    }
}

#[test]
fn a_confident_press_inside_the_menu_is_kept() {
    let menu = menu("Press 1 for billing. Press 2 for technical support.");

    let guarded = guard_decision(Some(&menu), press('2', 0.9), false);

    assert_eq!(guarded, press('2', 0.9));
}

#[test]
fn a_digit_outside_the_menu_becomes_the_operator() {
    let menu = menu("Press 1 for billing. Press 2 for technical support. Press 0 for an operator.");

    let guarded = guard_decision(Some(&menu), press('9', 0.95), false);

    assert_eq!(guarded, Decision::Operator { confidence: 1.0 });
}

#[test]
fn a_digit_outside_the_menu_waits_when_there_is_no_operator() {
    let menu = menu("Press 1 for billing. Press 2 for technical support.");

    let guarded = guard_decision(Some(&menu), press('9', 0.95), false);

    assert_eq!(
        guarded,
        Decision::Wait {
            reason: "digit not in menu".into()
        }
    );
}

#[test]
fn a_press_below_the_confidence_floor_becomes_the_operator() {
    let menu = menu("Press 1 for billing. Press 2 for technical support. Press 0 for an operator.");

    let guarded = guard_decision(Some(&menu), press('2', 0.54), false);

    assert_eq!(guarded, Decision::Operator { confidence: 1.0 });
}

#[test]
fn a_press_below_the_confidence_floor_waits_when_there_is_no_operator() {
    let menu = menu("Press 1 for billing. Press 2 for technical support.");

    let guarded = guard_decision(Some(&menu), press('2', 0.54), false);

    assert_eq!(
        guarded,
        Decision::Wait {
            reason: "low confidence".into()
        }
    );
}

#[test]
fn a_repeated_menu_forces_the_operator() {
    let menu = menu("Press 1 for billing. Press 2 for technical support. Press 0 for an operator.");

    let guarded = guard_decision(Some(&menu), press('2', 0.95), true);

    assert_eq!(guarded, Decision::Operator { confidence: 1.0 });
}

#[test]
fn a_repeated_menu_waits_when_there_is_no_operator() {
    let menu = menu("Press 1 for billing. Press 2 for technical support.");

    let guarded = guard_decision(Some(&menu), press('2', 0.95), true);

    assert_eq!(
        guarded,
        Decision::Wait {
            reason: "menu repeated".into()
        }
    );
}

#[test]
fn a_press_without_a_menu_waits() {
    let guarded = guard_decision(None, press('2', 0.95), false);

    assert_eq!(
        guarded,
        Decision::Wait {
            reason: "no menu to press against".into()
        }
    );
}

#[test]
fn non_press_decisions_pass_through() {
    let menu = menu("Press 1 for billing. Press 2 for technical support.");

    assert_eq!(
        guard_decision(
            Some(&menu),
            Decision::Wait {
                reason: "hold music".into()
            },
            false
        ),
        Decision::Wait {
            reason: "hold music".into()
        }
    );
    assert_eq!(
        guard_decision(Some(&menu), Decision::Human { confidence: 0.9 }, false),
        Decision::Human { confidence: 0.9 }
    );
    assert_eq!(
        guard_decision(
            None,
            Decision::Hangup {
                reason: "voicemail".into()
            },
            false
        ),
        Decision::Hangup {
            reason: "voicemail".into()
        }
    );
}
