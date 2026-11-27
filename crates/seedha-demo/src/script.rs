use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use chrono::{Days, Local, NaiveDate};
use seedha_core::{
    extract_outcome, fast_path, guard, guard_decision, parse_menu, Action, Decision, Field,
    Guarded, Menu,
};
use serde::Deserialize;
use tokio::time::sleep;

use crate::{
    events::{AudioView, DemoEvent, OptionView},
    model::{
        canned_care_reply, canned_reply, CareRequest, ConversationRequest, DecisionRequest,
        ModelClient,
    },
    state::AppState,
    tts::{self, Voice},
};

const COMPANY: &str = "Airtel";
const GOAL: &str =
    "reach broadband technical support and get a line test and a credit note for a three-day outage";
const DEFAULT_REQUEST: &str = "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.";
const REGISTERED_MOBILE: &str = "98123 45678";
const COMPLAINT_ID: &str = "AIRTEL-4821";
const FOLLOW_UP: &str = "30 Nov, 11 am";
const MAX_CARE_TURNS: usize = 8;
const GAP: Duration = Duration::from_millis(350);
const CLIPS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/audio/clips.json"
));

const FACTS: &[(&str, &str)] = &[
    ("registered mobile", REGISTERED_MOBILE),
    ("issue", "Airtel broadband has been down for three days"),
    ("symptom", "the router shows a red light"),
    (
        "tried",
        "restarted the router twice, the red light stays on",
    ),
    ("ask", "a line test and a credit note for the three days"),
    (
        "role",
        "AI assistant calling on the customer's behalf; not the customer",
    ),
];

const FIXED_CLIP_IDS: &[&str] = &["agent-disclosure", "ivr-root", "ivr-technical", "hold"];

const ROOT_OPTIONS: &[(char, &str)] = &[
    ('1', "new connections"),
    ('2', "existing services"),
    ('3', "billing"),
];
const TECHNICAL_OPTIONS: &[(char, &str)] = &[
    ('1', "sales"),
    ('2', "technical support"),
    ('3', "account changes"),
];

#[derive(Debug, Clone, Deserialize)]
pub struct Clip {
    pub id: String,
    pub file: String,
    pub speaker: String,
    pub text: String,
    pub ms: u64,
}

#[derive(Debug, Deserialize)]
struct ClipBook {
    clips: Vec<Clip>,
}

pub struct Clips {
    by_id: BTreeMap<String, Clip>,
}

impl Clips {
    pub fn load() -> Self {
        let book: ClipBook = serde_json::from_str(CLIPS_JSON).expect("clips.json parses");
        Self {
            by_id: book
                .clips
                .into_iter()
                .map(|clip| (clip.id.clone(), clip))
                .collect(),
        }
    }

    fn get(&self, id: &str) -> &Clip {
        self.by_id
            .get(id)
            .unwrap_or_else(|| panic!("clips.json has no clip '{id}'"))
    }
}

struct Turn {
    text: String,
    source: String,
    latency_ms: u32,
    audio: Option<tts::GeneratedAudio>,
}

impl Turn {
    fn ms(&self) -> u64 {
        self.audio
            .as_ref()
            .map(|audio| audio.ms)
            .unwrap_or_else(|| tts::estimate_ms(&self.text))
    }
}

struct OutcomeView {
    complaint_id: String,
    promised: String,
    follow_up: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CareStage {
    Opening,
    Confirm,
    Mobile,
    Issue,
    Restart,
    Offer,
    Complaint,
}

impl CareStage {
    fn next(self) -> Self {
        match self {
            Self::Opening => Self::Confirm,
            Self::Confirm => Self::Mobile,
            Self::Mobile => Self::Issue,
            Self::Issue => Self::Restart,
            Self::Restart => Self::Offer,
            Self::Offer | Self::Complaint => Self::Complaint,
        }
    }

    fn caller_move(self) -> &'static str {
        match self {
            Self::Opening | Self::Confirm => {
                "Open the call in the first person. Start the first sentence with \"I'm calling on behalf of a customer\". Two short sentences, about 25 words. In the first, say the Airtel broadband is down, use the request's own words for the duration, and mention the red light. In the second, ask her to confirm she is with the broadband technical team. Do not mention the line test, the credit note, the mobile number, or the restart."
            }
            Self::Mobile => "Give the registered mobile number. Say nothing else.",
            Self::Issue => {
                "Describe only the outage and the red light in the customer's own words. Say nothing about the restart. Use the request's own duration words. Do not mention the line test or the credit note."
            }
            Self::Restart => {
                "Say you restarted the router twice and the red light stays on. Do not add the line test or the credit note."
            }
            Self::Offer => {
                "Say the time works, ask her to run a line test and add a credit note for the three days, and ask her to raise the complaint and share the complaint id."
            }
            Self::Complaint => "Thank her and close. Do not ask for the complaint id again.",
        }
    }

