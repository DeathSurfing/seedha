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
    model::{canned_reply, ConversationRequest, DecisionRequest, ModelClient},
    state::AppState,
    tts,
};

const COMPANY: &str = "Airtel";
const GOAL: &str =
    "reach broadband technical support and get a line test and a credit note for a three-day outage";
const REGISTERED_MOBILE: &str = "98123 45678";
const COMPLAINT_ID: &str = "AIRTEL-4821";
const PROMISED: &str = "29 Nov, 6 pm";
const FOLLOW_UP: &str = "30 Nov, 11 am";
const GAP: Duration = Duration::from_millis(350);
const CLIPS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/audio/clips.json"
));

const FACTS: &[(&str, &str)] = &[
    ("registered mobile", REGISTERED_MOBILE),
    (
        "issue",
        "Airtel broadband has been down for three days, no internet since Tuesday",
    ),
    ("symptom", "the router shows a red light"),
    (
        "tried",
        "restarted the router twice, the red light stays on",
    ),
    ("ask", "a line test and a credit note for the three days"),
    ("call status", "speaking to Priya in broadband technical"),
    (
        "role",
        "AI assistant calling on the customer's behalf; not the customer; do not claim to be human",
    ),
];

const FIXED_CLIP_IDS: &[&str] = &[
    "agent-disclosure",
    "ivr-root",
    "ivr-technical",
    "hold",
    "human-greeting",
    "human-phone",
    "human-what-issue",
    "human-restart",
    "human-visit",
    "human-outcome",
    "human-close",
];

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

pub async fn run_demo(state: AppState) {
    let clips = Clips::load();
    for id in FIXED_CLIP_IDS {
        clips.get(id);
    }

    state
        .emit(DemoEvent::Started {
            company: COMPANY.into(),
            issue: "Broadband outage, 3 days".into(),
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

    // The fixed clips cover the disclosure, the IVR, and Priya's questions.
    // The assistant's turns are generated at runtime.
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
    speech(&state, "technical", clips.get("hold")).await;

    speech(&state, "technical", clips.get("human-greeting")).await;
    state
        .emit(DemoEvent::Human {
            leg: "technical".into(),
            text: clips.get("human-greeting").text.clone(),
        })
        .await;
    pause(300).await;
    reply(&state, &clips.get("human-greeting").text, None, &[], true).await;

    speech(&state, "technical", clips.get("human-phone")).await;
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
            brief: format!(
                "Broadband technical. Registered mobile {REGISTERED_MOBILE}. Airtel broadband down three days. Router red light after two restarts. Ask for a line test and a three-day credit."
            ),
        })
        .await;
    pause(300).await;
    reply(&state, &clips.get("human-phone").text, None, &[], false).await;

    speech(&state, "technical", clips.get("human-what-issue")).await;
    reply(
        &state,
        &clips.get("human-what-issue").text,
        None,
        &[],
        false,
    )
    .await;

    speech(&state, "technical", clips.get("human-restart")).await;
    reply(&state, &clips.get("human-restart").text, None, &[], false).await;

    speech(&state, "technical", clips.get("human-visit")).await;
    reply(&state, &clips.get("human-visit").text, None, &[], false).await;

    speech(&state, "technical", clips.get("human-outcome")).await;
    let now = Local::now().date_naive();
    let outcome = extract_outcome(&clips.get("human-outcome").text, now);
    let complaint_id = outcome
        .complaint_id
        .clone()
        .unwrap_or_else(|| COMPLAINT_ID.to_string());
    let promised = outcome
        .promised_at
        .map(|date| format!("{}, 6 pm", date_label(date)))
        .unwrap_or_else(|| PROMISED.to_string());
    let follow_up = outcome
        .promised_at
        .and_then(|date| date.checked_add_days(Days::new(1)))
        .map(|date| format!("{}, 11 am", date_label(date)))
        .unwrap_or_else(|| FOLLOW_UP.to_string());
    let visit = outcome
        .promised_at
        .map(date_label)
        .unwrap_or_else(|| "29 November".to_string());

    reply(
        &state,
        &clips.get("human-outcome").text,
        Some(&complaint_id),
        &[
            ("complaint id", complaint_id.as_str()),
            ("visit", visit.as_str()),
        ],
        false,
    )
    .await;

    state
        .emit(DemoEvent::Outcome {
            complaint_id,
            promised,
            follow_up,
            user_wait_s: 0,
            transfers: 0,
        })
        .await;

    speech(&state, "technical", clips.get("human-close")).await;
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

async fn reply(
    state: &AppState,
    human_text: &str,
    known_complaint: Option<&str>,
    extra_facts: &[(&str, &str)],
    first_reply: bool,
) {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: format!("Generating the assistant reply to: {human_text}"),
        })
        .await;

    let mut request_facts = facts();
    for (key, value) in extra_facts {
        request_facts.push(((*key).to_string(), (*value).to_string()));
    }

    let request = ConversationRequest {
        company: COMPANY.into(),
        goal: GOAL.into(),
        facts: request_facts.clone(),
        human_text: human_text.into(),
    };

    let (text, source, latency_ms) = match state.model().converse(&request).await {
        Ok(reply) => (reply.text, reply.source, reply.latency_ms),
        Err(error) => {
            tracing::warn!(%error, "conversation model failed, using the scripted fallback");
            (canned_reply(human_text), "scripted".into(), 0)
        }
    };

    let (text, source) = match guard_reply(&text, &request_facts, known_complaint, first_reply) {
        Ok(()) => (text, source),
        Err(reason) => {
            tracing::warn!(%reason, %text, "guard rejected the generated reply");
            (canned_reply(human_text), "guard".into())
        }
    };

    let (url, ms) = match tts::synthesize(&text).await {
        Some(audio) => (Some(audio.url), audio.ms),
        None => (None, tts::estimate_ms(&text)),
    };

    state
        .emit(DemoEvent::Speech {
            leg: "technical".into(),
            speaker: "agent".into(),
            text,
            url,
            ms,
            source,
            latency_ms,
        })
        .await;

    sleep(Duration::from_millis(ms) + GAP).await;
}

