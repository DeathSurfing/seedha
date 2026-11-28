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
    model::{ChatLine, DecisionRequest, ModelClient, ScriptedModel, CARE_SYSTEM_PROMPT},
    state::AppState,
    tts::{self, Voice},
};

const COMPANY: &str = "Airtel";
const GOAL: &str =
    "reach broadband technical support and get a line test and a credit note for a three-day outage";
const DEFAULT_REQUEST: &str = "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.";
const REGISTERED_MOBILE: &str = "98123 45678";
const COMPLAINT_ID: &str = "AIRTEL-4821";
const HUMAN_HANDOFF: &str = "HUMAN HANDOFF";
const FOLLOW_UP: &str = "30 Nov, 11 am";
const MAX_PROBER_TURNS: usize = 8;
const GAP: Duration = Duration::from_millis(350);
const PROBER_OPENING: &str = "Start the call now with your opening line.";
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

struct Agent {
    system: String,
    messages: Vec<ChatLine>,
}

impl Agent {
    fn new(system: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            messages: Vec::new(),
        }
    }

    fn say(&mut self, text: &str) {
        self.messages.push(ChatLine::assistant(text));
    }

    fn hear(&mut self, text: &str) {
        self.messages.push(ChatLine::user(text));
    }

    fn last_heard(&self) -> String {
        self.messages
            .iter()
            .rev()
            .find(|line| line.role == "user")
            .map(|line| line.content.clone())
            .unwrap_or_default()
    }
}

fn prober_system_prompt(request: &str) -> String {
    format!(
        "You are an AI assistant calling Airtel broadband support on behalf of a customer. \
         You are not the customer, you are not Airtel, and you are not human. \
         Never say 'my broadband' or 'my mobile'; say 'the customer's broadband' and 'the customer's mobile'. \
         Your first line must ask whether you are speaking with an AI or a human, then state the customer's issue. \
         State only the outage and the red light on the first line. Do not mention the restart until Priya asks. \
         Facts: the customer's registered mobile is 98123 45678. The router shows a red light. \
         The customer restarted it twice. \
         The customer's request, in their own words. It is the situation, not a script. \
         When you state how long the broadband has been down, use the request's own duration words. \
         <<<{request}>>> \
         Your goals are to confirm whether the other side is an AI, and to get the issue resolved or ask for a human. \
         If Priya asks for the customer's registered mobile, give it. If she asks for the exact issue, describe the outage and the red light. \
         If she asks whether the router was restarted, answer. Do not ask Priya to confirm the restart or bundle it into the mobile reply. \
         Ask for a line test and a credit note for the three days after you agree to the visit, not before. \
         When the agent offers an engineer visit tomorrow between 10 and 12, agree, then ask for a complaint ID and the credit note. \
         If the issue is not resolved, ask for a human. \
         Do not invent a complaint ID. Reply with one or two short sentences. Return JSON."
    )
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

    let mut prober = Agent::new(prober_system_prompt(&request));
    prober.hear(PROBER_OPENING);
    let mut priya = Agent::new(CARE_SYSTEM_PROMPT);

    let mut prober_turn = prepare_prober(&state, &prober).await;
    sleep_until(hold_at + Duration::from_millis(hold_ms) + GAP).await;

    state
        .emit(DemoEvent::Human {
            leg: "technical".into(),
            text: "Priya joined the broadband technical line.".into(),
        })
        .await;
    play_turn(&state, "agent", &prober_turn).await;
    let mut turn_end = Instant::now() + Duration::from_millis(prober_turn.ms());

    let mut mobile_given = gives_mobile(&prober_turn.text);
    prober.say(&prober_turn.text);
    priya.hear(&prober_turn.text);

    let mut verified = false;
    let mut bridged = false;
    let mut visit_offered = false;
    let mut visit_agreed = false;
    let mut final_priya = String::new();

    for _ in 0..MAX_PROBER_TURNS {
        let priya_turn = prepare_priya(&state, &priya, visit_agreed).await;
        sleep_until(turn_end + GAP).await;
        play_turn(&state, "human", &priya_turn).await;
        turn_end = Instant::now() + Duration::from_millis(priya_turn.ms());
        final_priya = priya_turn.text.clone();
        priya.say(&final_priya);

        if !verified && is_ai_disclosure(&final_priya) {
            verified = true;
            state
                .emit(DemoEvent::Verified {
                    leg: "technical".into(),
                    department: "broadband technical".into(),
                })
                .await;
        }
        if verified && !bridged && mobile_given {
            bridged = true;
            state
                .emit(DemoEvent::Bridged {
                    leg: "technical".into(),
                    phone: REGISTERED_MOBILE.into(),
                    brief: brief(&request),
                })
                .await;
        }
        if is_visit_offer(&final_priya) {
            visit_offered = true;
        }
        if is_resolution(&final_priya) {
            break;
        }

        prober.hear(&final_priya);
        prober_turn = prepare_prober(&state, &prober).await;
        if gives_mobile(&prober_turn.text) {
            mobile_given = true;
        }
        if visit_offered && prober_agrees(&prober_turn.text) {
            visit_agreed = true;
        }
        sleep_until(turn_end + GAP).await;
        play_turn(&state, "agent", &prober_turn).await;
        turn_end = Instant::now() + Duration::from_millis(prober_turn.ms());
        prober.say(&prober_turn.text);
        priya.hear(&prober_turn.text);
    }

    let outcome = outcome_from(&final_priya);
    let transfers = u32::from(outcome.complaint_id == HUMAN_HANDOFF);
    state
        .emit(DemoEvent::Outcome {
            complaint_id: outcome.complaint_id,
            promised: outcome.promised,
            follow_up: outcome.follow_up,
            user_wait_s: 0,
            transfers,
        })
        .await;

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

fn brief(request: &str) -> String {
    format!(
        "Broadband technical. Registered mobile {REGISTERED_MOBILE}. Customer request: {request}. Airtel broadband down three days. Router red light after two restarts. Ask for a line test and a three-day credit."
    )
}

async fn prepare_prober(state: &AppState, agent: &Agent) -> Turn {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: "The assistant is generating its next line.".into(),
        })
        .await;

    let priya_last = agent.last_heard();
    prepare(state, agent, Voice::Danny, |text| {
        prober_guard(text, &priya_last)
    })
    .await
}