    fn priya_move(self) -> &'static str {
        match self {
            Self::Opening => {
                "Greet the caller, say you are Priya from Airtel broadband technical support, and ask how you can help."
            }
            Self::Confirm => {
                "Confirm this is the broadband technical team and ask for the registered mobile number."
            }
            Self::Mobile => "Thank the caller for the number and ask for the exact issue.",
            Self::Issue => "Ask whether the caller has restarted the router.",
            Self::Restart => {
                "Offer an engineer visit tomorrow between 10 and 12 and ask whether that works."
            }
            Self::Offer | Self::Complaint => {
                "Give the complaint id AIRTEL-4821 and say the engineer will visit on 29 November."
            }
        }
    }
}

pub fn clean_request(raw: &str) -> String {
    let flat: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control() || ch == '<' || ch == '>' {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = flat.chars().take(280).collect();

    if trimmed.is_empty() {
        DEFAULT_REQUEST.to_string()
    } else {
        trimmed
    }
}

pub async fn run_demo(state: AppState, request: String) {
    let clips = Clips::load();
    for id in FIXED_CLIP_IDS {
        clips.get(id);
    }

    state
        .emit(DemoEvent::Started {
            company: COMPANY.into(),
            issue: request.clone(),
            model: state.model().name().to_string(),
        })
        .await;
    pause(300).await;

    open(&state, "retention", "Retention", "airtel:retention", 180).await;
    open(
        &state,
        "technical",
        "Broadband technical",
        "airtel:bb-tech",
        420,
    )
    .await;
    open(&state, "care", "General care", "airtel:care", 900).await;
    pause(400).await;

    speech(&state, "technical", clips.get("agent-disclosure")).await;
    audio_prompt(&state, "technical", clips.get("ivr-root"), ROOT_OPTIONS).await;
    navigate(
        &state,
        &clips.get("ivr-root").text,
        '2',
        &["The caller has a broadband outage for three days."],
    )
    .await;
    pause(400).await;

    prompt(
        &state,
        "retention",
        "For new connections press 1. For existing services press 2. For billing press 3.",
        &[
            ('1', "new connections"),
            ('2', "existing services"),
            ('3', "billing"),
        ],
    )
    .await;
    pause(250).await;
    scripted_decision(&state, "retention", "2", "existing services").await;
    pause(250).await;

    prompt(
        &state,
        "retention",
        "For billing press 1. For account changes press 2. For an agent press 0.",
        &[
            ('1', "billing"),
            ('2', "account changes"),
            ('0', "an agent"),
        ],
    )
    .await;
    pause(250).await;
    scripted_decision(&state, "retention", "1", "billing").await;
    pause(250).await;

    prompt(
        &state,
        "care",
        "For Hindi press 1. For English press 2.",
        &[('1', "Hindi"), ('2', "English")],
    )
    .await;
    pause(250).await;
    scripted_decision(&state, "care", "2", "English").await;
    pause(250).await;

    prompt(
        &state,
        "care",
        "For mobile press 1. For broadband press 2. For DTH press 3.",
        &[('1', "mobile"), ('2', "broadband"), ('3', "DTH")],
    )
    .await;
    pause(250).await;
    scripted_decision(&state, "care", "2", "broadband").await;
    pause(250).await;

    audio_prompt(
        &state,
        "technical",
        clips.get("ivr-technical"),
        TECHNICAL_OPTIONS,
    )
    .await;
    navigate(
        &state,
        &clips.get("ivr-technical").text,
        '2',
        &[
            "We are inside the existing services branch.",
            "The target is broadband technical.",
        ],
    )
    .await;
    pause(300).await;

    state
        .emit(DemoEvent::Holding {
            leg: "retention".into(),
            seconds: 42,
            note: "Recorded message. No human yet.".into(),
        })
        .await;
    state
        .emit(DemoEvent::Holding {
            leg: "care".into(),
            seconds: 724,
            note: "Long queue. No human yet.".into(),
        })
        .await;
    state
        .emit(DemoEvent::Holding {
            leg: "technical".into(),
            seconds: 18,
            note: "Recorded hold message and music. Waiting for a human.".into(),
        })
        .await;
    let hold_at = Instant::now();
    let hold_ms = play_clip(&state, "technical", clips.get("hold")).await;
    let opening = prepare_care(&state, "", false, CareStage::Opening, "").await;
    sleep_until(hold_at + Duration::from_millis(hold_ms) + GAP).await;

    let mut priya_turns = 1;
    let mut stage = CareStage::Opening.next();
    let mut last_priya = opening.text.clone();
    let mut last_caller = String::new();
    let mut priya_text = opening.text.clone();
    play_turn(&state, "human", &opening, true).await;
    let mut turn_end = Instant::now() + Duration::from_millis(opening.ms());

    let mut asked_confirmation = false;
    let mut verified = false;
    let mut visit_offered = false;
    let mut visit_agreed = false;
    let mut outcome_seen = false;

    let mut caller = prepare_caller(
        &state,
        &priya_text,
        verified,
        &last_caller,
        &request,
        stage.caller_move(),
    )
    .await;

    while priya_turns < MAX_CARE_TURNS {
        let caller_text = caller.text.clone();
        last_caller = caller_text.clone();

        let caller_lower = caller_text.to_lowercase();
        if !asked_confirmation
            && (caller_lower.contains("confirm")
                || caller_lower.contains("broadband technical team"))
        {
            asked_confirmation = true;
        }

        if visit_offered && caller_agrees(&caller_text) {
            visit_agreed = true;
        }

        if stage == CareStage::Issue && caller_lower.contains("restart") {
            stage = CareStage::Restart;
        }

        sleep_until(turn_end + GAP).await;
        play_turn(&state, "agent", &caller, false).await;
        turn_end = Instant::now() + Duration::from_millis(caller.ms());

        let care = prepare_care(&state, &caller_text, visit_agreed, stage, &last_priya).await;
        let care_text = care.text.clone();

        if is_visit_offer(&care_text) {
            visit_offered = true;
        }
        last_priya = care_text.clone();
        priya_turns += 1;

        let confirmed = !verified && asked_confirmation && is_care_confirmation(&care_text);
        if confirmed {
            verified = true;
        }
        let outcome = care_outcome(&care_text);

        if outcome.is_none() && priya_turns < MAX_CARE_TURNS {
            priya_text = care_text;
            stage = stage.next();
            caller = prepare_caller(
                &state,
                &priya_text,
                verified,
                &last_caller,
                &request,
                stage.caller_move(),
            )
            .await;
        }

        sleep_until(turn_end + GAP).await;
        play_turn(&state, "human", &care, false).await;
        turn_end = Instant::now() + Duration::from_millis(care.ms());
        sleep_until(turn_end).await;

        if confirmed {
            state
                .emit(DemoEvent::Verified {
                    leg: "technical".into(),
                    department: "broadband technical".into(),
                })
                .await;
            state
                .emit(DemoEvent::Bridged {
                    leg: "technical".into(),
                    phone: REGISTERED_MOBILE.into(),
                    brief: brief(&request),
                })
                .await;
        }

        if let Some(outcome) = outcome {
            state
                .emit(DemoEvent::Outcome {
                    complaint_id: outcome.complaint_id,
                    promised: outcome.promised,
                    follow_up: outcome.follow_up,
                    user_wait_s: 0,
                    transfers: 0,
                })
                .await;
            outcome_seen = true;
            break;
        }
    }

    if !outcome_seen {
        tracing::warn!("care conversation ended without a complaint id and visit date");
    }

    state
        .emit(DemoEvent::Cancelled {
            leg: "retention".into(),
            reason: "Another leg reached a verified human first.".into(),
        })
        .await;
    state
        .emit(DemoEvent::Cancelled {
            leg: "care".into(),
            reason: "Another leg reached a verified human first.".into(),
        })
        .await;
    state.emit(DemoEvent::Finished).await;
}

fn facts() -> Vec<(String, String)> {
    FACTS
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect()
}

fn brief(request: &str) -> String {
    format!(
        "Broadband technical. Registered mobile {REGISTERED_MOBILE}. Customer request: {request}. Airtel broadband down three days. Router red light after two restarts. Ask for a line test and a three-day credit."
    )
}

async fn prepare_caller(
    state: &AppState,
    priya_text: &str,
    department_confirmed: bool,
    assistant_previous: &str,
    request_text: &str,
    next_move: &'static str,
) -> Turn {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: "Generating the assistant reply.".into(),
        })
        .await;

    let request = ConversationRequest {
        company: COMPANY.into(),
        goal: request_text.into(),
        facts: facts(),
        human_text: priya_text.into(),
        assistant_previous: assistant_previous.into(),
        next_move,
    };

    let (text, source, latency_ms) = match state.model().converse(&request).await {
        Ok(reply) => (reply.text, reply.source, reply.latency_ms),
        Err(error) => {
            tracing::warn!(%error, "assistant model failed, using the scripted fallback");
            (canned_reply(priya_text), "scripted".into(), 0)
        }
    };

    let (text, source) = match guard_reply(&text, &request.facts, priya_text, department_confirmed)
    {
        Ok(()) => (text, source),
        Err(reason) => {
            tracing::warn!(%reason, %text, "caller guard rejected the generated reply");
            (canned_reply(priya_text), "guard".into())
        }
    };

    let audio = tts::synthesize(&text, Voice::Danny).await;
    Turn {
        text,
        source,
        latency_ms,
        audio,
    }
}

