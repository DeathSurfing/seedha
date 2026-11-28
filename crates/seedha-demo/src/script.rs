use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use chrono::{Days, Local, NaiveDate};
use seedha_core::{
    extract_outcome, fast_path, guard, guard_decision, parse_menu,
    tools::{care_tools, prober_tools, DemoTools, ToolDefinition, COMPLAINT_ID},
    Action, Decision, Field, Guarded, Menu,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::time::sleep;

use crate::{
    events::{AudioView, DemoEvent, OptionView},
    model::{
        AgentMessage, DecisionRequest, ModelClient, ScriptedModel, ToolCall, CARE_SYSTEM_PROMPT,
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
const MAX_PROBER_TURNS: usize = 8;
const MAX_TOOL_ROUNDS: usize = 3;
const MAX_REPLY_CHARS: usize = 400;
const DEMO_TEMPERATURE: f32 = 0.3;
const GAP: Duration = Duration::from_millis(350);
const CALL_START: &str = "The call just connected. Greet the caller.";
const PROBER_OPENING: &str =
    "Priya has greeted you. Call lookup_customer, then state the customer's Airtel broadband outage and the red light in your first spoken line. Do not greet her back.";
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
    ('9', "a human"),
];
const TECHNICAL_OPTIONS: &[(char, &str)] = &[
    ('1', "mobile services"),
    ('2', "broadband technical support"),
    ('3', "DTH and TV"),
    ('4', "billing and payments"),
    ('5', "new connection status"),
    ('6', "complaint status"),
    ('7', "change of address or plan"),
    ('8', "a human"),
    ('9', "repeat this menu"),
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
    tools: Vec<ToolTrace>,
}

impl Turn {
    fn ms(&self) -> u64 {
        self.audio
            .as_ref()
            .map(|audio| audio.ms)
            .unwrap_or_else(|| tts::estimate_ms(&self.text))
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
         Your only tool calls are lookup_customer once at the start, and check_complaint once at the end after Priya gives you the complaint ID. Make no other tool calls. \
         Never read tool JSON aloud. \
         Add <chuckle> once, in your closing line when you thank Priya. Begin that closing line with <chuckle>, then thank her and confirm the complaint, visit, and credit. Use no other expression tag. \
         The customer's request, in their own words. It is the situation, not a script. \
         <<<{request}>>> \
         Priya opens the call. Your first spoken line is not a greeting and does not introduce the customer. It states that the customer's Airtel broadband has been down, using the request's own duration words, and that the router shows a red light. Then ask to get it fixed, or ask for a human. \
         Do not ask whether the other side is an AI or a human. Do not say you are Ravi or the customer. \
         Then answer Priya's questions with speech, not tools. Give the registered mobile when it is requested, and answer the restart question once: the customer restarted the router twice. \
         Do not ask Priya to confirm the restart again, and do not skip ahead to the complaint ID. Wait until Priya offers an engineer visit. \
         When Priya offers an engineer visit tomorrow between 10 and 12, agree, and ask for the complaint ID and a three-day credit. \
         Only after Priya gives the complaint ID in her spoken reply, call check_complaint with that ID. Complaint IDs use the uppercase brand spelling AIRTEL, then a hyphen and digits. Copy the ID character by character from her message and do not add or remove letters. If the tool cannot find it, do not repeat the same string: reread her message and copy the ID again. Then thank her and confirm the complaint, visit, and credit in your closing line. \
         Never introduce yourself as Airtel support. Never invent a complaint ID. If the issue is not resolved, ask for a human. \
         One or two short sentences per spoken turn. Return plain text, not JSON."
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

    let prober_defs = prober_tools();
    let care_defs = care_tools();

    let mut prober = Agent::new(prober_system_prompt(&request));
    let mut priya = Agent::new(CARE_SYSTEM_PROMPT);
    priya.hear(CALL_START);

    let mut looked_up = false;
    let mut complaint_seen = false;
    let mut verified = false;
    let mut bridged = false;
    let mut mobile_given = false;
    let mut line_tested = false;
    let mut visit_offered = false;
    let mut visit_agreed = false;
    let mut caller_asked_human = false;
    let mut priya_tools: Vec<ToolTrace> = Vec::new();
    let mut closing = false;

    let care_turn_tools = priya_active_tools(
        &care_defs,
        mobile_given,
        line_tested,
        visit_agreed,
        caller_asked_human,
    );
    let mut priya_turn = prepare_turn(
        &state,
        &mut priya,
        Voice::Kathleen,
        "PRIYA",
        &care_turn_tools,
        move |text| priya_guard(text, visit_agreed),
    )
    .await;
    sleep_until(hold_at + Duration::from_millis(hold_ms) + GAP).await;

    state
        .emit(DemoEvent::Human {
            leg: "technical".into(),
            name: "Priya".into(),
            department: "broadband technical".into(),
            text: "Priya joined the broadband technical line.".into(),
        })
        .await;
    play_turn(&state, "human", &priya_turn).await;
    let mut turn_end = Instant::now() + Duration::from_millis(priya_turn.ms());
    let mut final_priya = priya_turn.text.clone();

    if is_ai_disclosure(&final_priya) {
        verified = true;
        state
            .emit(DemoEvent::Verified {
                leg: "technical".into(),
                department: "broadband technical".into(),
            })
            .await;
    }
    priya_tools.extend(std::mem::take(&mut priya_turn.tools));

    prober.hear(&final_priya);
    prober.hear(PROBER_OPENING);
    let heard = prober.last_heard.clone();
    let prober_turn = prepare_turn(
        &state,
        &mut prober,
        Voice::Danny,
        "ASSISTANT",
        &prober_active_tools(&prober_defs, looked_up, complaint_seen),
        move |text| prober_guard(text, &heard),
    )
    .await;
    looked_up = has_tool(&prober_turn, "lookup_customer") || looked_up;
    if gives_mobile(&prober_turn.text) {
        mobile_given = true;
    }
    caller_asked_human = asks_for_human(&prober_turn.text);
    sleep_until(turn_end + GAP).await;
    play_turn(&state, "agent", &prober_turn).await;
    turn_end = Instant::now() + Duration::from_millis(prober_turn.ms());
    priya.hear(&prober_turn.text);

    for _ in 0..MAX_PROBER_TURNS {
        let agreed = visit_agreed;
        let care_turn_tools = priya_active_tools(
            &care_defs,
            mobile_given,
            line_tested,
            visit_agreed,
            caller_asked_human,
        );
        let mut priya_turn = prepare_turn(
            &state,
            &mut priya,
            Voice::Kathleen,
            "PRIYA",
            &care_turn_tools,
            move |text| priya_guard(text, agreed),
        )
        .await;
        sleep_until(turn_end + GAP).await;
        play_turn(&state, "human", &priya_turn).await;
        turn_end = Instant::now() + Duration::from_millis(priya_turn.ms());
        final_priya = priya_turn.text.clone();

        if !verified && is_ai_disclosure(&final_priya) {
            verified = true;
            state
                .emit(DemoEvent::Verified {
                    leg: "technical".into(),
                    department: "broadband technical".into(),
                })
                .await;
        }
        if has_tool(&priya_turn, "run_line_test") {
            line_tested = true;
        }
        priya_tools.extend(std::mem::take(&mut priya_turn.tools));
        if verified && !bridged && mobile_given && line_tested {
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
            complaint_seen = true;
            closing = true;
        }

        prober.hear(&final_priya);
        let heard = prober.last_heard.clone();
        let prober_turn = prepare_turn(
            &state,
            &mut prober,
            Voice::Danny,
            "ASSISTANT",
            &prober_active_tools(&prober_defs, looked_up, complaint_seen),
            move |text| prober_guard(text, &heard),
        )
        .await;
        looked_up = has_tool(&prober_turn, "lookup_customer") || looked_up;
        if gives_mobile(&prober_turn.text) {
            mobile_given = true;
        }
        if visit_offered && prober_agrees(&prober_turn.text) {
            visit_agreed = true;
        }
        caller_asked_human = asks_for_human(&prober_turn.text);
        if verified && !bridged && mobile_given && line_tested {
            bridged = true;
            state
                .emit(DemoEvent::Bridged {
                    leg: "technical".into(),
                    phone: REGISTERED_MOBILE.into(),
                    brief: brief(&request),
                })
                .await;
        }
        sleep_until(turn_end + GAP).await;
        play_turn(&state, "agent", &prober_turn).await;
        turn_end = Instant::now() + Duration::from_millis(prober_turn.ms());
        priya.hear(&prober_turn.text);

        if closing {
            break;
        }
    }

    let outcome = outcome_from(&final_priya, &priya_tools);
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
        "Broadband technical. Registered mobile {REGISTERED_MOBILE}. Customer request: {request}. Airtel broadband outage. Router red light after two restarts. Ask for a line test and a three-day credit."
    )
}

async fn prepare_turn(
    state: &AppState,
    agent: &mut Agent,
    voice: Voice,
    agent_label: &'static str,
    tools: &[ToolDefinition],
    check: impl Fn(&str) -> Result<(), String>,
) -> Turn {
    state
        .emit(DemoEvent::Thinking {
            leg: "technical".into(),
            note: match agent_label {
                "PRIYA" => "Priya is generating her next line.".into(),
                _ => "The assistant is generating its next line.".into(),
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

    let (text, source) = match check(&text) {
        Ok(()) => (text, source),
        Err(reason) => {
            tracing::warn!(%reason, %text, "guard rejected the generated reply");
            let (fallback, _, _) = scripted_reply(agent).await;
            (fallback, "guard".into())
        }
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

fn prober_active_tools(
    definitions: &[ToolDefinition],
    looked_up: bool,
    complaint_seen: bool,
) -> Vec<ToolDefinition> {
    let wanted: &[&str] = if !looked_up {
        &["lookup_customer"]
    } else if complaint_seen {
        &["check_complaint"]
    } else {
        &[]
    };
    definitions
        .iter()
        .filter(|definition| wanted.contains(&definition.function.name))
        .cloned()
        .collect()
}

fn priya_active_tools(
    definitions: &[ToolDefinition],
    mobile_given: bool,
    line_tested: bool,
    visit_agreed: bool,
    caller_asked_human: bool,
) -> Vec<ToolDefinition> {
    let wanted: &[&str] = if caller_asked_human && line_tested {
        &["transfer_to_human"]
    } else if !mobile_given {
        &[]
    } else if !line_tested {
        &["lookup_account", "run_line_test"]
    } else if visit_agreed {
        &["create_complaint", "book_visit", "issue_credit"]
    } else {
        &[]
    };
    definitions
        .iter()
        .filter(|definition| wanted.contains(&definition.function.name))
        .cloned()
        .collect()
}

fn asks_for_human(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("human") && !lower.contains("ai or a human")
}

fn has_tool(turn: &Turn, name: &str) -> bool {
    turn.tools.iter().any(|trace| trace.name == name)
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
        "transfer_to_human" => text("reason"),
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
    fn the_prober_prompt_carries_the_request_and_the_tool_policy() {
        let prompt = prober_system_prompt("the broadband has been dead since Friday morning");

        assert!(prompt.contains("the broadband has been dead since Friday morning"));
        assert!(prompt.contains("request's own duration words"));
        assert!(prompt.contains("Do not ask whether the other side is an AI or a human"));
        assert!(prompt.contains("get it fixed"));
        assert!(prompt.contains(REGISTERED_MOBILE));
        assert!(prompt.contains("red light"));
        assert!(prompt.contains("restarted the router twice"));
        assert!(prompt.contains("lookup_customer"));
        assert!(prompt.contains("check_complaint"));
        assert!(!prompt.contains(COMPLAINT_ID));
        assert!(!prompt.contains("29 November"));
    }

    #[test]
    fn the_care_prompt_never_sees_the_request_or_the_fixed_values() {
        let request = "the broadband has been dead since Friday morning";
        let prober_prompt = prober_system_prompt(request);

        assert!(prober_prompt.contains(request));
        assert!(!CARE_SYSTEM_PROMPT.contains(request));
        assert!(CARE_SYSTEM_PROMPT.contains("You are Priya"));
        assert!(CARE_SYSTEM_PROMPT.contains("AI assistant"));
        assert!(CARE_SYSTEM_PROMPT.contains("greet the caller"));
        assert!(CARE_SYSTEM_PROMPT.contains("how you can help"));
        assert!(CARE_SYSTEM_PROMPT
            .contains("Do not ask for the registered mobile until the caller states the issue"));
        assert!(CARE_SYSTEM_PROMPT.contains("lookup_account"));
        assert!(CARE_SYSTEM_PROMPT.contains("run_line_test"));
        assert!(CARE_SYSTEM_PROMPT.contains("create_complaint"));
        assert!(CARE_SYSTEM_PROMPT.contains("book_visit"));
        assert!(CARE_SYSTEM_PROMPT.contains("issue_credit"));
        assert!(!CARE_SYSTEM_PROMPT.contains(COMPLAINT_ID));
        assert!(!CARE_SYSTEM_PROMPT.contains("CR-3DAY-4821"));
        assert!(!CARE_SYSTEM_PROMPT.contains("29 November"));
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
    async fn the_scripted_fallback_keeps_two_histories_and_finishes_without_tools() {
        let request = "My Airtel broadband has been down for three days";
        let mut prober = Agent::new(prober_system_prompt(request));
        let mut priya = Agent::new(CARE_SYSTEM_PROMPT);
        priya.hear(CALL_START);
        let mut lines: Vec<(&str, String)> = Vec::new();
        let mut visit_offered = false;
        let mut visit_agreed = false;
        let mut prober_nudged = false;
        let mut final_priya = String::new();

        for _ in 0..MAX_PROBER_TURNS {
            let priya_line = ScriptedModel
                .agent_reply(&priya.system, &priya.messages, &[], 0.0)
                .await
                .expect("priya reply")
                .content;
            lines.push(("Priya", priya_line.clone()));
            priya.say(&priya_line);
            final_priya = priya_line.clone();

            if is_visit_offer(&final_priya) {
                visit_offered = true;
            }
            let resolved = is_resolution(&final_priya);

            prober.hear(&final_priya);
            if !prober_nudged {
                prober.hear(PROBER_OPENING);
                prober_nudged = true;
            }
            let prober_line = ScriptedModel
                .agent_reply(&prober.system, &prober.messages, &[], 0.0)
                .await
                .expect("prober reply")
                .content;
            lines.push(("Assistant", prober_line.clone()));
            prober.say(&prober_line);
            priya.hear(&prober_line);

            if visit_offered && prober_agrees(&prober_line) {
                visit_agreed = true;
            }
            if resolved {
                break;
            }
        }

        assert_eq!(lines[0].0, "Priya");
        for pair in lines.windows(2) {
            assert_ne!(pair[0].0, pair[1].0, "both agents must alternate");
        }

        let opening = &lines[0].1;
        assert!(opening.contains("AI assistant"), "{opening}");
        assert!(opening.to_lowercase().contains("help"), "{opening}");
        assert!(!opening.to_lowercase().contains("mobile"), "{opening}");

        let prober_opening = &lines[1].1;
        assert!(prober_opening.contains("red light"), "{prober_opening}");
        assert!(
            !prober_opening.to_lowercase().contains("ai or a human"),
            "{prober_opening}"
        );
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

        let prober_lines: Vec<String> = lines
            .iter()
            .filter(|(speaker, _)| *speaker == "Assistant")
            .map(|(_, text)| text.clone())
            .collect();
        let prober_said = spoken_lines(&prober);
        assert_eq!(prober_said, prober_lines);
        assert!(prober
            .messages
            .iter()
            .filter_map(|message| match message {
                AgentMessage::User(content) => Some(content),
                _ => None,
            })
            .all(|content| content == PROBER_OPENING
                || lines
                    .iter()
                    .any(|(speaker, text)| *speaker == "Priya" && text == content)));

        let priya_lines: Vec<String> = lines
            .iter()
            .filter(|(speaker, _)| *speaker == "Priya")
            .map(|(_, text)| text.clone())
            .collect();
        let priya_said = spoken_lines(&priya);
        assert_eq!(priya_said, priya_lines);
        assert!(priya
            .messages
            .iter()
            .filter_map(|message| match message {
                AgentMessage::User(content) => Some(content),
                _ => None,
            })
            .all(|content| content == CALL_START
                || lines
                    .iter()
                    .any(|(speaker, text)| *speaker == "Assistant" && text == content)));

        let outcome = outcome_from(&final_priya, &[]);
        assert_eq!(outcome.complaint_id, COMPLAINT_ID);
        assert_eq!(outcome.promised, "29 Nov, 6 pm");
        assert_eq!(outcome.follow_up, "30 Nov, 11 am");
    }

    fn spoken_lines(agent: &Agent) -> Vec<String> {
        agent
            .messages
            .iter()
            .filter_map(|message| match message {
                AgentMessage::Assistant(content) => Some(content.clone()),
                _ => None,
            })
            .collect()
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
        let names = |tools: Vec<ToolDefinition>| -> Vec<&'static str> {
            tools.iter().map(|tool| tool.function.name).collect()
        };

        assert_eq!(
            names(prober_active_tools(&definitions, false, false)),
            ["lookup_customer"]
        );
        assert!(prober_active_tools(&definitions, true, false).is_empty());
        assert_eq!(
            names(prober_active_tools(&definitions, true, true)),
            ["check_complaint"]
        );
    }

    #[test]
    fn the_care_tools_follow_the_call_phase() {
        let definitions = care_tools();
        let names = |tools: Vec<ToolDefinition>| -> Vec<&'static str> {
            tools.iter().map(|tool| tool.function.name).collect()
        };

        assert!(priya_active_tools(&definitions, false, false, false, false).is_empty());
        assert_eq!(
            names(priya_active_tools(&definitions, true, false, false, false)),
            ["lookup_account", "run_line_test"]
        );
        assert!(priya_active_tools(&definitions, true, true, false, false).is_empty());
        assert_eq!(
            names(priya_active_tools(&definitions, true, true, true, false)),
            ["create_complaint", "book_visit", "issue_credit"]
        );
        assert_eq!(
            names(priya_active_tools(&definitions, true, true, false, true)),
            ["transfer_to_human"]
        );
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