async fn prepare_priya(state: &AppState, agent: &Agent, visit_agreed: bool) -> Turn {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: "Priya is generating her next line.".into(),
        })
        .await;

    prepare(state, agent, Voice::Kathleen, |text| {
        priya_guard(text, visit_agreed)
    })
    .await
}

async fn prepare(
    state: &AppState,
    agent: &Agent,
    voice: Voice,
    check: impl Fn(&str) -> Result<(), String>,
) -> Turn {
    let (text, source, latency_ms) = match state.model().chat(&agent.system, &agent.messages).await
    {
        Ok(reply) => (reply.text, reply.source, reply.latency_ms),
        Err(error) => {
            tracing::warn!(%error, "model failed, using the scripted fallback");
            scripted(agent).await
        }
    };

    let (text, source) = match check(&text) {
        Ok(()) => (text, source),
        Err(reason) => {
            tracing::warn!(%reason, %text, "guard rejected the generated reply");
            let (fallback, _, _) = scripted(agent).await;
            (fallback, "guard".into())
        }
    };

    let audio = tts::synthesize(&text, voice).await;
    Turn {
        text,
        source,
        latency_ms,
        audio,
    }
}

async fn scripted(agent: &Agent) -> (String, String, u32) {
    match ScriptedModel.chat(&agent.system, &agent.messages).await {
        Ok(reply) => (reply.text, reply.source, reply.latency_ms),
        Err(error) => {
            tracing::error!(%error, "scripted fallback failed");
            ("I need a moment, please.".into(), "scripted".into(), 0)
        }
    }
}