async fn prepare_care(
    state: &AppState,
    caller_text: &str,
    visit_agreed: bool,
    stage: CareStage,
    priya_previous: &str,
) -> Turn {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: "Priya is generating her next line.".into(),
        })
        .await;

    let request = CareRequest {
        caller_text: caller_text.into(),
        priya_previous: priya_previous.into(),
        next_move: stage.priya_move(),
    };

    let (text, source, latency_ms) = match state.model().care_converse(&request).await {
        Ok(reply) => (reply.text, reply.source, reply.latency_ms),
        Err(error) => {
            tracing::warn!(%error, "care model failed, using the scripted fallback");
            (canned_care_reply(caller_text), "scripted".into(), 0)
        }
    };

    let (text, source) = match care_guard(&text, caller_text, visit_agreed, stage) {
        Ok(()) => (text, source),
        Err(reason) => {
            tracing::warn!(%reason, %text, "care guard rejected the generated reply");
            (care_fallback(stage), "guard".into())
        }
    };

    let audio = tts::synthesize(&text, Voice::Kathleen).await;
    Turn {
        text,
        source,
        latency_ms,
        audio,
    }
}

async fn play_turn(state: &AppState, speaker: &str, turn: &Turn, announce_human: bool) {
    if announce_human {
        state
            .emit(DemoEvent::Human {
                leg: "technical".into(),
                text: turn.text.clone(),
            })
            .await;
    }

    let ms = turn.ms();
    state
        .emit(DemoEvent::Speech {
            leg: "technical".into(),
            speaker: speaker.into(),
            text: turn.text.clone(),
            url: turn.audio.as_ref().map(|audio| audio.url.clone()),
            ms,
            source: turn.source.clone(),
            latency_ms: turn.latency_ms,
        })
        .await;
}

