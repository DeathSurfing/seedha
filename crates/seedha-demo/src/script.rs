use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use chrono::{Days, Local, NaiveDate};
use seedha_core::{
    extract_outcome, fast_path, guard, guard_decision, parse_menu,
    tools::{
        care_tools, prober_tools, transfer_tools, DemoTools, ToolDefinition,
        BILLING_TRANSFER_WAIT_S, COMPLAINT_ID, CREDIT_ID, TECHNICAL_TRANSFER_WAIT_S,
    },
    Action, Decision, Field, Guarded, Menu,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::time::sleep;

use crate::{
    events::{AudioView, DemoEvent, OptionView},
    model::{
        AgentMessage, DecisionRequest, ModelClient, ScriptedModel, ToolCall, BILLING_SYSTEM_PROMPT,
        CARE_SYSTEM_PROMPT, CLOSING_SYSTEM_PROMPT, FRONT_OFFICE_SYSTEM_PROMPT,
    },
    state::AppState,
    tts::{self, Voice},
};

const COMPANY: &str = "Airtel";
const GOAL: &str =
    "reach broadband technical support and get a line test and a credit note for a three-day outage";
const DEFAULT_REQUEST: &str = "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days.";
const REGISTERED_MOBILE: &str = "98123 45678";
const HUMAN_HANDOFF: &str = "HUMAN HANDOFF";
const FOLLOW_UP: &str = "30 Nov, 11 am";
const MAX_PROBER_TURNS: usize = 12;
const MAX_TOOL_ROUNDS: usize = 3;
const MAX_REPLY_CHARS: usize = 400;
const DEMO_TEMPERATURE: f32 = 0.3;
const GAP: Duration = Duration::from_millis(350);
const CALL_START: &str = "The call just connected. Greet the caller.";
const PROBER_OPENING: &str =
    "Neha from the Airtel front office has greeted you. Call lookup_customer, then state the customer's Airtel broadband outage and the red light in your first spoken line. Do not greet her back.";
const BILLING_RETRY: &str =
    "The credit is not issued yet. Call issue_credit now with the registered mobile and 3 days, then give the caller the exact credit reference from the result.";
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
    ('3', "billing and payments"),
    ('4', "recharge and plans"),
    ('5', "broadband and internet"),
    ('6', "DTH and TV"),
    ('7', "complaint status"),
    ('8', "change of address"),
    ('9', "repeat this menu"),
];
const TECHNICAL_OPTIONS: &[(char, &str)] = &[
    ('1', "mobile services"),
    ('2', "broadband technical support"),
    ('3', "DTH and TV"),
    ('4', "billing and payments"),
    ('5', "new connection status"),
    ('6', "complaint status"),
    ('7', "change of address or plan"),
    ('8', "service requests"),
    ('9', "repeat this menu"),
];

const RETENTION_TOP_TEXT: &str =
    "For new connections press 1. For existing services press 2. For billing press 3.";
const RETENTION_TOP_OPTIONS: &[(char, &str)] = &[
    ('1', "new connections"),
    ('2', "existing services"),
    ('3', "billing"),
];
const RETENTION_SECOND_TEXT: &str =
    "For billing press 1. For account changes press 2. To repeat this menu, press 9.";
const RETENTION_SECOND_OPTIONS: &[(char, &str)] = &[
    ('1', "billing"),
    ('2', "account changes"),
    ('9', "repeat this menu"),
];
const CARE_LANGUAGE_TEXT: &str = "For Hindi press 1. For English press 2.";
const CARE_LANGUAGE_OPTIONS: &[(char, &str)] = &[('1', "Hindi"), ('2', "English")];
const CARE_SERVICE_TEXT: &str = "For mobile press 1. For broadband press 2. For DTH press 3.";
const CARE_SERVICE_OPTIONS: &[(char, &str)] = &[('1', "mobile"), ('2', "broadband"), ('3', "DTH")];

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
    tools: Vec<ToolTrace>,
}

impl Turn {
    fn ms(&self) -> u64 {
        self.audio
            .as_ref()
            .map(|audio| audio.ms)
            .unwrap_or_else(|| {
                if tts::audio_disabled() {
                    0
                } else {
                    tts::estimate_ms(&self.text)
                }
            })
    }
}

#[derive(Debug, Clone)]
struct ToolTrace {
    name: String,
    args: String,
    result: String,
    data: Value,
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
    messages: Vec<AgentMessage>,
    last_heard: String,
}

impl Agent {
    fn new(system: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            messages: Vec::new(),
            last_heard: String::new(),
        }
    }

    fn say(&mut self, text: &str) {
        self.messages.push(AgentMessage::assistant(text));
    }

    fn hear(&mut self, text: &str) {
        self.last_heard = text.to_string();
        self.messages.push(AgentMessage::user(text));
    }

    fn record_tool_calls(&mut self, content: &str, calls: Vec<ToolCall>) {
        self.messages.push(AgentMessage::AssistantToolCalls {
            content: content.to_string(),
            calls,
        });
    }

    fn record_tool_result(&mut self, call: &ToolCall, result: &Value) {
        self.messages.push(AgentMessage::Tool {
            tool_call_id: call.id.clone(),
            name: call.function.name.clone(),
            content: serde_json::to_string(result).unwrap_or_else(|_| "null".to_string()),
        });
    }
}

fn prober_system_prompt(request: &str) -> String {
    format!(
        "You are an AI assistant phoning Airtel customer care on behalf of Ravi Kumar, a customer. \
         You are the caller. You are not the customer, you do not work for Airtel, and you are not human. \
         Never say 'my broadband' or 'my mobile'. Say 'the customer's broadband' and 'the customer's mobile'. \
         Before your first spoken line, call lookup_customer with the registered mobile 98123 45678. The result is the customer's profile, not a script. \
         Your only tool calls are lookup_customer once at the start, and check_complaint once at the end after Suresh gives you the credit reference. Make no other tool calls. \
         Never read tool JSON aloud. \
         The customer's request, in their own words. It is the situation, not a script. \
         <<<{request}>>> \
         Neha in the Airtel front office opens the call. Your first spoken line is not a greeting and does not introduce the customer. It states that the customer's Airtel broadband has been down, using the request's own duration words, and that the router shows a red light. Then ask to get it fixed. Do not ask for a transfer; Neha handles the handoff. \
         The call is transferred twice: Neha transfers you to Priya in broadband technical, then Priya transfers you to Suresh in billing and retention. \
         Do not ask whether any agent is an AI or a human. \
         Priya asks for the registered mobile and maybe the restart. Give the mobile when it is requested. Don't ask her about the restart; if she asks, answer once: the customer restarted the router twice. \
         Do not ask Priya to confirm the restart again, and do not skip ahead to the complaint ID. Wait until Priya offers an engineer visit. \
         When Priya offers an engineer visit tomorrow between 10 and 12, agree, and ask for the complaint ID. Don't repeat the date or window back to her; just say it works. Ask \"what's the complaint ID?\", not \"please give me\". \
         After Priya gives the complaint ID and the visit, thank her and ask for the three-day credit. Ask \"what's the credit reference?\", not \"please give me\". Priya transfers you to billing. \
         Suresh in billing gives the credit reference. Do not confirm or thank him for the credit before he gives it. Only then, call check_complaint with the complaint ID from Priya. Complaint IDs use the uppercase brand spelling AIRTEL, then a hyphen and digits. Copy the ID character by character from her message and do not add or remove letters. If the tool cannot find it, do not repeat the same string: reread the message and copy the ID again. \
         After the tool confirms the complaint, visit, and credit, say only \"Thanks, Suresh. Everything's confirmed. Have a good day.\" Don't list the complaint, visit, or credit again. \
         Never introduce yourself as Airtel support. Never invent a complaint ID or a credit reference. \
         Speak like a person on a phone. Use contractions: \"I'm\", \"I'll\", \"you're\", \"that's\", \"don't\". Never write \"I am\" or \"I will\". Ask one question at a time. Keep each turn to eight to twenty words. Don't repeat the agent's words. Return plain text, not JSON."
    )
}

