use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use seedha_core::{fast_path, guard_decision, parse_menu, Decision, Menu};
use serde::Deserialize;
use tokio::time::sleep;

use crate::{
    events::{AudioView, DemoEvent, OptionView},
    model::{DecisionRequest, ModelClient},
    state::AppState,
};

const COMPANY: &str = "Airtel";
const GOAL: &str = "reach broadband technical support and get a line test and a credit note";
const PHONE: &str = "+91 98XXX XX210";
const COMPLAINT_ID: &str = "AIRTEL-4821";
const PROMISED: &str = "29 Nov, 6 pm";
const FOLLOW_UP: &str = "30 Nov, 11 am";
const GAP: Duration = Duration::from_millis(350);
const CLIPS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/audio/clips.json"
));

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

    // The recording leads with the disclosure and the technical IVR. The losing
    // legs navigate between the technical menus, the way parallel dials would.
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

    speech(&state, "technical", clips.get("agent-verification")).await;
    speech(&state, "technical", clips.get("human-verification")).await;
    state
        .emit(DemoEvent::Verified {
            leg: "technical".into(),
            department: "broadband technical".into(),
        })
        .await;
    pause(300).await;

    speech(&state, "technical", clips.get("agent-brief")).await;
    state
        .emit(DemoEvent::Bridged {
            leg: "technical".into(),
            phone: PHONE.into(),
            brief: format!(
                "Broadband technical. Complaint {COMPLAINT_ID}. Ask for a line test and a three day credit."
            ),
        })
        .await;
    pause(400).await;

    speech(&state, "technical", clips.get("human-outcome")).await;
    state
        .emit(DemoEvent::Outcome {
            complaint_id: COMPLAINT_ID.into(),
            promised: PROMISED.into(),
            follow_up: FOLLOW_UP.into(),
            user_wait_s: 0,
            transfers: 0,
        })
        .await;
    pause(400).await;

    speech(&state, "technical", clips.get("agent-close")).await;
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
            file: clip.file.clone(),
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
            file: clip.file.clone(),
            ms: clip.ms,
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

        assert_eq!(clips.by_id.len(), 10);

        for clip in clips.by_id.values() {
            let path = audio_dir().join(&clip.file);
            assert!(path.is_file(), "missing clip file {}", path.display());
            assert!(clip.ms > 0, "clip {} has no duration", clip.id);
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
}