async fn sleep_until(deadline: Instant) {
    let now = Instant::now();
    if deadline > now {
        sleep(deadline - now).await;
    }
}

fn caller_agrees(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "yes",
        "works",
        "agree",
        "okay",
        "sure",
        "go ahead",
        "please raise",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn is_care_confirmation(text: &str) -> bool {
    let lower = text.to_lowercase();
    (lower.contains("yes")
        || lower.contains("you're through")
        || lower.contains("you are through")
        || lower.contains("this is the"))
        && lower.contains("broadband technical")
}

fn is_visit_offer(text: &str) -> bool {
    let lower = text.to_lowercase();
    (lower.contains("visit") || lower.contains("engineer"))
        && (lower.contains("tomorrow") || lower.contains("10 and 12") || lower.contains("10 to 12"))
}

fn care_outcome(text: &str) -> Option<OutcomeView> {
    let now = Local::now().date_naive();
    let outcome = extract_outcome(text, now);
    let complaint_id = outcome.complaint_id?;
    let date = outcome.promised_at?;
    let promised = format!("{}, 6 pm", date_label(date));
    let follow_up = date
        .checked_add_days(Days::new(1))
        .map(|date| format!("{}, 11 am", date_label(date)))
        .unwrap_or_else(|| FOLLOW_UP.to_string());

    Some(OutcomeView {
        complaint_id,
        promised,
        follow_up,
    })
}

fn guard_reply(
    text: &str,
    facts: &[(String, String)],
    care_last_text: &str,
    department_confirmed: bool,
) -> Result<(), String> {
    if !shape_ok(text) {
        return Err("reply is longer than two sentences or 400 characters".into());
    }

    let mut fact_map = BTreeMap::new();
    for (key, value) in facts {
        fact_map.insert(Field::Other(key.clone()), value.clone());
    }
    fact_map.insert(
        Field::Other("registered_mobile_digits".into()),
        REGISTERED_MOBILE.replace(' ', ""),
    );

    match guard(
        None,
        Action::Say {
            text: text.to_string(),
        },
        &fact_map,
    ) {
        Guarded::Allow(_) => {}
        Guarded::Reject(reason) => return Err(reason.to_string()),
    }

    let lower = text.to_lowercase();
    for phrase in [
        "i will make sure",
        "we will make sure",
        "i'll make sure",
        "we'll make sure",
        "i will transfer",
        "i'll transfer",
        "i will raise the complaint",
        "i'll raise the complaint",
        "i will issue a credit",
        "i'll issue a credit",
        "i will process a refund",
        "i'll process a refund",
        "i can refund",
    ] {
        if lower.contains(phrase) {
            return Err(format!("carrier action or promise: {phrase}"));
        }
    }

    for phrase in [
        "this is broadband technical",
        "this is the broadband technical team",
        "i am priya",
        "i'm priya",
        "i am from broadband technical",
        "i'm from broadband technical",
        "i am the broadband technical team",
        "i'm the broadband technical team",
    ] {
        let asking_confirmation = lower.contains("confirm") || text.trim_end().ends_with('?');
        if lower.contains(phrase) && !asking_confirmation {
            return Err(format!(
                "assistant claimed to be the human or the team: {phrase}"
            ));
        }
    }

    if department_confirmed && lower.contains("broadband technical team") && text.contains('?') {
        return Err("department question after Priya confirmed it".into());
    }

    if let Some(token) = complaint_token(text) {
        if !care_last_text
            .to_lowercase()
            .contains(&token.to_lowercase())
        {
            return Err(format!("complaint id before Priya gave one: {token}"));
        }
    }

    if lower.contains("complaint") {
        if let Some(run) = text
            .split(|ch: char| !ch.is_ascii_digit())
            .find(|run| run.len() >= 3)
        {
            if !care_last_text.contains(run) {
                return Err(format!("complaint number before Priya gave one: {run}"));
            }
        }
    }

    Ok(())
}

fn care_fallback(stage: CareStage) -> String {
    match stage {
        CareStage::Opening => {
            "Hello, this is Priya from Airtel broadband technical support. How can I help?"
        }
        CareStage::Confirm => {
            "Yes, this is the broadband technical team. Can I have your registered mobile number, please?"
        }
        CareStage::Mobile => "Thank you. What is the exact issue?",
        CareStage::Issue => "Have you tried restarting the router?",
        CareStage::Restart => "The engineer can visit tomorrow between 10 and 12. Does that work?",
        CareStage::Offer | CareStage::Complaint => {
            "The complaint id is AIRTEL-4821. The engineer will visit on 29 November."
        }
    }
    .to_string()
}

fn care_guard(
    text: &str,
    caller_text: &str,
    visit_agreed: bool,
    stage: CareStage,
) -> Result<(), String> {
    if !shape_ok(text) {
        return Err("reply is longer than two sentences or 400 characters".into());
    }

    let lower = text.to_lowercase();
    if lower.contains("otp")
        || lower.contains("one time password")
        || lower.contains("one-time password")
    {
        return Err("OTP request".into());
    }
    if lower.contains("refund") {
        return Err("refund promise".into());
    }
    for phrase in [
        "you are human",
        "you're human",
        "you are a person",
        "you're a person",
    ] {
        if lower.contains(phrase) {
            return Err(format!("claimed the caller is human: {phrase}"));
        }
    }

    if let Some(token) = complaint_token(text) {
        if !token.eq_ignore_ascii_case(COMPLAINT_ID) {
            return Err(format!("invented complaint id: {token}"));
        }
        if !visit_agreed {
            return Err("complaint id before the visit was agreed".into());
        }
    }

    if (lower.contains("29 november")
        || lower.contains("29 nov")
        || lower.contains("29th november"))
        && !visit_agreed
    {
        return Err("visit date before the visit was agreed".into());
    }

    match stage {
        CareStage::Opening => {
            if !caller_text.trim().is_empty() {
                return Err("opening stage cannot follow a caller turn".into());
            }
            if !(lower.contains("priya") || lower.contains("airtel"))
                || !text.contains('?')
                || lower.contains("mobile")
                || lower.contains("issue")
                || lower.contains("restart")
                || lower.contains("visit")
            {
                return Err("opening must greet, name Priya or Airtel, and ask how to help".into());
            }
        }
        CareStage::Confirm => {
            if !lower.contains("broadband technical") || !lower.contains("mobile") {
                return Err("confirmation must confirm the team and ask for the mobile".into());
            }
        }
        CareStage::Mobile => {
            if !lower.contains("issue") {
                return Err("mobile acknowledgement must ask for the exact issue".into());
            }
        }
        CareStage::Issue => {
            if !lower.contains("restart") {
                return Err("issue acknowledgement must ask about the restart".into());
            }
        }
        CareStage::Restart => {
            if !(lower.contains("visit") || lower.contains("engineer"))
                || !(lower.contains("tomorrow")
                    || lower.contains("10 and 12")
                    || lower.contains("10 to 12"))
            {
                return Err("restart answer must lead to the visit offer".into());
            }
        }
        CareStage::Offer | CareStage::Complaint => {
            if !lower.contains("complaint") && !lower.contains("29 november") {
                return Err("visit agreement must produce the complaint id and date".into());
            }
        }
    }

    Ok(())
}

fn shape_ok(text: &str) -> bool {
    text.chars().count() <= 400
        && text
            .chars()
            .filter(|ch| matches!(ch, '.' | '?' | '!'))
            .count()
            <= 2
}

fn complaint_token(text: &str) -> Option<String> {
    text.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '/'))
        .find(|token| {
            let digits = token.chars().filter(|ch| ch.is_ascii_digit()).count();
            let letters = token.chars().any(|ch| ch.is_ascii_alphabetic());
            letters && digits >= 3
        })
        .map(str::to_string)
}

