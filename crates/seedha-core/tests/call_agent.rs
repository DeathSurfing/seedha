use seedha_core::{
    parse_menu, AgentOutcome, Budget, CallAgent, Decision, Field, Goal, InputType, IssueKind,
    Phase, TurnKind, UserQuestion,
};

fn goal() -> Goal {
    Goal {
        company: "Airtel".into(),
        issue: IssueKind::BroadbandOutage,
        target_department: "broadband technical support".into(),
        desired_outcome: "a line test and a credit note".into(),
    }
}

fn menu(prompt: &str) -> seedha_core::Menu {
    parse_menu(prompt)
}

#[test]
fn a_clear_menu_match_acts_without_the_model() {
    let mut agent = CallAgent::new(goal());
    let menu = menu("For mobile press 1. For broadband technical support press 2.");

    let outcome = agent.on_turn(
        "For mobile press 1. For broadband technical support press 2.",
        &TurnKind::Menu,
        Some(&menu),
        None,
    );

    assert_eq!(
        outcome,
        AgentOutcome::Act(Decision::Press {
            digit: '2',
            confidence: 1.0,
            reason: "fast path: broadband technical support".into(),
        })
    );
    assert_eq!(agent.belief().ivr.path, vec!['2']);
    assert_eq!(agent.belief().budget.turns_left, 11);
    assert_eq!(agent.belief().turns.len(), 1);
}

#[test]
fn a_data_request_without_the_fact_asks_the_user() {
    let mut agent = CallAgent::new(goal());

    let outcome = agent.on_turn(
        "Please enter your account number.",
        &TurnKind::DataRequest {
            field: Field::AccountNumber,
        },
        None,
        None,
    );

    assert_eq!(
        outcome,
        AgentOutcome::Ask(UserQuestion {
            field: Field::AccountNumber,
            prompt: "What is your account number?".into(),
            input_type: InputType::Digits,
            timeout_s: 60,
        })
    );
}

#[test]
fn the_answer_is_stored_and_the_next_turn_sends_it() {
    let mut agent = CallAgent::new(goal());
    let turn = TurnKind::DataRequest {
        field: Field::AccountNumber,
    };

    let asked = agent.on_turn("Please enter your account number.", &turn, None, None);
    assert!(matches!(asked, AgentOutcome::Ask(_)));

    assert!(agent.answer(Field::AccountNumber, "9988776655"));

    let outcome = agent.on_turn("Please enter your account number.", &turn, None, None);

    assert_eq!(
        outcome,
        AgentOutcome::Act(Decision::SendFact {
            field: Field::AccountNumber,
            value: "9988776655".into(),
        })
    );
    assert_eq!(
        agent.belief().fact(&Field::AccountNumber),
        Some("9988776655")
    );
}

#[test]
fn ticking_advances_the_seconds_budget() {
    let mut agent = CallAgent::new(goal());

    agent.tick(899);
    assert!(!agent.belief().exhausted());

    agent.tick(1);
    assert!(agent.belief().exhausted());
}

#[test]
fn a_model_call_spends_the_model_budget() {
    let mut agent = CallAgent::new(goal());

    for _ in 0..20 {
        agent.note_model_call();
    }

    assert!(agent.belief().exhausted());
}

#[test]
fn an_otp_is_asked_but_never_stored() {
    let mut agent = CallAgent::new(goal());

    let first = agent.on_turn(
        "Enter the OTP sent to your phone.",
        &TurnKind::DataRequest { field: Field::Otp },
        None,
        None,
    );
    assert_eq!(
        first,
        AgentOutcome::Ask(UserQuestion {
            field: Field::Otp,
            prompt: "Please enter the OTP on your phone. I will not store it.".into(),
            input_type: InputType::Otp,
            timeout_s: 60,
        })
    );

    assert!(!agent.answer(Field::Otp, "482913"));
    assert_eq!(agent.belief().fact(&Field::Otp), None);

    let second = agent.on_turn(
        "Enter the OTP sent to your phone.",
        &TurnKind::DataRequest { field: Field::Otp },
        None,
        None,
    );
    assert_eq!(
        second,
        AgentOutcome::Act(Decision::Wait {
            reason: "question already asked".into(),
        })
    );
}