fn guard_reply(
    text: &str,
    facts: &[(String, String)],
    known_complaint: Option<&str>,
    first_reply: bool,
) -> Result<(), String> {
    let mut fact_map = BTreeMap::new();
    for (key, value) in facts {
        fact_map.insert(Field::Other(key.clone()), value.clone());
    }
    fact_map.insert(
        Field::Other("registered_mobile_digits".into()),
        REGISTERED_MOBILE.replace(' ', ""),
    );
    if let Some(id) = known_complaint {
        fact_map.insert(Field::Other("complaint_id".into()), id.to_string());
    }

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
    ] {
        if lower.contains(phrase) {
            return Err(format!("promise phrase: {phrase}"));
        }
    }

    for phrase in [
        "this is broadband technical",
        "i am priya",
        "i'm priya",
        "i am from broadband technical",
        "i'm from broadband technical",
    ] {
        if lower.contains(phrase) {
            return Err(format!(
                "assistant claimed to be the human or the team: {phrase}"
            ));
        }
    }

    if !first_reply && lower.contains("broadband technical team") && text.contains('?') {
        return Err("department question after Priya confirmed it".into());
    }

    if let Some(token) = complaint_token(text) {
        match known_complaint {
            Some(id) if token.eq_ignore_ascii_case(id) => {}
            Some(_) => return Err(format!("invented complaint id: {token}")),
            None => return Err(format!("complaint id before the human gave one: {token}")),
        }
    }

    if known_complaint.is_none() && lower.contains("complaint") {
        if let Some(run) = text
            .split(|ch: char| !ch.is_ascii_digit())
            .find(|run| run.len() >= 3)
        {
            return Err(format!("complaint number before the human gave one: {run}"));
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

async fn speech(state: &AppState, leg: &str, clip: &Clip) {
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
    clip_gap(clip).await;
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
    fn the_clip_book_is_the_fixed_set_without_assistant_recordings() {
        let clips = Clips::load();

        for id in FIXED_CLIP_IDS {
            assert!(clips.by_id.contains_key(*id), "missing fixed clip {id}");
        }

        for removed in [
            "agent-verification",
            "human-verification",
            "agent-brief",
            "agent-close",
        ] {
            assert!(
                !clips.by_id.contains_key(removed),
                "removed assistant clip {removed} is still listed"
            );
        }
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

    #[test]
    fn the_guard_rejects_an_invented_long_number_and_a_promise() {
        let facts = facts();

        assert!(guard_reply("The reference is 9988776655.", &facts, None, false).is_err());
        assert!(guard_reply(
            "I promise the engineer will visit tomorrow.",
            &facts,
            None,
            false
        )
        .is_err());
        assert!(guard_reply("Your OTP is 482913.", &facts, None, false).is_err());
        assert!(guard_reply(
            "Yes, this is broadband technical. My mobile is 98123 45678.",
            &facts,
            None,
            false
        )
        .is_err());
        assert!(guard_reply(
            "Airtel broadband is down. Is this the broadband technical team?",
            &facts,
            None,
            false
        )
        .is_err());
        assert!(guard_reply(
            "I am calling about an outage. Is this the broadband technical team?",
            &facts,
            None,
            true
        )
        .is_ok());
    }

    #[test]
    fn the_guard_allows_the_registered_mobile_and_a_known_complaint_id() {
        let facts = facts();

        assert!(guard_reply(
            "The registered mobile number is 98123 45678.",
            &facts,
            None,
            false
        )
        .is_ok());
        assert!(guard_reply("The complaint id is AIRTEL-4821.", &facts, None, false).is_err());
        assert!(guard_reply(
            "The complaint id is AIRTEL-4821.",
            &facts,
            Some("AIRTEL-4821"),
            false
        )
        .is_ok());
    }
}