fn date_label(date: NaiveDate) -> String {
    date.format("%-d %b").to_string()
}

struct Picked {
    digit: char,
    confidence: f32,
    assessment: String,
    plan: Vec<String>,
    source: String,
    latency_ms: u32,
}

struct Choice {
    digit: char,
    assessment: String,
    plan: Vec<String>,
    confidence: f32,
    source: String,
    latency_ms: u32,
}

async fn navigate(state: &AppState, prompt: &str, expected: char, history: &[&str]) {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: "Checking the fast path, then the strategist if the menu is ambiguous.".into(),
        })
        .await;

    let choice = choose(state.model().as_ref(), GOAL, prompt, expected, history).await;
    let source = match choice.source.as_str() {
        "fast path" => "fast path".to_string(),
        "fallback" => "fallback".to_string(),
        _ => state.model().name().to_string(),
    };

    state
        .emit(DemoEvent::Decision {
            leg: "technical".into(),
            action: format!("press {}", choice.digit),
            digit: Some(choice.digit.to_string()),
            assessment: choice.assessment,
            plan: choice.plan,
            confidence: choice.confidence,
            source,
            latency_ms: choice.latency_ms,
        })
        .await;
}

async fn choose(
    client: &dyn ModelClient,
    goal: &str,
    prompt: &str,
    expected: char,
    history: &[&str],
) -> Choice {
    let menu = parse_spoken_menu(prompt);
    let started = Instant::now();

    if let Some(Decision::Press {
        digit,
        confidence,
        reason,
    }) = fast_path(goal, &menu, &BTreeSet::new())
    {
        return settle(
            &menu,
            Picked {
                digit,
                confidence,
                assessment: reason,
                plan: vec![format!("press {digit}")],
                source: "fast path".into(),
                latency_ms: started.elapsed().as_millis() as u32,
            },
            expected,
        );
    }

    let request = DecisionRequest {
        company: COMPANY.into(),
        goal: goal.into(),
        menu_text: prompt.into(),
        options: menu
            .items
            .iter()
            .map(|item| (item.digit, item.label.clone()))
            .collect(),
        history: history.iter().map(|line| line.to_string()).collect(),
    };

    match client.decide(&request).await {
        Ok(decision) => settle(
            &menu,
            Picked {
                digit: decision.digit.unwrap_or(expected),
                confidence: decision.confidence,
                assessment: decision.assessment,
                plan: decision.plan,
                source: decision.source,
                latency_ms: decision.latency_ms,
            },
            expected,
        ),
        Err(error) => Choice {
            digit: expected,
            assessment: format!("Model unavailable: {error}. The route kept {expected}."),
            plan: vec![format!("press {expected}")],
            confidence: 0.5,
            source: "fallback".into(),
            latency_ms: started.elapsed().as_millis() as u32,
        },
    }
}