#[test]
fn a_repeated_menu_becomes_a_dead_end() {
    let mut agent = CallAgent::new(goal());
    let menu = menu("For cards press 1. For loans press 2. For an operator press 0.");
    let text = "For cards press 1. For loans press 2. For an operator press 0.";
    let proposed = Decision::Press {
        digit: '1',
        confidence: 0.9,
        reason: "cards".into(),
    };

    let first = agent.on_turn(text, &TurnKind::Menu, Some(&menu), Some(proposed.clone()));
    assert_eq!(first, AgentOutcome::Act(proposed));

    let second = agent.on_turn(text, &TurnKind::Menu, Some(&menu), None);
    assert_eq!(
        second,
        AgentOutcome::Act(Decision::Operator { confidence: 1.0 })
    );
    assert!(agent.belief().is_dead_end(&menu.fingerprint()));
}

#[test]
fn a_low_budget_prefers_the_operator() {
    let mut agent = CallAgent::new(goal()).with_budget(Budget {
        turns_left: 3,
        ..Budget::default()
    });
    let menu = menu(
        "For mobile press 1. For broadband technical support press 2. For an operator press 0.",
    );

    let outcome = agent.on_turn(
        "For mobile press 1. For broadband technical support press 2. For an operator press 0.",
        &TurnKind::Menu,
        Some(&menu),
        None,
    );

    assert_eq!(
        outcome,
        AgentOutcome::Act(Decision::Operator { confidence: 1.0 })
    );
}

#[test]
fn a_proposed_digit_outside_the_menu_is_guarded() {
    let mut agent = CallAgent::new(goal());
    let menu = menu("For mobile press 1. For billing press 2. For an operator press 0.");

    let outcome = agent.on_turn(
        "For mobile press 1. For billing press 2. For an operator press 0.",
        &TurnKind::Menu,
        Some(&menu),
        Some(Decision::Press {
            digit: '9',
            confidence: 0.95,
            reason: "wrong".into(),
        }),
    );

    assert_eq!(
        outcome,
        AgentOutcome::Act(Decision::Operator { confidence: 1.0 })
    );
}

#[test]
fn budget_exhaustion_returns_done() {
    let mut agent = CallAgent::new(goal());

    for _ in 0..12 {
        let outcome = agent.on_turn("noise", &TurnKind::Unknown, None, None);
        assert_eq!(
            outcome,
            AgentOutcome::Act(Decision::Wait {
                reason: "no decision supplied".into(),
            })
        );
    }

    assert_eq!(agent.belief().budget.turns_left, 0);
    assert_eq!(
        agent.on_turn("noise", &TurnKind::Unknown, None, None),
        AgentOutcome::Done
    );
}

#[test]
fn a_voicemail_ends_the_agent_loop() {
    let mut agent = CallAgent::new(goal());

    let outcome = agent.on_turn(
        "Please leave a message after the beep.",
        &TurnKind::Voicemail,
        None,
        None,
    );

    assert_eq!(outcome, AgentOutcome::Done);
    assert_eq!(agent.belief().phase, Phase::Done);
    assert!(agent.belief().is_dead_end("voicemail"));
}

#[test]
fn a_human_turn_starts_department_verification() {
    let mut agent = CallAgent::new(goal());

    let outcome = agent.on_turn(
        "Hello, this is Priya. How can I help you?",
        &TurnKind::Human,
        None,
        None,
    );

    assert_eq!(
        outcome,
        AgentOutcome::Act(Decision::Human { confidence: 1.0 })
    );
    assert_eq!(agent.belief().phase, Phase::Verifying);
    assert_eq!(
        agent
            .belief()
            .plan
            .current()
            .map(|subgoal| subgoal.name.as_str()),
        Some("verify_department")
    );
}

#[test]
fn the_ask_timeout_is_configurable() {
    let mut agent = CallAgent::new(goal()).with_ask_timeout(15);

    let outcome = agent.on_turn(
        "Please enter your pincode.",
        &TurnKind::DataRequest {
            field: Field::Pincode,
        },
        None,
        None,
    );

    assert_eq!(
        outcome,
        AgentOutcome::Ask(UserQuestion {
            field: Field::Pincode,
            prompt: "What is your pincode?".into(),
            input_type: InputType::Digits,
            timeout_s: 15,
        })
    );
}