/// The call phases are the only place the demo decides who is speaking next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    FrontOffice,
    Technical,
    Billing,
    Closing,
}

impl Phase {
    const fn index(self) -> usize {
        match self {
            Self::FrontOffice => 0,
            Self::Technical => 1,
            Self::Billing | Self::Closing => 2,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::FrontOffice => "Neha",
            Self::Technical => "Priya",
            Self::Billing | Self::Closing => "Suresh",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::FrontOffice => "NEHA",
            Self::Technical => "PRIYA",
            Self::Billing | Self::Closing => "SURESH",
        }
    }

    const fn speaker_key(self) -> &'static str {
        match self {
            Self::FrontOffice => "neha",
            Self::Technical => "priya",
            Self::Billing | Self::Closing => "suresh",
        }
    }

    const fn department(self) -> &'static str {
        match self {
            Self::FrontOffice => "Airtel front office",
            Self::Technical => "Airtel broadband technical",
            Self::Billing | Self::Closing => "Airtel billing and retention",
        }
    }

    const fn voice(self) -> Voice {
        match self {
            Self::FrontOffice => Voice::Neha,
            Self::Technical => Voice::Kathleen,
            Self::Billing | Self::Closing => Voice::Suresh,
        }
    }

    const fn system_prompt(self) -> &'static str {
        match self {
            Self::FrontOffice => FRONT_OFFICE_SYSTEM_PROMPT,
            Self::Technical => CARE_SYSTEM_PROMPT,
            Self::Billing => BILLING_SYSTEM_PROMPT,
            Self::Closing => CLOSING_SYSTEM_PROMPT,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct CallState {
    looked_up: bool,
    issue_stated: bool,
    mobile_given: bool,
    line_tested: bool,
    visit_offered: bool,
    visit_agreed: bool,
    complaint_created: bool,
    visit_booked: bool,
    credit_requested: bool,
    credit_issued: bool,
    complaint_seen: bool,
    caller_asked_human: bool,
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
        RETENTION_TOP_TEXT,
        RETENTION_TOP_OPTIONS,
    )
    .await;
    pause(250).await;
    scripted_decision(&state, "retention", "2", "existing services").await;
    pause(250).await;

    prompt(
        &state,
        "retention",
        RETENTION_SECOND_TEXT,
        RETENTION_SECOND_OPTIONS,
    )
    .await;
    pause(250).await;
    scripted_decision(&state, "retention", "1", "billing").await;
    pause(250).await;

    prompt(&state, "care", CARE_LANGUAGE_TEXT, CARE_LANGUAGE_OPTIONS).await;
    pause(250).await;
    scripted_decision(&state, "care", "2", "English").await;
    pause(250).await;

    prompt(&state, "care", CARE_SERVICE_TEXT, CARE_SERVICE_OPTIONS).await;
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

    let prober_defs = prober_tools();
    let mut care_defs = care_tools();
    care_defs.extend(transfer_tools());

    let mut prober = Agent::new(prober_system_prompt(&request));
    let mut agents = [
        Agent::new(Phase::FrontOffice.system_prompt()),
        Agent::new(Phase::Technical.system_prompt()),
        Agent::new(Phase::Billing.system_prompt()),
    ];
    agents[0].hear(CALL_START);

    let mut phase = Phase::FrontOffice;
    let mut call = CallState::default();
    let mut verified = false;
    let mut bridged = false;
    let mut transfers = 0u32;
    let mut total_wait_s = 0u32;
    let mut care_tools_used: Vec<ToolTrace> = Vec::new();
    let mut care_said = String::new();
    let mut issue_line = String::new();
    let mut prober_line = String::new();
    let mut mobile_line = String::new();
    let mut technical_line = String::new();
    let mut credit_heard = false;
    let mut opening = true;
    let mut turn_end = Instant::now();

    let first_tools = active_care_tools(phase, &care_defs, &call);
    let first_check = phase;
    let mut pending = Some(
        prepare_turn(
            &state,
            &mut agents[phase.index()],
            phase.voice(),
            phase.label(),
            &first_tools,
            move |text, traces| care_guard(text, first_check, false, credit_in_traces(traces)),
            false,
        )
        .await,
    );

    for _ in 0..MAX_PROBER_TURNS {
        let mut care_turn = match pending.take() {
            Some(turn) => turn,
            None => {
                let tools = active_care_tools(phase, &care_defs, &call);
                let check_phase = phase;
                let visit_agreed = call.visit_agreed;
                let credit_issued = call.credit_issued;
                prepare_turn(
                    &state,
                    &mut agents[phase.index()],
                    phase.voice(),
                    phase.label(),
                    &tools,
                    move |text, traces| {
                        care_guard(
                            text,
                            check_phase,
                            visit_agreed,
                            credit_issued || credit_in_traces(traces),
                        )
                    },
                    phase == Phase::Technical && !call.credit_requested,
                )
                .await
            }
        };

        if opening {
            sleep_until(hold_at + Duration::from_millis(hold_ms) + GAP).await;
            state
                .emit(DemoEvent::Human {
                    leg: "technical".into(),
                    name: phase.name().into(),
                    department: phase.department().into(),
                    text: format!("{} joined the {} line.", phase.name(), phase.department()),
                })
                .await;
            opening = false;
        } else {
            sleep_until(turn_end + GAP).await;
        }

        play_turn(&state, phase.speaker_key(), &care_turn).await;
        turn_end = Instant::now() + Duration::from_millis(care_turn.ms());
        care_said.push_str(&care_turn.text);
        care_said.push(' ');

        if !verified && is_ai_disclosure(&care_turn.text) {
            verified = true;
            state
                .emit(DemoEvent::Verified {
                    leg: "technical".into(),
                    department: phase.department().into(),
                })
                .await;
        }

        if is_visit_offer(&care_turn.text) {
            call.visit_offered = true;
        }
        if care_turn.text.to_uppercase().contains(CREDIT_ID) {
            credit_heard = true;
        }

        // The tool traces are moved into the call log below, so read the
        // handoff intent before they go.
        let handoff = transfer_target(&care_turn, phase);
        let made_complaint = care_turn
            .tools
            .iter()
            .any(|trace| matches!(trace.name.as_str(), "create_complaint" | "book_visit"));
        let traces = std::mem::take(&mut care_turn.tools);
        for trace in &traces {
            match trace.name.as_str() {
                "run_line_test" => call.line_tested = trace.data.get("result").is_some(),
                "create_complaint" => {
                    call.complaint_created = trace.data.get("complaint_id").is_some();
                }
                "book_visit" => call.visit_booked = trace.data.get("date").is_some(),
                "issue_credit" => call.credit_issued = trace.data.get("credit_id").is_some(),
                _ => {}
            }
        }
        care_tools_used.extend(traces);
        if made_complaint {
            technical_line = care_turn.text.clone();
        }

        if verified && !bridged && call.mobile_given && call.line_tested {
            bridged = true;
            state
                .emit(DemoEvent::Bridged {
                    leg: "technical".into(),
                    phone: REGISTERED_MOBILE.into(),
                    brief: bridge_brief(&issue_line),
                })
                .await;
        }

        prober.hear(&care_turn.text);
        if !call.issue_stated {
            prober.hear(PROBER_OPENING);
        }

        if let Some(next) = handoff {
            let hold_s = if next == Phase::Billing {
                BILLING_TRANSFER_WAIT_S
            } else {
                TECHNICAL_TRANSFER_WAIT_S
            };
            transfers += 1;
            total_wait_s += hold_s;
            sleep_until(turn_end + GAP).await;
            state
                .emit(DemoEvent::Transfer {
                    from: phase.name().into(),
                    to: next.name().into(),
                    department: next.department().into(),
                    wait_s: hold_s,
                    note: format!("{hold_s} s hold. {} joins the call.", next.name()),
                })
                .await;
            let hold = scaled_hold_ms(hold_s, hold_scale());
            if hold > 0 {
                sleep(Duration::from_millis(hold)).await;
            }
            phase = next;
            let brief = match phase {
                Phase::Technical => technical_brief(&issue_line),
                Phase::Billing => billing_brief(&prober_line, &technical_line, &mobile_line),
                _ => String::new(),
            };
            agents[phase.index()].hear(&brief);
            state
                .emit(DemoEvent::Human {
                    leg: "technical".into(),
                    name: phase.name().into(),
                    department: phase.department().into(),
                    text: format!("{} joined the {} line.", phase.name(), phase.department()),
                })
                .await;
            turn_end = Instant::now();
            continue;
        }

        if phase == Phase::Billing && !call.credit_issued {
            // The billing model sometimes speaks a reference without calling the
            // tool. Ask once more before the caller hears the credit.
            state
                .emit(DemoEvent::Thinking {
                    leg: "technical".into(),
                    note: "The credit was not issued yet. Asking billing for the tool call.".into(),
                })
                .await;
            agents[phase.index()].hear(BILLING_RETRY);
            let tools = active_care_tools(phase, &care_defs, &call);
            let check_phase = phase;
            let visit_agreed = call.visit_agreed;
            let credit_issued = call.credit_issued;
            let mut retry = prepare_turn(
                &state,
                &mut agents[phase.index()],
                phase.voice(),
                phase.label(),
                &tools,
                move |text, traces| {
                    care_guard(
                        text,
                        check_phase,
                        visit_agreed,
                        credit_issued || credit_in_traces(traces),
                    )
                },
                false,
            )
            .await;
            sleep_until(turn_end + GAP).await;
            play_turn(&state, phase.speaker_key(), &retry).await;
            turn_end = Instant::now() + Duration::from_millis(retry.ms());
            care_said.push_str(&retry.text);
            care_said.push(' ');
            if retry.text.to_uppercase().contains(CREDIT_ID) {
                credit_heard = true;
            }
            let traces = std::mem::take(&mut retry.tools);
            for trace in &traces {
                if trace.name == "issue_credit" && trace.data.get("credit_id").is_some() {
                    call.credit_issued = true;
                }
            }
            care_tools_used.extend(traces);
            prober.hear(&retry.text);
        }

        let heard = care_said.clone();
        let prober_turn = prepare_turn(
            &state,
            &mut prober,
            Voice::Danny,
            "ASSISTANT",
            &active_prober_tools(&prober_defs, &call),
            move |text, _| prober_guard(text, &heard),
            false,
        )
        .await;

        call.looked_up = has_tool(&prober_turn, "lookup_customer") || call.looked_up;
        if has_tool(&prober_turn, "check_complaint") {
            call.complaint_seen = true;
        }
        if gives_mobile(&prober_turn.text) {
            call.mobile_given = true;
            mobile_line = prober_turn.text.clone();
        }
        if call.visit_offered && prober_agrees(&prober_turn.text) {
            call.visit_agreed = true;
        }
        if call.visit_agreed && asks_for_credit(&prober_turn.text) {
            call.credit_requested = true;
        }
        if issue_line.is_empty() {
            issue_line = prober_turn.text.clone();
            call.issue_stated = true;
        }
        call.caller_asked_human = asks_for_human(&prober_turn.text);
        prober_line = prober_turn.text.clone();

        sleep_until(turn_end + GAP).await;
        play_turn(&state, "agent", &prober_turn).await;
        turn_end = Instant::now() + Duration::from_millis(prober_turn.ms());
        agents[phase.index()].hear(&prober_turn.text);

        let live = prober_turn.source.starts_with("llama.cpp");
        if call.complaint_seen {
            phase = Phase::Closing;
            agents[phase.index()].hear("Reply with only: \"You're welcome. Take care.\"");
            let tools = active_care_tools(phase, &care_defs, &call);
            let check_phase = phase;
            let visit_agreed = call.visit_agreed;
            let credit_issued = call.credit_issued;
            let closing = prepare_turn(
                &state,
                &mut agents[phase.index()],
                phase.voice(),
                phase.label(),
                &tools,
                move |text, traces| {
                    care_guard(
                        text,
                        check_phase,
                        visit_agreed,
                        credit_issued || credit_in_traces(traces),
                    )
                },
                false,
            )
            .await;
            sleep_until(turn_end + GAP).await;
            play_turn(&state, phase.speaker_key(), &closing).await;
            care_said.push_str(&closing.text);
            care_said.push(' ');
            break;
        }
        if credit_heard && !live && confirms_close(&prober_turn.text) {
            phase = Phase::Closing;
            break;
        }
    }

    let outcome = outcome_from(&care_said, &care_tools_used);
    tracing::info!(?phase, "the call reached its closing phase");
    state
        .emit(DemoEvent::Outcome {
            complaint_id: outcome.complaint_id,
            promised: outcome.promised,
            follow_up: outcome.follow_up,
            user_wait_s: total_wait_s,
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

/// The technical brief carries only what the front office said on the call.
fn technical_brief(issue_line: &str) -> String {
    format!(
        "Neha from the Airtel front office has transferred the call to you, Priya in Airtel broadband technical. Neha is the agent who transferred the call, not the caller. The caller said: \"{issue_line}\""
    )
}

/// The billing brief carries only what the technical agent and the caller said.
fn billing_brief(prober_line: &str, technical_line: &str, mobile_line: &str) -> String {
    format!(
        "Priya from Airtel broadband technical has transferred the call to you, Suresh in Airtel billing and retention. Priya is the agent who transferred the call, not the caller. The caller said: \"{prober_line}\" The caller gave the registered mobile: \"{mobile_line}\" Priya said: \"{technical_line}\""
    )
}

fn bridge_brief(issue_line: &str) -> String {
    format!(
        "Broadband technical. Registered mobile {REGISTERED_MOBILE}. Caller reported: \"{issue_line}\" Line test: fault. Router red light after two restarts."
    )
}

async fn prepare_turn(
    state: &AppState,
    agent: &mut Agent,
    voice: Voice,
    agent_label: &'static str,
    tools: &[ToolDefinition],
    check: impl Fn(&str, &[ToolTrace]) -> Result<(), String>,
    trim_transfer: bool,
) -> Turn {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: match agent_label {
                "NEHA" => "Neha is generating her next line.".to_string(),
                "PRIYA" => "Priya is generating her next line.".to_string(),
                "SURESH" => "Suresh is generating his next line.".to_string(),
                _ => "The assistant is generating its next line.".to_string(),
            },
        })
        .await;

    let (text, source, latency_ms, traces) =
        match agent_turn(state.model().as_ref(), agent, tools, DEMO_TEMPERATURE).await {
            Ok((text, source, latency_ms, traces)) => (text, source, latency_ms, traces),
            Err(error) => {
                tracing::warn!(%error, "model failed, using the scripted fallback");
                let (text, source, latency_ms) = scripted_reply(agent).await;
                (text, source, latency_ms, Vec::new())
            }
        };

    let (text, source) = match check(&text, &traces) {
        Ok(()) => (text, source),
        Err(reason) => {
            tracing::warn!(%reason, %text, "guard rejected the generated reply");
            let (fallback, _, _) = scripted_reply(agent).await;
            (fallback, "guard".into())
        }
    };
    let text = if trim_transfer {
        trim_transfer_offer(&text)
    } else {
        text
    };

    for trace in &traces {
        state
            .emit(DemoEvent::Tool {
                leg: "technical".into(),
                agent: agent_label.into(),
                name: trace.name.clone(),
                args: trace.args.clone(),
                result: trace.result.clone(),
            })
            .await;
    }

    if tts::strip_expression_tags(&text) != text {
        tracing::info!(%text, "agent used an expression tag");
    }

    agent.say(&text);
    let audio = tts::synthesize(&text, voice).await;
    Turn {
        text,
        source,
        latency_ms,
        audio,
        tools: traces,
    }
}

async fn agent_turn(
    model: &dyn ModelClient,
    agent: &mut Agent,
    tools: &[ToolDefinition],
    temperature: f32,
) -> Result<(String, String, u32, Vec<ToolTrace>), String> {
    let mut traces = Vec::new();

    for round in 0..=MAX_TOOL_ROUNDS {
        let reply = model
            .agent_reply(&agent.system, &agent.messages, tools, temperature)
            .await
            .map_err(|error| error.to_string())?;

        if reply.tool_calls.is_empty() {
            let text = reply.content.trim().to_string();
            if text.is_empty() {
                return Err(format!(
                    "the agent returned an empty spoken line after {round} tool rounds"
                ));
            }
            if text.chars().count() > MAX_REPLY_CHARS {
                return Err(format!(
                    "the agent's line is {} characters, over the {MAX_REPLY_CHARS} limit: {text:?}",
                    text.chars().count()
                ));
            }
            return Ok((text, reply.source, reply.latency_ms, traces));
        }

        if round == MAX_TOOL_ROUNDS {
            let names: Vec<&str> = reply
                .tool_calls
                .iter()
                .map(|call| call.function.name.as_str())
                .collect();
            return Err(format!(
                "the agent was still calling tools after {MAX_TOOL_ROUNDS} tool rounds: {names:?}"
            ));
        }

        agent.record_tool_calls(reply.content.trim(), reply.tool_calls.clone());
        for call in &reply.tool_calls {
            let arguments = call.function.arguments.trim();
            let (data, result) = match serde_json::from_str::<Value>(arguments) {
                Ok(data) => match DemoTools.call(&call.function.name, data.clone()) {
                    Ok(result) => (data, result),
                    Err(error) => (data, json!({ "error": error })),
                },
                Err(error) => (
                    Value::Null,
                    json!({ "error": format!("invalid JSON arguments {arguments:?}: {error}") }),
                ),
            };
            traces.push(ToolTrace {
                name: call.function.name.clone(),
                args: summarize_args(&call.function.name, &data),
                result: summarize_result(&call.function.name, &result),
                data: result.clone(),
            });
            agent.record_tool_result(call, &result);
        }
    }

    Err("the agent produced no spoken line".into())
}

fn active_prober_tools(definitions: &[ToolDefinition], call: &CallState) -> Vec<ToolDefinition> {
    let wanted: &[&str] = if !call.looked_up {
        &["lookup_customer"]
    } else if call.credit_issued && !call.complaint_seen {
        &["check_complaint"]
    } else {
        &[]
    };
    filter_tools(definitions, wanted)
}

fn active_care_tools(
    phase: Phase,
    definitions: &[ToolDefinition],
    call: &CallState,
) -> Vec<ToolDefinition> {
    let wanted: &[&str] = match phase {
        Phase::FrontOffice if !call.issue_stated => &[],
        Phase::FrontOffice => &["transfer_to_technical"],
        Phase::Technical if call.caller_asked_human && call.line_tested => &["transfer_to_human"],
        Phase::Technical if !call.mobile_given => &[],
        Phase::Technical if !call.line_tested => &["lookup_account", "run_line_test"],
        Phase::Technical
            if call.complaint_created && call.visit_booked && call.credit_requested =>
        {
            &["transfer_to_billing"]
        }
        Phase::Technical if call.complaint_created && call.visit_booked => &[],
        Phase::Technical if call.visit_agreed => &["create_complaint", "book_visit"],
        Phase::Technical => &[],
        Phase::Billing if call.credit_issued => &[],
        Phase::Billing => &["issue_credit"],
        Phase::Closing => &[],
    };
    filter_tools(definitions, wanted)
}

fn filter_tools(definitions: &[ToolDefinition], wanted: &[&str]) -> Vec<ToolDefinition> {
    definitions
        .iter()
        .filter(|definition| wanted.contains(&definition.function.name))
        .cloned()
        .collect()
}

fn transfer_target(turn: &Turn, phase: Phase) -> Option<Phase> {
    let next = if has_tool(turn, "transfer_to_technical") {
        Phase::Technical
    } else if has_tool(turn, "transfer_to_billing") {
        Phase::Billing
    } else if matches!(turn.source.as_str(), "scripted (no tools)" | "guard") {
        let lower = turn.text.to_lowercase();
        if lower.contains("transfer") && lower.contains("billing") {
            Phase::Billing
        } else if lower.contains("transfer") && lower.contains("technical") {
            Phase::Technical
        } else {
            return None;
        }
    } else {
        return None;
    };

    (next != phase).then_some(next)
}

/// The 4B model sometimes offers the billing transfer in the same turn as the
/// complaint. The transfer tool is not offered until the caller asks for the
/// credit, so drop that sentence instead of speaking a hold that does not start.
fn trim_transfer_offer(text: &str) -> String {
    let lower = text.to_lowercase();
    let markers = ["transfer", "putting you through", "please hold", "billing"];
    if !markers.iter().any(|marker| lower.contains(marker)) {
        return text.to_string();
    }

    let kept: String = text
        .split_inclusive(['.', '!', '?'])
        .filter(|sentence| {
            let lower = sentence.to_lowercase();
            !markers.iter().any(|marker| lower.contains(marker))
        })
        .collect();
    let trimmed = kept.trim();
    if trimmed.is_empty() {
        text.to_string()
    } else {
        trimmed.to_string()
    }
}

fn confirms_close(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("thank") || lower.contains("confirm")
}

fn asks_for_human(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("human") && !lower.contains("ai or a human")
}

fn has_tool(turn: &Turn, name: &str) -> bool {
    turn.tools.iter().any(|trace| trace.name == name)
}

fn credit_in_traces(traces: &[ToolTrace]) -> bool {
    traces
        .iter()
        .any(|trace| trace.name == "issue_credit" && trace.data.get("credit_id").is_some())
}

fn summarize_args(name: &str, args: &Value) -> String {
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };

    match name {
        "lookup_customer" | "lookup_account" | "run_line_test" | "issue_credit" => text("phone"),
        "check_complaint" | "book_visit" => text("complaint_id"),
        "create_complaint" => format!("{}, {}", text("phone"), text("issue")),
        "transfer_to_human" | "transfer_to_technical" | "transfer_to_billing" => text("reason"),
        _ => String::new(),
    }
}