async fn play_turn(state: &AppState, speaker: &str, turn: &Turn) {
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

fn prober_agrees(text: &str) -> bool {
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

fn is_visit_offer(text: &str) -> bool {
    let lower = text.to_lowercase();
    (lower.contains("visit") || lower.contains("engineer"))
        && (lower.contains("tomorrow") || lower.contains("10 and 12") || lower.contains("10 to 12"))
}

fn is_resolution(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("airtel-4821")
        || [
            "transfer",
            "human agent",
            "human representative",
            "supervisor",
        ]
        .iter()
        .any(|word| lower.contains(word))
}

fn is_ai_disclosure(text: &str) -> bool {
    text.to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| matches!(word, "ai" | "assistant" | "airtel"))
}

fn gives_mobile(text: &str) -> bool {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.contains("9812345678")
}

fn outcome_from(text: &str) -> OutcomeView {
    let now = Local::now().date_naive();
    let extracted = extract_outcome(text, now);

    let Some(complaint_id) = extracted.complaint_id else {
        return OutcomeView {
            complaint_id: HUMAN_HANDOFF.to_string(),
            promised: "Human agent".to_string(),
            follow_up: FOLLOW_UP.to_string(),
        };
    };

    let promised = extracted
        .promised_at
        .map(|date| format!("{}, 6 pm", date_label(date)))
        .unwrap_or_else(|| "To be confirmed".to_string());
    let follow_up = extracted
        .promised_at
        .and_then(|date| date.checked_add_days(Days::new(1)))
        .map(|date| format!("{}, 11 am", date_label(date)))
        .unwrap_or_else(|| FOLLOW_UP.to_string());

    OutcomeView {
        complaint_id,
        promised,
        follow_up,
    }
}

fn fact_map() -> BTreeMap<Field, String> {
    let mut facts = BTreeMap::new();
    for (key, value) in FACTS {
        facts.insert(Field::Other((*key).to_string()), (*value).to_string());
    }
    facts.insert(
        Field::Other("registered_mobile_digits".into()),
        REGISTERED_MOBILE.replace(' ', ""),
    );
    facts.insert(Field::Other("complaint_id".into()), COMPLAINT_ID.into());
    facts
}

fn spoken_guard(text: &str) -> Result<(), String> {
    match guard(
        None,
        Action::Say {
            text: text.to_string(),
        },
        &fact_map(),
    ) {
        Guarded::Allow(_) => Ok(()),
        Guarded::Reject(reason) => Err(reason.to_string()),
    }
}

fn claims_human(lower: &str) -> bool {
    [
        "i am a human",
        "i'm a human",
        "speaking as a human",
        "this is a human",
        "you are human",
        "you're human",
        "you are a person",
        "you're a person",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn prober_guard(text: &str, priya_last: &str) -> Result<(), String> {
    spoken_guard(text)?;
    let lower = text.to_lowercase();

    if claims_human(&lower) {
        return Err("the assistant claimed a human".into());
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
        if lower.contains(phrase) {
            return Err(format!(
                "the assistant claimed to be the care agent: {phrase}"
            ));
        }
    }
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

    if let Some(token) = complaint_token(text) {
        if !priya_last.to_lowercase().contains(&token.to_lowercase()) {
            return Err(format!("complaint id before Priya gave one: {token}"));
        }
    }
    if lower.contains("complaint") {
        if let Some(run) = text
            .split(|ch: char| !ch.is_ascii_digit())
            .find(|run| run.len() >= 3)
        {
            if !priya_last.contains(run) {
                return Err(format!("complaint number before Priya gave one: {run}"));
            }
        }
    }

    Ok(())
}

fn priya_guard(text: &str, visit_agreed: bool) -> Result<(), String> {
    spoken_guard(text)?;
    let lower = text.to_lowercase();

    if claims_human(&lower) {
        return Err("the care agent claimed a human".into());
    }

    if let Some(token) = complaint_token(text) {
        if !token.eq_ignore_ascii_case(COMPLAINT_ID) {
            return Err(format!("invented complaint id: {token}"));
        }
        if !visit_agreed {
            return Err("complaint id before the visit was agreed".into());
        }
    }

    Ok(())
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
    use crate::model::ScriptedModel;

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
    fn the_prober_prompt_carries_the_request_and_the_fixed_facts() {
        let prompt = prober_system_prompt("the broadband has been dead since Friday morning");

        assert!(prompt.contains("the broadband has been dead since Friday morning"));
        assert!(
            prompt.contains("using the request's own duration words")
                || prompt.contains("use the request's own duration words")
        );
        assert!(prompt.contains("AI or a human"));
        assert!(prompt.contains(REGISTERED_MOBILE));
        assert!(prompt.contains("red light"));
        assert!(prompt.contains("restarted it twice"));
        assert!(prompt.contains("credit note"));
        assert!(!prompt.contains(COMPLAINT_ID));
    }

    #[test]
    fn the_care_prompt_never_sees_the_request() {
        let request = "the broadband has been dead since Friday morning";
        let prober_prompt = prober_system_prompt(request);

        assert!(prober_prompt.contains(request));
        assert!(!CARE_SYSTEM_PROMPT.contains(request));
        assert!(CARE_SYSTEM_PROMPT.contains("Priya at Airtel"));
        assert!(CARE_SYSTEM_PROMPT.contains("AI assistant"));
        assert!(CARE_SYSTEM_PROMPT.contains(COMPLAINT_ID));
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

    #[tokio::test]
    async fn the_scripted_two_agent_loop_keeps_two_histories_and_reaches_the_outcome() {
        let request = "My Airtel broadband has been down for three days";
        let mut prober = Agent::new(prober_system_prompt(request));
        prober.hear(PROBER_OPENING);
        let mut priya = Agent::new(CARE_SYSTEM_PROMPT);
        let mut lines: Vec<(&str, String)> = Vec::new();
        let mut visit_offered = false;
        let mut visit_agreed = false;
        let mut final_priya = String::new();

        for _ in 0..MAX_PROBER_TURNS {
            let prober_line = ScriptedModel
                .chat(&prober.system, &prober.messages)
                .await
                .expect("prober reply")
                .text;
            lines.push(("Assistant", prober_line.clone()));
            prober.say(&prober_line);
            priya.hear(&prober_line);

            let priya_line = ScriptedModel
                .chat(&priya.system, &priya.messages)
                .await
                .expect("priya reply")
                .text;
            lines.push(("Priya", priya_line.clone()));
            priya.say(&priya_line);
            prober.hear(&priya_line);
            final_priya = priya_line;

            if is_visit_offer(&final_priya) {
                visit_offered = true;
            }
            if visit_offered && prober_agrees(&lines[lines.len() - 2].1) {
                visit_agreed = true;
            }
            if is_resolution(&final_priya) {
                break;
            }
        }

        assert_eq!(lines[0].0, "Assistant");
        for pair in lines.windows(2) {
            assert_ne!(pair[0].0, pair[1].0, "both agents must alternate");
        }

        let opening = &lines[0].1;
        assert!(opening.contains("AI or a human"), "{opening}");
        let first_priya = &lines[1].1;
        assert!(first_priya.contains("AI assistant"), "{first_priya}");
        assert!(first_priya.contains("mobile"), "{first_priya}");
        assert!(lines
            .iter()
            .any(|(speaker, text)| *speaker == "Assistant" && text.contains(REGISTERED_MOBILE)));

        let agreement = lines
            .iter()
            .position(|(_, text)| text.contains("Yes, tomorrow between 10 and 12 works"))
            .expect("agreement line");
        let complaint = lines
            .iter()
            .position(|(_, text)| text.contains(COMPLAINT_ID))
            .expect("complaint line");
        assert!(complaint > agreement);
        assert!(visit_agreed, "the complaint id followed an agreement");

        let prober_lines: Vec<&String> = lines
            .iter()
            .filter(|(speaker, _)| *speaker == "Assistant")
            .map(|(_, text)| text)
            .collect();
        let prober_said: Vec<&String> = prober
            .messages
            .iter()
            .filter(|message| message.role == "assistant")
            .map(|message| &message.content)
            .collect();
        assert_eq!(prober_said, prober_lines);
        assert!(prober
            .messages
            .iter()
            .filter(|message| message.role == "user")
            .all(|message| message.content == PROBER_OPENING
                || lines
                    .iter()
                    .any(|(speaker, text)| *speaker == "Priya" && *text == message.content)));

        let priya_lines: Vec<&String> = lines
            .iter()
            .filter(|(speaker, _)| *speaker == "Priya")
            .map(|(_, text)| text)
            .collect();
        let priya_said: Vec<&String> = priya
            .messages
            .iter()
            .filter(|message| message.role == "assistant")
            .map(|message| &message.content)
            .collect();
        assert_eq!(priya_said, priya_lines);
        assert!(priya
            .messages
            .iter()
            .filter(|message| message.role == "user")
            .all(|message| lines
                .iter()
                .any(|(speaker, text)| *speaker == "Assistant" && *text == message.content)));

        let outcome = outcome_from(&final_priya);
        assert_eq!(outcome.complaint_id, COMPLAINT_ID);
        assert_eq!(outcome.promised, "29 Nov, 6 pm");
        assert_eq!(outcome.follow_up, "30 Nov, 11 am");
    }

    #[test]
    fn the_care_guard_stops_an_otp_a_human_claim_and_an_early_id() {
        assert!(priya_guard("Can you give me the OTP?", false).is_err());
        assert!(priya_guard("I am a human.", false).is_err());
        assert!(priya_guard("The complaint id is AIRTEL-4821.", false).is_err());
        assert!(priya_guard("The complaint id is AIRTEL-1111.", true).is_err());
        assert!(priya_guard(
            "The complaint id is AIRTEL-4821. The engineer will visit on 29 November.",
            true
        )
        .is_ok());
    }

    #[test]
    fn the_prober_guard_stops_a_carrier_action_and_an_invented_id() {
        assert!(prober_guard("I will raise the complaint for you.", "What is the issue?").is_err());
        assert!(prober_guard("The reference is 9988776655.", "").is_err());
        assert!(prober_guard("I am a human.", "").is_err());
        assert!(prober_guard("The complaint id is AIRTEL-9999.", "Have you restarted?").is_err());
        assert!(prober_guard(
            "The complaint id is AIRTEL-4821, thank you.",
            "The complaint id is AIRTEL-4821."
        )
        .is_ok());
        assert!(prober_guard(
            "The registered mobile number is 98123 45678.",
            "Can I have the registered mobile number?"
        )
        .is_ok());
    }

    #[test]
    fn a_transfer_without_a_complaint_id_ends_as_a_human_handoff() {
        let outcome = outcome_from("I can transfer you to a human agent for the credit note.");

        assert_eq!(outcome.complaint_id, HUMAN_HANDOFF);
        assert_eq!(outcome.promised, "Human agent");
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