fn settle(menu: &Menu, picked: Picked, expected: char) -> Choice {
    let guarded = guard_decision(
        Some(menu),
        Decision::Press {
            digit: picked.digit,
            confidence: picked.confidence,
            reason: picked.assessment.clone(),
        },
        false,
    );

    match guarded {
        Decision::Press { digit, .. } if digit == expected => Choice {
            digit,
            assessment: picked.assessment,
            plan: picked.plan,
            confidence: picked.confidence,
            source: picked.source,
            latency_ms: picked.latency_ms,
        },
        Decision::Press { digit, .. } => Choice {
            digit: expected,
            assessment: format!(
                "{} The route kept {expected}: {digit} does not reach the target branch.",
                picked.assessment
            ),
            plan: picked.plan,
            confidence: picked.confidence,
            source: picked.source,
            latency_ms: picked.latency_ms,
        },
        _ => Choice {
            digit: expected,
            assessment: format!(
                "{} The guard rejected {}; the route kept {expected}.",
                picked.assessment, picked.digit
            ),
            plan: picked.plan,
            confidence: picked.confidence,
            source: picked.source,
            latency_ms: picked.latency_ms,
        },
    }
}

fn parse_spoken_menu(prompt: &str) -> Menu {
    // The core parser ends a label at a comma. Spoken menu lines have no punctuation.
    parse_menu(&prompt.replace(',', " "))
}

async fn pause(millis: u64) {
    sleep(Duration::from_millis(millis)).await;
}

async fn clip_gap(clip: &Clip) {
    sleep(Duration::from_millis(clip.ms) + GAP).await;
}

async fn open(state: &AppState, leg: &str, department: &str, channel: &str, expected_wait_s: u32) {
    state
        .emit(DemoEvent::LegOpened {
            leg: leg.into(),
            department: department.into(),
            channel: channel.into(),
            expected_wait_s,
        })
        .await;
}

async fn prompt(state: &AppState, leg: &str, text: &str, options: &[(char, &str)]) {
    emit_prompt(state, leg, text, options, None).await;
}

async fn audio_prompt(state: &AppState, leg: &str, clip: &Clip, options: &[(char, &str)]) {
    emit_prompt(
        state,
        leg,
        &clip.text,
        options,
        Some(AudioView {
            url: format!("/audio/{}", clip.file),
            ms: clip.ms,
        }),
    )
    .await;
    clip_gap(clip).await;
}

async fn emit_prompt(
    state: &AppState,
    leg: &str,
    text: &str,
    options: &[(char, &str)],
    audio: Option<AudioView>,
) {
    let parsed = parse_spoken_menu(text);
    let option_views = if parsed.is_empty() {
        options
            .iter()
            .map(|(digit, label)| OptionView::new(*digit, label))
            .collect()
    } else {
        parsed
            .items
            .iter()
            .map(|item| OptionView::new(item.digit, &item.label))
            .collect()
    };

    state
        .emit(DemoEvent::Prompt {
            leg: leg.into(),
            text: text.into(),
            options: option_views,
            audio,
        })
        .await;
}

async fn play_clip(state: &AppState, leg: &str, clip: &Clip) -> u64 {
    state
        .emit(DemoEvent::Speech {
            leg: leg.into(),
            speaker: clip.speaker.clone(),
            text: clip.text.clone(),
            url: Some(format!("/audio/{}", clip.file)),
            ms: clip.ms,
            source: "recorded".into(),
            latency_ms: 0,
        })
        .await;
    clip.ms
}