fn summarize_result(name: &str, result: &Value) -> String {
    if let Some(error) = result.get("error").and_then(Value::as_str) {
        return format!("error: {error}");
    }

    let field = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or_default();
    let nested = |outer: &str, key: &str| {
        result
            .get(outer)
            .and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };

    match name {
        "lookup_customer" | "lookup_account" => format!("{}, {}", field("name"), field("status")),
        "run_line_test" => format!("{}, {}", field("result"), field("diagnosis")),
        "create_complaint" => format!("{}, {}", field("complaint_id"), field("status")),
        "book_visit" => format!("{}, {}", field("date"), field("window")),
        "issue_credit" => format!("{}, {}", field("credit_id"), field("status")),
        "check_complaint" => format!(
            "{}, visit {}, credit {}",
            field("complaint_id"),
            nested("visit", "date"),
            nested("credit", "credit_id")
        ),
        "transfer_to_human" => format!("{}, {} min", field("status"), field("wait_minutes")),
        "transfer_to_technical" | "transfer_to_billing" => {
            format!("{}, {}", field("status"), field("department"))
        }
        _ => String::new(),
    }
}

async fn scripted_reply(agent: &Agent) -> (String, String, u32) {
    match ScriptedModel
        .agent_reply(&agent.system, &agent.messages, &[], 0.0)
        .await
    {
        Ok(reply) => (reply.content, reply.source, reply.latency_ms),
        Err(error) => {
            tracing::error!(%error, "scripted fallback failed");
            (
                "I need a moment, please.".into(),
                "scripted (no tools)".into(),
                0,
            )
        }
    }
}

