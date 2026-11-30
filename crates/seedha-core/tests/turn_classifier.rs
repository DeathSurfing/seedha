use seedha_core::{classify_turn, Field, TurnKind};

#[test]
fn two_menu_options_classify_as_menu() {
    let turn = classify_turn(
        "For cards press 1. For loans press 2. For complaints press 3.",
        1.0,
        0.0,
    );
    assert_eq!(turn, TurnKind::Menu);
}

#[test]
fn a_single_option_is_not_a_menu() {
    let turn = classify_turn("Press 1 to confirm your appointment.", 1.0, 0.0);
    assert_eq!(turn, TurnKind::Confirmation);
}

#[test]
fn the_audio_gate_wins_over_menu_keywords() {
    let turn = classify_turn(
        "Press 1 for billing. Press 2 for technical support.",
        0.2,
        0.9,
    );
    assert_eq!(turn, TurnKind::Hold);
}

#[test]
fn hold_music_classifies_as_hold() {
    let turn = classify_turn(
        "Your call is important to us. Please continue to hold.",
        0.1,
        0.8,
    );
    assert_eq!(turn, TurnKind::Hold);
}

#[test]
fn a_live_greeting_classifies_as_human() {
    let turn = classify_turn("Hello, this is Priya. How can I help you?", 1.0, 0.0);
    assert_eq!(turn, TurnKind::Human);
}

#[test]
fn a_message_prompt_classifies_as_voicemail() {
    let turn = classify_turn("Please leave a message after the beep.", 1.0, 0.0);
    assert_eq!(turn, TurnKind::Voicemail);
}

#[test]
fn an_unavailable_message_classifies_as_voicemail() {
    let turn = classify_turn(
        "The person you are calling is not available right now.",
        1.0,
        0.0,
    );
    assert_eq!(turn, TurnKind::Voicemail);
}

#[test]
fn an_account_number_request_classifies_as_a_data_request() {
    let turn = classify_turn("Please enter your account number.", 1.0, 0.0);
    assert_eq!(
        turn,
        TurnKind::DataRequest {
            field: Field::AccountNumber
        }
    );
}

#[test]
fn last_four_digits_win_over_account_number() {
    let turn = classify_turn(
        "Enter the last four digits of your account number.",
        1.0,
        0.0,
    );
    assert_eq!(
        turn,
        TurnKind::DataRequest {
            field: Field::AccountLast4
        }
    );
}

#[test]
fn an_otp_request_classifies_as_an_otp_request() {
    let turn = classify_turn("Please enter the OTP sent to your phone.", 1.0, 0.0);
    assert_eq!(turn, TurnKind::DataRequest { field: Field::Otp });
}

#[test]
fn a_date_of_birth_request_classifies_as_dob() {
    let turn = classify_turn("What is your date of birth?", 1.0, 0.0);
    assert_eq!(turn, TurnKind::DataRequest { field: Field::Dob });
}

#[test]
fn a_pincode_request_classifies_as_pincode() {
    let turn = classify_turn("Please enter your pincode.", 1.0, 0.0);
    assert_eq!(
        turn,
        TurnKind::DataRequest {
            field: Field::Pincode
        }
    );
}

#[test]
fn a_complaint_id_request_classifies_as_complaint_id() {
    let turn = classify_turn("Please tell me your complaint id.", 1.0, 0.0);
    assert_eq!(
        turn,
        TurnKind::DataRequest {
            field: Field::ComplaintId
        }
    );
}

#[test]
fn a_hindi_pincode_request_classifies_as_pincode() {
    let turn = classify_turn("कृपया अपना पिन कोड दर्ज करें.", 1.0, 0.0);
    assert_eq!(
        turn,
        TurnKind::DataRequest {
            field: Field::Pincode
        }
    );
}

#[test]
fn a_data_request_with_confirm_and_cancel_keys_is_not_a_menu() {
    let turn = classify_turn(
        "Please enter your account number. Press 1 to confirm. Press 2 to cancel.",
        1.0,
        0.0,
    );
    assert_eq!(
        turn,
        TurnKind::DataRequest {
            field: Field::AccountNumber
        }
    );
}

#[test]
fn a_confirmation_question_classifies_as_confirmation() {
    let turn = classify_turn("Is that correct?", 1.0, 0.0);
    assert_eq!(turn, TurnKind::Confirmation);
}

#[test]
fn silence_classifies_as_dead() {
    let turn = classify_turn("", 0.0, 0.0);
    assert_eq!(turn, TurnKind::Dead);
}

#[test]
fn a_beep_classifies_as_dead() {
    let turn = classify_turn("beep", 0.9, 0.0);
    assert_eq!(turn, TurnKind::Dead);
}

#[test]
fn ordinary_speech_classifies_as_unknown() {
    let turn = classify_turn("The weather is nice today.", 1.0, 0.0);
    assert_eq!(turn, TurnKind::Unknown);
}