async fn speech(state: &AppState, leg: &str, clip: &Clip) {
    let ms = play_clip(state, leg, clip).await;
    sleep(Duration::from_millis(ms) + GAP).await;
}

async fn scripted_decision(state: &AppState, leg: &str, digit: &str, label: &str) {
    state
        .emit(DemoEvent::Thinking {
            leg: leg.into(),
            note: "Scripted for the showcase. The technical leg runs the real engine.".into(),
        })
        .await;

    state
        .emit(DemoEvent::Decision {
            leg: leg.into(),
            action: format!("press {digit}"),
            digit: Some(digit.into()),
            assessment: format!(
                "Scripted decision for the losing leg: press {} for {}.",
                digit, label
            ),
            plan: vec![format!("press {digit} for {label}")],
            confidence: 0.91,
            source: "scripted".into(),
            latency_ms: 3,
        })
        .await;
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::model::{care_prompt, conversation_prompt, ScriptedModel};

    fn audio_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio")
    }

    #[test]
    fn request_text_is_flat_and_bounded() {
        assert_eq!(
            clean_request("  my <broadband>\n is down  "),
            "my broadband is down"
        );
        assert!(clean_request("   ").contains("Airtel broadband"));

        let long = clean_request(&"x".repeat(400));
        assert_eq!(long.chars().count(), 280);
    }

    #[test]
    fn the_opening_move_asks_for_a_short_first_person_opener() {
        let opening = CareStage::Opening.caller_move();

        assert_eq!(opening, CareStage::Confirm.caller_move());
        assert!(opening.contains("first person"));
        assert!(opening.contains("I'm calling on behalf of a customer"));
        assert!(opening.contains("Two short sentences"));
        assert!(opening.contains("confirm"));
        assert!(opening.contains("broadband technical team"));
        assert!(opening.contains("Do not mention the line test"));
        assert!(!opening.contains("naming the outage and the line test"));
    }

    #[test]
    fn the_issue_fact_and_move_leave_the_duration_to_the_request() {
        let issue = facts()
            .into_iter()
            .find(|(key, _)| key == "issue")
            .map(|(_, value)| value)
            .expect("issue fact");
        assert_eq!(issue, "Airtel broadband has been down for three days");

        let issue_move = CareStage::Issue.caller_move();
        assert!(issue_move.contains("request's own duration words"));
        assert!(!issue_move.contains("Tuesday"));
    }

    #[test]
    fn the_care_stages_walk_the_agreed_sequence() {
        let stages = [
            CareStage::Opening,
            CareStage::Confirm,
            CareStage::Mobile,
            CareStage::Issue,
            CareStage::Restart,
            CareStage::Offer,
            CareStage::Complaint,
        ];

        let mut stage = CareStage::Opening;
        for expected in &stages[1..] {
            stage = stage.next();
            assert_eq!(stage, *expected);
        }
        assert_eq!(CareStage::Complaint.next(), CareStage::Complaint);

        assert!(CareStage::Offer.caller_move().contains("line test"));
        assert!(CareStage::Offer.caller_move().contains("credit note"));
        assert!(CareStage::Offer.caller_move().contains("complaint id"));
        assert!(CareStage::Mobile.priya_move().contains("exact issue"));
        assert!(CareStage::Issue.priya_move().contains("restart"));
        assert!(CareStage::Restart.priya_move().contains("visit"));
        assert!(CareStage::Offer.priya_move().contains(COMPLAINT_ID));
    }

    #[test]
    fn every_recorded_clip_has_a_file_and_a_positive_duration() {
        let clips = Clips::load();

        assert_eq!(clips.by_id.len(), FIXED_CLIP_IDS.len());

        for clip in clips.by_id.values() {
            let path = audio_dir().join(&clip.file);
            assert!(path.is_file(), "missing clip file {}", path.display());
            assert!(clip.ms > 0, "clip {} has no duration", clip.id);
        }
    }

    #[test]
    fn the_fixed_clips_are_the_ivr_hold_and_disclosure() {
        let clips = Clips::load();
        let mut ids: Vec<&str> = clips.by_id.keys().map(String::as_str).collect();
        ids.sort_unstable();

        assert_eq!(
            ids,
            vec!["agent-disclosure", "hold", "ivr-root", "ivr-technical"]
        );
        assert!(!clips.by_id.contains_key("human-greeting"));
        assert!(!clips.by_id.contains_key("human-phone"));
    }

    #[test]
    fn the_scripted_two_agent_loop_reaches_the_outcome() {
        let mut priya = canned_care_reply("");
        let mut lines = vec![("Priya", priya.clone())];
        let mut asked_confirmation = false;
        let mut visit_offered = false;
        let mut visit_agreed = false;
        let mut priya_turns = 1;
        let mut outcome = None;

        while priya_turns < MAX_CARE_TURNS {
            let caller = canned_reply(&priya);
            lines.push(("Assistant", caller.clone()));

            let caller_lower = caller.to_lowercase();
            if !asked_confirmation
                && (caller_lower.contains("confirm")
                    || caller_lower.contains("broadband technical team"))
            {
                asked_confirmation = true;
            }
            if visit_offered && caller_agrees(&caller) {
                visit_agreed = true;
            }

            let care = canned_care_reply(&caller);
            lines.push(("Priya", care.clone()));
            priya_turns += 1;

            if care.contains(COMPLAINT_ID) {
                assert!(
                    visit_agreed,
                    "complaint id was given before the visit agreement"
                );
            }
            if is_visit_offer(&care) {
                visit_offered = true;
            }
            if let Some(result) = care_outcome(&care) {
                outcome = Some(result);
                break;
            }
            priya = care;
        }

        let speakers: Vec<&str> = lines.iter().map(|(speaker, _)| *speaker).collect();
        assert_eq!(speakers[0], "Priya");
        for pair in speakers.windows(2) {
            assert_ne!(pair[0], pair[1], "both agents must alternate");
        }

        let agreement = lines
            .iter()
            .position(|(_, text)| text.contains("Yes, tomorrow between 10 and 12 works"))
            .expect("agreement line");
        let complaint = lines
            .iter()
            .position(|(_, text)| text.contains(COMPLAINT_ID))
            .expect("complaint line");
        assert!(complaint > agreement);

        let outcome = outcome.expect("outcome");
        assert_eq!(outcome.complaint_id, "AIRTEL-4821");
        assert_eq!(outcome.promised, "29 Nov, 6 pm");
        assert_eq!(outcome.follow_up, "30 Nov, 11 am");
    }

    #[test]
    fn model_prompts_see_only_the_last_two_lines() {
        let caller_prompt = conversation_prompt(&ConversationRequest {
            company: COMPANY.into(),
            goal: GOAL.into(),
            facts: facts(),
            human_text: "Have you tried restarting the router?".into(),
            assistant_previous: "The Airtel broadband has been down for three days.".into(),
            next_move: "Say you restarted the router twice and the red light stays on.",
        });
        assert!(caller_prompt.contains("Have you tried restarting the router?"));
        assert!(caller_prompt.contains("The Airtel broadband has been down for three days."));
        assert!(!caller_prompt.contains("What is the exact issue?"));
        assert!(!caller_prompt.contains("AIRTEL-4821"));

        let care_prompt = care_prompt(&CareRequest {
            caller_text: "Yes, I restarted it twice.".into(),
            priya_previous: "Have you tried restarting the router?".into(),
            next_move:
                "Offer an engineer visit tomorrow between 10 and 12 and ask whether that works.",
        });
        assert!(care_prompt.contains("Yes, I restarted it twice."));
        assert!(care_prompt.contains("Have you tried restarting the router?"));
        assert!(!care_prompt.contains("What is the exact issue?"));
        assert!(!care_prompt.contains("98123 45678"));
    }

    #[test]
    fn the_care_guard_rejects_an_early_complaint_id_and_an_otp_request() {
        assert!(care_guard(
            "The complaint id is AIRTEL-4821.",
            "What is the exact issue?",
            false,
            CareStage::Offer
        )
        .is_err());
        assert!(care_guard(
            "Can you give me the OTP?",
            "The mobile is 98123 45678.",
            false,
            CareStage::Mobile
        )
        .is_err());
        assert!(care_guard(
            "The complaint id is AIRTEL-4821. The engineer will visit on 29 November.",
            "Yes, that works. Please raise the complaint.",
            true,
            CareStage::Offer
        )
        .is_ok());
    }

    #[test]
    fn the_caller_guard_rejects_an_invented_number_and_a_carrier_action() {
        let facts = facts();

        assert!(guard_reply(
            "The reference is 9988776655.",
            &facts,
            "What is the exact issue?",
            false
        )
        .is_err());
        assert!(guard_reply(
            "I will raise the complaint for you.",
            &facts,
            "What is the exact issue?",
            false
        )
        .is_err());
        assert!(guard_reply(
            "The registered mobile number is 98123 45678.",
            &facts,
            "Can I have your registered mobile number?",
            false
        )
        .is_ok());
    }

    #[tokio::test]
    async fn the_recorded_root_menu_presses_existing_services() {
        let clips = Clips::load();

        let choice = choose(&ScriptedModel, GOAL, &clips.get("ivr-root").text, '2', &[]).await;

        assert_eq!(choice.digit, '2');
        assert_eq!(choice.source, "scripted");
        assert!(choice.assessment.contains("existing services"));
    }

    #[tokio::test]
    async fn the_recorded_technical_menu_takes_the_fast_path_to_support() {
        let clips = Clips::load();

        let choice = choose(
            &ScriptedModel,
            GOAL,
            &clips.get("ivr-technical").text,
            '2',
            &[],
        )
        .await;

        assert_eq!(choice.digit, '2');
        assert_eq!(choice.source, "fast path");
        assert_eq!(choice.confidence, 1.0);
        assert_eq!(choice.assessment, "fast path: technical support");
    }
}