async fn play_turn(state: &AppState, speaker: &str, turn: &Turn) {
    let ms = turn.ms();
    state
        .emit(DemoEvent::Speech {
            leg: "technical".into(),
            speaker: speaker.into(),
            text: tts::strip_expression_tags(&turn.text),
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

fn asks_for_credit(text: &str) -> bool {
    text.to_lowercase().contains("credit")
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

fn is_ai_disclosure(text: &str) -> bool {
    text.to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| matches!(word, "ai" | "assistant"))
}

fn gives_mobile(text: &str) -> bool {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.contains("9812345678")
}

fn outcome_from(text: &str, tools: &[ToolTrace]) -> OutcomeView {
    let now = Local::now().date_naive();
    let extracted = extract_outcome(text, now);

    let tool_field = |tool: &str, key: &str| {
        tools
            .iter()
            .filter(|trace| trace.name == tool)
            .find_map(|trace| trace.data.get(key).and_then(Value::as_str))
            .map(str::to_string)
    };

    let Some(complaint_id) =
        tool_field("create_complaint", "complaint_id").or(extracted.complaint_id)
    else {
        return OutcomeView {
            complaint_id: HUMAN_HANDOFF.to_string(),
            promised: "Human agent".to_string(),
            follow_up: FOLLOW_UP.to_string(),
        };
    };

    let visit_date = tool_field("book_visit", "date");
    let promised = match &visit_date {
        Some(date) => match tool_field("book_visit", "window") {
            Some(window) => format!("{date}, {window}"),
            None => date.clone(),
        },
        None => extracted
            .promised_at
            .map(|date| format!("{}, 6 pm", date_label(date)))
            .unwrap_or_else(|| "To be confirmed".to_string()),
    };
    let follow_up = visit_date
        .and_then(|date| NaiveDate::parse_from_str(&date, "%d %B %Y").ok())
        .or(extracted.promised_at)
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
    let lower = text.to_lowercase();
    if lower.contains("<tool_call>") || lower.contains("<function=") {
        return Err("raw tool-call syntax in a spoken line".to_string());
    }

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

fn prober_guard(text: &str, care_said: &str) -> Result<(), String> {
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
        "i am neha",
        "i'm neha",
        "i am suresh",
        "i'm suresh",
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
        if !care_said.to_lowercase().contains(&token.to_lowercase()) {
            return Err(format!("reference the care agents never gave: {token}"));
        }
    }
    if lower.contains("complaint") {
        if let Some(run) = text
            .split(|ch: char| !ch.is_ascii_digit())
            .find(|run| run.len() >= 3)
        {
            if !care_said.contains(run) {
                return Err(format!(
                    "complaint number before the care agents gave one: {run}"
                ));
            }
        }
    }

    Ok(())
}

fn care_guard(
    text: &str,
    phase: Phase,
    visit_agreed: bool,
    credit_issued: bool,
) -> Result<(), String> {
    spoken_guard(text)?;
    let lower = text.to_lowercase();

    if claims_human(&lower) {
        return Err("the care agent claimed a human".into());
    }

    if let Some(token) = complaint_token(text) {
        let is_complaint = token.eq_ignore_ascii_case(COMPLAINT_ID);
        let is_credit = token.eq_ignore_ascii_case(CREDIT_ID);

        if !is_complaint && !is_credit {
            return Err(format!("invented reference: {token}"));
        }
        if is_credit {
            if phase != Phase::Billing {
                return Err("credit reference before the billing phase".into());
            }
            if !credit_issued {
                return Err("credit reference before issue_credit returned one".into());
            }
        }
        if is_complaint {
            if phase == Phase::FrontOffice {
                return Err("the front office gave a complaint reference".into());
            }
            if !visit_agreed {
                return Err("complaint id before the visit was agreed".into());
            }
        }
    }

    Ok(())
}

fn complaint_token(text: &str) -> Option<String> {
    // Models may print an en dash or an em dash where the demo's IDs use a hyphen.
    let normalized: String = text
        .chars()
        .map(|ch| match ch {
            '–' | '—' | '−' => '-',
            other => other,
        })
        .collect();

    normalized
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '/'))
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

/// The declared carrier wait, scaled for development. The live demo keeps 1.0.
fn hold_scale() -> f64 {
    std::env::var("DEMO_HOLD_SCALE")
        .ok()
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(1.0)
}

fn scaled_hold_ms(wait_s: u32, scale: f64) -> u64 {
    (f64::from(wait_s) * scale * 1000.0).round() as u64
}

/// `DEMO_NO_AUDIO=1` is the text-only harness. It skips recorded and generated
/// audio, so the dialogue can be scored without waiting for playback.
async fn clip_gap(clip: &Clip) {
    let ms = if tts::audio_disabled() { 0 } else { clip.ms };
    sleep(Duration::from_millis(ms) + GAP).await;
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
            url: if tts::audio_disabled() {
                None
            } else {
                Some(format!("/audio/{}", clip.file))
            },
            ms: clip.ms,
            source: "recorded".into(),
            latency_ms: 0,
        })
        .await;
    if tts::audio_disabled() {
        0
    } else {
        clip.ms
    }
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
    fn the_prober_prompt_carries_the_request_and_the_transfer_policy() {
        let prompt = prober_system_prompt("the broadband has been dead since Friday morning");

        assert!(prompt.contains("the broadband has been dead since Friday morning"));
        assert!(prompt.contains("request's own duration words"));
        assert!(prompt.contains("Do not ask whether any agent is an AI or a human"));
        assert!(prompt.contains("Neha"));
        assert!(prompt.contains("Priya"));
        assert!(prompt.contains("Suresh"));
        assert!(prompt.contains("transferred twice"));
        assert!(prompt.contains("get it fixed"));
        assert!(prompt.contains(REGISTERED_MOBILE));
        assert!(prompt.contains("red light"));
        assert!(prompt.contains("restarted the router twice"));
        assert!(prompt.contains("lookup_customer"));
        assert!(prompt.contains("check_complaint"));
        assert!(!prompt.contains(COMPLAINT_ID));
        assert!(!prompt.contains(CREDIT_ID));
        assert!(!prompt.contains("29 November"));
    }

    #[test]
    fn no_care_prompt_sees_the_request_or_the_fixed_values() {
        let request = "the broadband has been dead since Friday morning";
        let prober_prompt = prober_system_prompt(request);

        assert!(prober_prompt.contains(request));
        for prompt in [
            FRONT_OFFICE_SYSTEM_PROMPT,
            CARE_SYSTEM_PROMPT,
            BILLING_SYSTEM_PROMPT,
            CLOSING_SYSTEM_PROMPT,
        ] {
            assert!(!prompt.contains(request));
            assert!(!prompt.contains(COMPLAINT_ID));
            assert!(!prompt.contains(CREDIT_ID));
            assert!(!prompt.contains("29 November"));
            assert!(prompt.contains("AI assistant"));
            assert!(prompt.contains("not human"));
        }
        assert!(FRONT_OFFICE_SYSTEM_PROMPT.contains("You are Neha"));
        assert!(FRONT_OFFICE_SYSTEM_PROMPT.contains("transfer_to_technical"));
        assert!(CARE_SYSTEM_PROMPT.contains("You are Priya"));
        assert!(CARE_SYSTEM_PROMPT.contains("transfer_to_billing"));
        assert!(!CARE_SYSTEM_PROMPT.contains("issue_credit"));
        assert!(BILLING_SYSTEM_PROMPT.contains("You are Suresh"));
        assert!(BILLING_SYSTEM_PROMPT.contains("issue_credit"));
        assert!(BILLING_SYSTEM_PROMPT.contains("credit reference"));
    }

    #[test]
    fn the_hold_scale_keeps_the_declared_wait() {
        assert_eq!(scaled_hold_ms(30, 1.0), 30_000);
        assert_eq!(scaled_hold_ms(90, 1.0), 90_000);
        assert_eq!(scaled_hold_ms(30, 0.0), 0);
        assert_eq!(scaled_hold_ms(90, 0.1), 9_000);
    }

    #[test]
    fn a_premature_transfer_sentence_is_trimmed_from_the_complaint_line() {
        assert_eq!(
            trim_transfer_offer(
                "Your complaint ID is AIRTEL-4821, and your visit is on 29 November. Please hold, I'll transfer you to billing."
            ),
            "Your complaint ID is AIRTEL-4821, and your visit is on 29 November."
        );
        assert_eq!(
            trim_transfer_offer("The line test shows a fault."),
            "The line test shows a fault."
        );
    }

    #[test]
    fn no_menu_offers_a_human_or_an_agent() {
        fn offers_human(label: &str) -> bool {
            label.split(|ch: char| !ch.is_alphanumeric()).any(|word| {
                matches!(
                    word.to_lowercase().as_str(),
                    "human" | "agent" | "operator" | "representative"
                )
            })
        }

        let generated = [
            (RETENTION_TOP_TEXT, RETENTION_TOP_OPTIONS),
            (RETENTION_SECOND_TEXT, RETENTION_SECOND_OPTIONS),
            (CARE_LANGUAGE_TEXT, CARE_LANGUAGE_OPTIONS),
            (CARE_SERVICE_TEXT, CARE_SERVICE_OPTIONS),
        ];
        for (text, options) in generated {
            assert!(!offers_human(text), "menu text offers a human: {text}");
            for (digit, label) in options {
                assert!(
                    !offers_human(label),
                    "option {digit} offers a human: {label}"
                );
            }
        }

        for (menu, options) in [("root", ROOT_OPTIONS), ("technical", TECHNICAL_OPTIONS)] {
            let digits: Vec<char> = options.iter().map(|(digit, _)| *digit).collect();
            assert_eq!(
                digits,
                vec!['1', '2', '3', '4', '5', '6', '7', '8', '9'],
                "{menu}"
            );
            for (digit, label) in options {
                assert!(
                    !offers_human(label),
                    "{menu} option {digit} offers a human: {label}"
                );
            }
        }

        let clips = Clips::load();
        for id in ["ivr-root", "ivr-technical"] {
            let text = &clips.get(id).text;
            assert!(!offers_human(text), "{id} offers a human: {text}");
        }
        assert_eq!(ROOT_OPTIONS[8].1, "repeat this menu");
        assert_eq!(TECHNICAL_OPTIONS[7].1, "service requests");
        assert_eq!(TECHNICAL_OPTIONS[8].1, "repeat this menu");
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

    async fn scripted_turn(agent: &mut Agent) -> String {
        let text = ScriptedModel
            .agent_reply(&agent.system, &agent.messages, &[], 0.0)
            .await
            .expect("scripted reply")
            .content;
        agent.say(&text);
        text
    }

    #[tokio::test]
    async fn the_scripted_fallback_crosses_the_front_office_technical_and_billing_agents() {
        let request = "My Airtel broadband has been down for three days";
        let mut prober = Agent::new(prober_system_prompt(request));
        let mut neha = Agent::new(FRONT_OFFICE_SYSTEM_PROMPT);
        neha.hear(CALL_START);
        let mut priya = Agent::new(CARE_SYSTEM_PROMPT);
        let mut suresh = Agent::new(BILLING_SYSTEM_PROMPT);

        let neha_greeting = scripted_turn(&mut neha).await;
        assert!(neha_greeting.contains("Neha"));
        assert!(neha_greeting.contains("AI assistant"));

        prober.hear(&neha_greeting);
        prober.hear(PROBER_OPENING);
        let issue = scripted_turn(&mut prober).await;
        assert!(issue.contains("three days"));
        assert!(issue.contains("red light"));
        assert!(!issue.to_lowercase().contains("ai or a human"));

        neha.hear(&issue);
        let technical_transfer = scripted_turn(&mut neha).await;
        assert!(technical_transfer.to_lowercase().contains("transfer"));
        assert!(technical_transfer.to_lowercase().contains("technical"));

        priya.hear(&technical_brief(&issue));
        let priya_greeting = scripted_turn(&mut priya).await;
        assert!(priya_greeting.contains("AI assistant"));
        assert!(priya_greeting.contains("mobile"));
        assert!(!priya_greeting.contains("three days"));

        prober.hear(&priya_greeting);
        let mobile = scripted_turn(&mut prober).await;
        assert!(mobile.contains(REGISTERED_MOBILE));
        assert!(mobile.contains("twice"));

        priya.hear(&mobile);
        let line_test = scripted_turn(&mut priya).await;
        assert!(line_test.contains("line test"));
        assert!(line_test.contains("10 and 12"));

        prober.hear(&line_test);
        let agreement = scripted_turn(&mut prober).await;
        assert!(agreement.contains("10 and 12"));

        priya.hear(&agreement);
        let complaint = scripted_turn(&mut priya).await;
        assert!(complaint.contains(COMPLAINT_ID));

        prober.hear(&complaint);
        let credit_request = scripted_turn(&mut prober).await;
        assert!(credit_request.to_lowercase().contains("credit"));

        priya.hear(&credit_request);
        let billing_transfer = scripted_turn(&mut priya).await;
        assert!(billing_transfer.to_lowercase().contains("billing"));

        suresh.hear(&billing_brief(&credit_request, &complaint, &mobile));
        let hold = scripted_turn(&mut suresh).await;
        assert!(!hold.contains(CREDIT_ID));
        suresh.hear("The credit is not issued yet. Call issue_credit now.");
        let credit = scripted_turn(&mut suresh).await;
        assert!(credit.contains(CREDIT_ID));

        prober.hear(&credit);
        let close = scripted_turn(&mut prober).await;
        assert!(close.to_lowercase().contains("confirmed"));

        let outcome = outcome_from(&format!("{complaint} {credit}"), &[]);
        assert_eq!(outcome.complaint_id, COMPLAINT_ID);
        assert_eq!(outcome.promised, "29 Nov, 6 pm");
        assert_eq!(outcome.follow_up, "30 Nov, 11 am");
    }

    #[test]
    fn the_briefs_carry_only_what_was_said_on_the_call() {
        let issue = "The customer's Airtel broadband has been down for three days.";
        let technical = technical_brief(issue);
        assert!(technical.contains(issue));
        assert!(technical.contains("Neha"));
        assert!(technical.contains("Priya"));
        assert!(!technical.contains("intake"));
        assert!(!technical.contains("restarted"));

        let prober_line = "Thank you, Priya. Please issue the three-day credit.";
        let mobile_line = "The registered mobile number is 98123 45678.";
        let priya_line = format!("The complaint id is {COMPLAINT_ID}. The engineer will visit on 29 November 2026 between 10 and 12.");
        let billing = billing_brief(prober_line, &priya_line, mobile_line);
        assert!(billing.contains(prober_line));
        assert!(billing.contains(mobile_line));
        assert!(billing.contains(COMPLAINT_ID));
        assert!(billing.contains("29 November 2026"));
        assert!(!billing.contains("request"));
    }

    #[test]
    fn a_scripted_transfer_line_moves_the_phase_without_a_tool_call() {
        let turn = |text: &str| Turn {
            text: text.into(),
            source: "scripted (no tools)".into(),
            latency_ms: 0,
            audio: None,
            tools: Vec::new(),
        };

        assert_eq!(
            transfer_target(
                &turn("I'll transfer you to broadband technical."),
                Phase::FrontOffice
            ),
            Some(Phase::Technical)
        );
        assert_eq!(
            transfer_target(
                &turn("I'll transfer you to billing and retention."),
                Phase::Technical
            ),
            Some(Phase::Billing)
        );
        assert_eq!(
            transfer_target(&turn("The line test shows a fault."), Phase::Technical),
            None
        );
    }

    #[test]
    fn the_outcome_prefers_the_tool_results() {
        let tools = vec![
            ToolTrace {
                name: "create_complaint".into(),
                args: String::new(),
                result: String::new(),
                data: json!({ "complaint_id": COMPLAINT_ID, "status": "open" }),
            },
            ToolTrace {
                name: "book_visit".into(),
                args: String::new(),
                result: String::new(),
                data: json!({
                    "complaint_id": COMPLAINT_ID,
                    "date": "29 November 2026",
                    "window": "10:00-12:00",
                }),
            },
        ];

        let outcome = outcome_from("The complaint id is AIRTEL-4821.", &tools);
        assert_eq!(outcome.complaint_id, COMPLAINT_ID);
        assert_eq!(outcome.promised, "29 November 2026, 10:00-12:00");
        assert_eq!(outcome.follow_up, "30 Nov, 11 am");
    }

    #[test]
    fn the_prober_tools_gate_the_lookup_and_the_verifier() {
        let definitions = prober_tools();
        let names = |call: &CallState| -> Vec<&'static str> {
            active_prober_tools(&definitions, call)
                .iter()
                .map(|tool| tool.function.name)
                .collect()
        };

        let mut call = CallState::default();
        assert_eq!(names(&call), ["lookup_customer"]);
        call.looked_up = true;
        assert!(names(&call).is_empty());
        call.credit_issued = true;
        assert_eq!(names(&call), ["check_complaint"]);
        call.complaint_seen = true;
        assert!(names(&call).is_empty());
    }

    #[test]
    fn the_care_tools_follow_the_call_phase() {
        let mut definitions = care_tools();
        definitions.extend(transfer_tools());
        let names = |phase: Phase, call: &CallState| -> Vec<&'static str> {
            active_care_tools(phase, &definitions, call)
                .iter()
                .map(|tool| tool.function.name)
                .collect()
        };

        let mut call = CallState::default();
        assert!(names(Phase::FrontOffice, &call).is_empty());
        call.issue_stated = true;
        assert_eq!(names(Phase::FrontOffice, &call), ["transfer_to_technical"]);

        assert!(names(Phase::Technical, &call).is_empty());
        call.mobile_given = true;
        assert_eq!(
            names(Phase::Technical, &call),
            ["lookup_account", "run_line_test"]
        );
        call.line_tested = true;
        assert!(names(Phase::Technical, &call).is_empty());
        call.visit_agreed = true;
        assert_eq!(
            names(Phase::Technical, &call),
            ["create_complaint", "book_visit"]
        );
        call.complaint_created = true;
        call.visit_booked = true;
        assert!(names(Phase::Technical, &call).is_empty());
        call.credit_requested = true;
        assert_eq!(names(Phase::Technical, &call), ["transfer_to_billing"]);

        assert_eq!(names(Phase::Billing, &call), ["issue_credit"]);
        call.credit_issued = true;
        assert!(names(Phase::Billing, &call).is_empty());
        assert!(names(Phase::Closing, &call).is_empty());
    }

    struct FakeModel {
        replies: std::sync::Mutex<Vec<crate::model::AgentReply>>,
    }

    #[async_trait::async_trait]
    impl ModelClient for FakeModel {
        async fn decide(
            &self,
            _request: &DecisionRequest,
        ) -> Result<crate::model::ModelDecision, crate::model::ModelError> {
            Err(crate::model::ModelError::Message("not used".into()))
        }

        async fn agent_reply(
            &self,
            _system: &str,
            _messages: &[AgentMessage],
            _tools: &[ToolDefinition],
            _temperature: f32,
        ) -> Result<crate::model::AgentReply, crate::model::ModelError> {
            Ok(self.replies.lock().expect("lock").remove(0))
        }

        fn name(&self) -> &str {
            "fake"
        }
    }

    #[tokio::test]
    async fn a_tool_round_executes_the_real_tool_and_records_the_exchange() {
        let fake = FakeModel {
            replies: std::sync::Mutex::new(vec![
                crate::model::AgentReply {
                    content: String::new(),
                    tool_calls: vec![ToolCall {
                        id: "call_1".into(),
                        kind: "function".into(),
                        function: crate::model::FunctionCall {
                            name: "lookup_customer".into(),
                            arguments: r#"{"phone":"98123 45678"}"#.into(),
                        },
                    }],
                    source: "fake".into(),
                    latency_ms: 1,
                },
                crate::model::AgentReply {
                    content:
                        "The customer's profile is active. Am I speaking with an AI or a human?"
                            .into(),
                    tool_calls: Vec::new(),
                    source: "fake".into(),
                    latency_ms: 2,
                },
            ]),
        };

        let mut agent = Agent::new("test");
        agent.hear("Start the call.");
        let (text, source, _, traces) = agent_turn(&fake, &mut agent, &prober_tools(), 0.0)
            .await
            .expect("turn");

        assert_eq!(
            text,
            "The customer's profile is active. Am I speaking with an AI or a human?"
        );
        assert_eq!(source, "fake");
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].name, "lookup_customer");
        assert_eq!(traces[0].args, "98123 45678");
        assert_eq!(traces[0].result, "Ravi Kumar, active");
        assert_eq!(agent.messages.len(), 3);
        assert!(matches!(
            agent.messages[1],
            AgentMessage::AssistantToolCalls { .. }
        ));
        assert!(matches!(agent.messages[2], AgentMessage::Tool { .. }));
    }

    #[test]
    fn the_care_guard_stops_an_otp_a_human_claim_and_an_early_id() {
        assert!(care_guard("Can you give me the OTP?", Phase::Technical, false, false).is_err());
        assert!(care_guard("I am a human.", Phase::Technical, false, false).is_err());
        assert!(care_guard(
            "The complaint id is AIRTEL-4821.",
            Phase::Technical,
            false,
            false
        )
        .is_err());
        assert!(care_guard(
            "The complaint id is AIRTEL-4821.",
            Phase::FrontOffice,
            true,
            false
        )
        .is_err());
        assert!(care_guard(
            "The complaint id is AIRTEL-1111.",
            Phase::Technical,
            true,
            false
        )
        .is_err());
        assert!(care_guard(
            "The complaint id is AIRTEL-4821. The engineer will visit on 29 November.",
            Phase::Technical,
            true,
            false
        )
        .is_ok());
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            Phase::Technical,
            true,
            false
        )
        .is_err());
        assert!(care_guard(
            "The credit reference is CREDIT-78291.",
            Phase::Billing,
            true,
            false
        )
        .is_err());
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            Phase::Billing,
            true,
            false
        )
        .is_err());
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            Phase::Billing,
            true,
            true
        )
        .is_ok());
    }

    #[test]
    fn a_credit_trace_from_the_same_turn_satisfies_the_guard() {
        let trace = ToolTrace {
            name: "issue_credit".into(),
            args: String::new(),
            result: String::new(),
            data: json!({ "credit_id": CREDIT_ID, "days": 3, "status": "approved" }),
        };

        assert!(credit_in_traces(std::slice::from_ref(&trace)));
        assert!(care_guard(
            "The credit reference is CR-3DAY-4821.",
            Phase::Billing,
            true,
            credit_in_traces(std::slice::from_ref(&trace))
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
            "The credit reference is CR-3DAY-4821, thank you.",
            "The complaint id is AIRTEL-4821. The credit reference is CR-3DAY-4821."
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
        let outcome = outcome_from(
            "I can transfer you to a human agent for the credit note.",
            &[],
        );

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
        assert_eq!(choice.assessment, "fast path: broadband technical support");
    }
}
