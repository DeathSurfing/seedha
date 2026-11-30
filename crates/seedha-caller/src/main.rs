mod guard;
mod model;
mod prompt;
mod tools;
mod tts;

use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use futures_util::StreamExt;
use seedha_line_protocol::{
    encode_audio, AgentCommand, AgentRole, CallerBrief, ConnectedKind, LineEvent, Speaker,
    TurnContext,
};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tracing::{info, warn};

use crate::{
    guard::{prober_guard, reference_token},
    model::{AgentMessage, ModelClient, ToolCall},
    prompt::{opening_instruction, prober_system_prompt},
    tools::{prober_tools, CallerTools, ToolDefinition},
    tts::{estimate_ms, strip_expression_tags},
};

const MAX_TOOL_ROUNDS: usize = 5;
const MAX_REPLY_CHARS: usize = 400;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let line_url = std::env::var("LINE_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".into());
    let debug_port = std::env::var("CALLER_DEBUG_PORT").unwrap_or_else(|_| "8091".into());
    let debug_token =
        std::env::var("CALLER_DEBUG_TOKEN").unwrap_or_else(|_| "caller-debug-token".into());
    let base_url =
        std::env::var("LLAMA_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:11435".to_string());
    let model_hint = std::env::var("LLAMA_MODEL").unwrap_or_default();

    let model = ModelClient::connect(&base_url, &model_hint).await;
    match &model {
        Some(model) => println!("seedha-caller model: {}", model.name()),
        None => eprintln!(
            "seedha-caller: llama.cpp unreachable at {base_url}, using the scripted fallback"
        ),
    }

    let debug = Arc::new(Mutex::new(DebugState {
        role: "caller".into(),
        turns: 0,
        last_text: String::new(),
        interrupts: 0,
        pid: std::process::id(),
        model: model.as_ref().map(|model| model.name().to_string()),
    }));
    let interrupts = Arc::new(AtomicU32::new(0));

    let token = match join(&line_url).await {
        Ok(token) => token,
        Err(error) => {
            eprintln!("seedha-caller cannot join the line: {error}");
            std::process::exit(1);
        }
    };
    println!("seedha-caller joined the line");

    let line = LineClient {
        base: line_url.trim_end_matches('/').to_string(),
        token: token.clone(),
        http: reqwest::Client::new(),
    };
    let (tx, mut rx) = mpsc::channel(64);
    tokio::spawn(read_events(line_url.clone(), token, tx));
    tokio::spawn(debug_server(debug_port, debug_token, debug.clone()));

    let mut runtime = Runtime {
        model,
        line,
        brief: None,
        agent: Agent::new(String::new()),
        looked_up: false,
        heard_reference: false,
        care_said: String::new(),
        care_lines: Vec::new(),
        verified: BTreeSet::new(),
        debug,
        interrupts,
    };

    while let Some(event) = rx.recv().await {
        match event {
            LineEvent::Request { brief } => {
                runtime.reset(brief);
            }
            LineEvent::Transcript {
                speaker: Speaker::Care,
                text,
                ..
            } => {
                runtime.hear(&text);
            }
            LineEvent::Turn { context, .. } => {
                if let Err(error) = runtime.turn(context).await {
                    warn!(%error, "caller turn failed");
                }
            }
            LineEvent::Interrupt { reason, .. } => {
                runtime.interrupts.fetch_add(1, Ordering::SeqCst);
                runtime.debug.lock().await.interrupts += 1;
                runtime.agent.messages.push(AgentMessage::user(
                    "The other side interrupted you mid-sentence. Stop and answer what they just said, briefly.",
                ));
                warn!(%reason, "caller was interrupted by the line");
            }
            LineEvent::Ended { reason, .. } => {
                info!(%reason, "call ended");
            }
            LineEvent::Error { message, .. } => {
                warn!(%message, "line error");
            }
            _ => {}
        }
    }
}

async fn join(line_url: &str) -> Result<String, String> {
    let http = reqwest::Client::new();
    let mut last = String::new();
    for _ in 0..120 {
        match http
            .post(format!("{}/line/join", line_url.trim_end_matches('/')))
            .json(&json!({ "role": AgentRole::Caller }))
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                let body: JoinResponse = response
                    .json()
                    .await
                    .map_err(|error| format!("bad join response: {error}"))?;
                return Ok(body.token);
            }
            Ok(response) => {
                last = format!("join returned {}", response.status());
            }
            Err(error) => last = error.to_string(),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(last)
}

#[derive(serde::Deserialize)]
struct JoinResponse {
    token: String,
}

async fn read_events(line_url: String, token: String, tx: mpsc::Sender<LineEvent>) {
    let http = reqwest::Client::new();
    loop {
        let response = match http
            .get(format!("{}/line/events", line_url.trim_end_matches('/')))
            .query(&[("token", &token)])
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => response,
            _ => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };

        let mut stream = response.bytes_stream();
        let mut buffer = String::new();
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else {
                break;
            };
            buffer.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(position) = buffer.find("\n\n") {
                let block = buffer[..position].to_string();
                buffer = buffer[position + 2..].to_string();
                let data = block
                    .lines()
                    .filter_map(|line| line.strip_prefix("data: "))
                    .collect::<Vec<_>>()
                    .join("\n");
                if data.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<LineEvent>(&data) {
                    Ok(event) => {
                        if tx.send(event).await.is_err() {
                            return;
                        }
                    }
                    Err(error) => warn!(%error, "bad line event"),
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

struct LineClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl LineClient {
    async fn say(
        &self,
        text: &str,
        audio: Option<Vec<u8>>,
        audio_ms: u64,
        source: &str,
        latency_ms: u32,
    ) -> Result<(), String> {
        let command = AgentCommand::Say {
            text: text.to_string(),
            audio_ms,
            audio_b64: audio.as_deref().map(encode_audio),
            final_segment: true,
            source: source.to_string(),
            latency_ms,
        };
        self.post("say", &command).await
    }

    async fn telemetry(
        &self,
        agent: &str,
        name: &str,
        args: &str,
        result: &str,
        data: Value,
    ) -> Result<(), String> {
        let command = AgentCommand::Telemetry {
            agent: agent.to_string(),
            kind: "tool".into(),
            name: name.to_string(),
            args: args.to_string(),
            result: result.to_string(),
            data,
        };
        self.post("telemetry", &command).await
    }

    async fn thinking(&self, agent: &str, note: &str) -> Result<(), String> {
        let command = AgentCommand::Telemetry {
            agent: agent.to_string(),
            kind: "thinking".into(),
            name: "checking".into(),
            args: String::new(),
            result: note.to_string(),
            data: Value::Null,
        };
        self.post("telemetry", &command).await
    }

    async fn post(&self, path: &str, command: &AgentCommand) -> Result<(), String> {
        let response = self
            .http
            .post(format!("{}/line/{path}", self.base))
            .query(&[("token", &self.token)])
            .json(command)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!("line {path} returned {}", response.status()))
        }
    }
}

struct Agent {
    system: String,
    messages: Vec<AgentMessage>,
}

impl Agent {
    fn new(system: String) -> Self {
        Self {
            system,
            messages: Vec::new(),
        }
    }
}

struct Runtime {
    model: Option<ModelClient>,
    line: LineClient,
    brief: Option<CallerBrief>,
    agent: Agent,
    looked_up: bool,
    heard_reference: bool,
    care_said: String,
    care_lines: Vec<String>,
    verified: BTreeSet<String>,
    debug: Arc<Mutex<DebugState>>,
    interrupts: Arc<AtomicU32>,
}

impl Runtime {
    fn reset(&mut self, brief: CallerBrief) {
        self.agent = Agent::new(prober_system_prompt(&brief));
        self.brief = Some(brief);
        self.looked_up = false;
        self.heard_reference = false;
        self.care_said.clear();
        self.care_lines.clear();
        self.verified.clear();
    }

    fn hear(&mut self, text: &str) {
        if self.care_lines.is_empty() {
            self.agent.messages.push(AgentMessage::user(text));
            if let Some(brief) = self.brief.as_ref() {
                self.agent
                    .messages
                    .push(AgentMessage::user(opening_instruction(brief)));
            }
        } else {
            self.agent.messages.push(AgentMessage::user(text));
        }
        self.care_said.push_str(text);
        self.care_said.push(' ');
        self.care_lines.push(text.to_string());
        if reference_token(text).is_some() {
            self.heard_reference = true;
        }
    }

    /// A reference the caller actually heard is verified deterministically
    /// before the model's next turn. The model still speaks every line; this
    /// only stops a 4B from saying thanks without checking what it heard.
    async fn verify_heard_references(&mut self) {
        let Some(brief) = self.brief.clone() else {
            return;
        };
        let tools = CallerTools {
            facts: brief.facts.clone(),
            checks: brief.checks.clone(),
        };
        let tokens = heard_references(&self.care_said);
        for check in &brief.checks {
            if self.verified.contains(&check.kind) {
                continue;
            }
            let Some(reference) = tokens
                .iter()
                .find(|token| crate::tools::reference_hash(token) == check.hash)
            else {
                continue;
            };
            let paired = check.pair_hash.and_then(|pair| {
                tokens
                    .iter()
                    .find(|token| crate::tools::pair_hash(reference, token) == pair)
            });
            if check.pair_hash.is_some() && paired.is_none() {
                continue;
            }
            let mut args = json!({ "kind": check.kind, "reference": reference });
            if let Some(paired) = paired {
                args["paired_with"] = json!(paired);
            }
            match tools.call("check_reference", args) {
                Ok(result) => {
                    self.line
                        .telemetry(
                            "ASSISTANT",
                            "check_reference",
                            &format!("{} reference", check.kind),
                            "verified",
                            result,
                        )
                        .await
                        .ok();
                    self.verified.insert(check.kind.clone());
                    self.agent.messages.push(AgentMessage::user(format!(
                        "[line] the {} reference was verified.",
                        check.kind
                    )));
                }
                Err(error) => {
                    warn!(%error, kind = %check.kind, "the heard reference did not verify");
                }
            }
        }
    }

    async fn turn(&mut self, context: TurnContext) -> Result<(), String> {
        let connected = match context.connected {
            Some(ConnectedKind::Ai) => "the far end is an automated assistant",
            Some(ConnectedKind::Human) => "the far end is a person",
            None => "the far end's kind is unknown",
        };
        self.agent.messages.push(AgentMessage::user(format!(
            "[line] {connected}; hold={}s; turn_gap={}ms. It is your turn. Do not mention this note.",
            context.hold_ms / 1_000,
            context.gap_ms
        )));
        self.verify_heard_references().await;

        let (text, source, latency_ms) = self.generate().await;
        let text = strip_expression_tags(&text);
        self.agent.messages.push(AgentMessage::assistant(&text));
        self.debug.lock().await.turns += 1;
        self.debug.lock().await.last_text = text.clone();

        let audio = tts::synthesize(&text, "prober").await;
        let audio_ms = audio
            .as_ref()
            .map(|audio| audio.ms)
            .unwrap_or_else(|| estimate_ms(&text));
        self.line
            .say(
                &text,
                audio.map(|audio| audio.bytes),
                audio_ms,
                &source,
                latency_ms,
            )
            .await
    }

    async fn repair(
        &mut self,
        model: &ModelClient,
        brief: &CallerBrief,
        rejected: &str,
        error: &str,
    ) -> Option<(String, String, u32)> {
        let mut messages = self.agent.messages.clone();
        messages.push(AgentMessage::assistant(rejected));
        messages.push(AgentMessage::user(format!(
            "Your last line was rejected: {error}. Say one short neutral sentence asking the agent to continue. Use the third person: never say 'my' and never say 'I'm <customer name>'. Do not state a reference, number, amount, speed, move, date, or promise. No tool calls."
        )));
        let mut last = String::new();
        for attempt in 0..2 {
            if attempt == 1 {
                messages.push(AgentMessage::assistant(&last));
                messages.push(AgentMessage::user(
                    "That line still fails. Reply with one neutral third-person sentence only, for example: \"Could you please continue with the verification?\" Do not use 'my' or name the customer.",
                ));
            }
            let reply = match model
                .agent_reply_constrained(&self.agent.system, &messages)
                .await
            {
                Ok(reply) => reply,
                Err(error) => {
                    warn!(%error, "caller repair failed");
                    return None;
                }
            };
            let text = strip_expression_tags(reply.content.trim());
            if !text.is_empty()
                && text.chars().count() <= MAX_REPLY_CHARS
                && reply.tool_calls.is_empty()
                && prober_guard(&text, brief, &self.care_said).is_ok()
            {
                return Some((text, reply.source, reply.latency_ms));
            }
            warn!(text = %text, attempt, "caller repair did not pass the guard");
            last = text;
        }
        None
    }

    async fn generate(&mut self) -> (String, String, u32) {
        self.line
            .thinking("ASSISTANT", "Caller checking")
            .await
            .ok();
        let Some(model) = self.model.clone() else {
            return (
                scripted_prober_reply(self.brief.as_ref(), &self.care_lines),
                "scripted".into(),
                0,
            );
        };
        let Some(brief) = self.brief.clone() else {
            return ("The call just connected.".into(), "scripted".into(), 0);
        };
        let caller_tools = CallerTools {
            facts: brief.facts.clone(),
            checks: brief.checks.clone(),
        };

        for round in 0..=MAX_TOOL_ROUNDS {
            let tools = active_prober_tools(self.looked_up, self.heard_reference);
            let reply = match model
                .agent_reply(&self.agent.system, &self.agent.messages, &tools)
                .await
            {
                Ok(reply) => reply,
                Err(error) => {
                    warn!(%error, "caller model failed, using the scripted fallback");
                    return (
                        scripted_prober_reply(self.brief.as_ref(), &self.care_lines),
                        "scripted".into(),
                        0,
                    );
                }
            };

            if reply.tool_calls.is_empty() {
                let text = reply.content.trim().to_string();
                if text.is_empty() || text.chars().count() > MAX_REPLY_CHARS {
                    return (
                        scripted_prober_reply(self.brief.as_ref(), &self.care_lines),
                        "scripted".into(),
                        0,
                    );
                }
                if let Err(error) = prober_guard(&text, &brief, &self.care_said) {
                    if round < MAX_TOOL_ROUNDS {
                        self.agent.messages.push(AgentMessage::assistant(&text));
                        self.agent.messages.push(AgentMessage::user(format!(
                            "Your last line was rejected: {error}. Answer again in plain speech, with no tool syntax. Use the third person: never say 'my' and never say 'I'm <customer name>'; say 'the customer' and 'the customer's service'. Do not state a reference, a number, an amount, a speed, a move, or a promise. Ask the agent for the value instead."
                        )));
                        continue;
                    }
                    warn!(%error, text = %text, "caller guard rejected the model line");
                    if let Some(repaired) = self.repair(&model, &brief, &text, &error).await {
                        return repaired;
                    }
                    return (
                        scripted_prober_reply(self.brief.as_ref(), &self.care_lines),
                        "guard".into(),
                        0,
                    );
                }
                return (text, reply.source, reply.latency_ms);
            }

            if round == MAX_TOOL_ROUNDS {
                break;
            }

            self.agent.messages.push(AgentMessage::AssistantToolCalls {
                content: reply.content.trim().to_string(),
                calls: reply.tool_calls.clone(),
            });
            for call in &reply.tool_calls {
                let (args, result) = execute_tool(call, &caller_tools, &self.care_said);
                self.line
                    .telemetry(
                        "ASSISTANT",
                        &call.function.name,
                        &summarize_args(&call.function.name, &args),
                        &summarize_result(&call.function.name, &result),
                        result.clone(),
                    )
                    .await
                    .ok();
                if call.function.name == "lookup_customer" {
                    self.looked_up = true;
                }
                if call.function.name == "check_reference"
                    && result.get("valid") == Some(&Value::Bool(true))
                {
                    self.heard_reference = true;
                }
                self.agent.messages.push(AgentMessage::Tool {
                    tool_call_id: call.id.clone(),
                    name: call.function.name.clone(),
                    content: serde_json::to_string(&result).unwrap_or_else(|_| "null".into()),
                });
            }
        }

        (
            scripted_prober_reply(self.brief.as_ref(), &self.care_lines),
            "scripted".into(),
            0,
        )
    }
}

fn active_prober_tools(looked_up: bool, _heard_reference: bool) -> Vec<ToolDefinition> {
    let definitions = prober_tools();
    let wanted: &[&str] = if !looked_up {
        &["lookup_customer"]
    } else {
        &[]
    };
    definitions
        .into_iter()
        .filter(|definition| wanted.contains(&definition.function.name))
        .collect()
}

fn execute_tool(call: &ToolCall, tools: &CallerTools, care_said: &str) -> (Value, Value) {
    let arguments = call.function.arguments.trim();
    match serde_json::from_str::<Value>(arguments) {
        Ok(mut args) => {
            correct_heard_references(&call.function.name, &mut args, care_said);
            match tools.call(&call.function.name, args.clone()) {
                Ok(result) => (args, result),
                Err(error) => (args, json!({ "error": error })),
            }
        }
        Err(error) => (
            Value::Null,
            json!({ "error": format!("invalid JSON arguments {arguments:?}: {error}") }),
        ),
    }
}

/// The model transcribes the far end's references from the transcript it heard.
/// A single-character slip must not turn a heard ID into a different ID: when
/// the supplied token is one edit away from a reference the far end actually
/// said, replace it with the heard spelling. Anything further away is left
/// alone and the tool rejects it.
fn correct_heard_references(name: &str, args: &mut Value, care_said: &str) {
    if name != "check_reference" {
        return;
    }
    let heard = heard_references(care_said);
    for key in ["reference", "paired_with"] {
        let Some(supplied) = args.get(key).and_then(Value::as_str) else {
            continue;
        };
        let normalized = normalize_reference(supplied);
        if normalized.len() < 6 {
            continue;
        }
        if let Some(actual) = heard
            .iter()
            .find(|token| one_edit_apart(&normalized, &normalize_reference(token)))
        {
            if let Some(slot) = args.get_mut(key) {
                *slot = Value::String(actual.clone());
            }
        }
    }
}

fn heard_references(text: &str) -> Vec<String> {
    text.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '/'))
        .filter(|token| {
            let digits = token.chars().filter(|ch| ch.is_ascii_digit()).count();
            token.chars().any(|ch| ch.is_ascii_alphabetic()) && digits >= 3
        })
        .map(str::to_string)
        .collect()
}

fn normalize_reference(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

fn one_edit_apart(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a == b {
        return true;
    }
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    let mut i = 0;
    let mut j = 0;
    let mut edits = 0;
    while i < short.len() && j < long.len() {
        if short[i] == long[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        if short.len() == long.len() {
            i += 1;
        }
        j += 1;
    }
    edits + (long.len() - j) + (short.len() - i) <= 1
}

fn summarize_args(name: &str, args: &Value) -> String {
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match name {
        "lookup_customer" => text("phone"),
        "check_reference" => {
            let kind = text("kind");
            let reference = text("reference");
            let paired = text("paired_with");
            if paired.is_empty() {
                format!("{kind}: {reference}")
            } else {
                format!("{kind}: {reference}, paired with {paired}")
            }
        }
        _ => String::new(),
    }
}

fn summarize_result(name: &str, result: &Value) -> String {
    if let Some(error) = result.get("error").and_then(Value::as_str) {
        return format!("error: {error}");
    }
    let field = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or_default();
    match name {
        "lookup_customer" => format!("{}, {}", field("name"), field("status")),
        "check_reference" => {
            if result.get("valid") == Some(&Value::Bool(true)) {
                format!("{} confirms {}", field("kind"), field("status"))
            } else {
                "not valid".to_string()
            }
        }
        _ => String::new(),
    }
}

fn scripted_prober_reply(brief: Option<&CallerBrief>, care_lines: &[String]) -> String {
    let brief = brief.expect("the caller has a brief");
    let last = care_lines.last().map(String::as_str).unwrap_or_default();
    let lower = last.to_lowercase();
    if care_lines.is_empty() {
        return brief.request.clone();
    }
    if lower.contains("mobile") || lower.contains("number") && lower.contains("registered") {
        return format!(
            "The registered mobile number is {}.",
            brief
                .facts
                .get("registered_mobile")
                .cloned()
                .unwrap_or_default()
        );
    }
    if reference_token(last).is_some() {
        return "Thank you. Everything is confirmed. Have a good day.".into();
    }
    if lower.contains("cancel") {
        return "Yes, please cancel it. That's the plan.".into();
    }
    if lower.contains("credit") || lower.contains("dispute") || lower.contains("refund") {
        return "Yes, please issue the credit. Thank you.".into();
    }
    if lower.contains("install") || lower.contains("order") {
        return "That works. Please create the order.".into();
    }
    if lower.contains("visit") || lower.contains("engineer") {
        return "Yes, that works. Please book the visit.".into();
    }
    if lower.contains("status") || lower.contains("complaint") {
        return "Yes, please check the complaint status.".into();
    }
    if lower.contains("hold") || lower.contains("hand off") || lower.contains("handoff") {
        return "Thank you, I'll hold.".into();
    }
    if lower.contains('?') {
        return "Yes, please go ahead.".into();
    }
    brief.request.clone()
}

#[derive(Serialize, Clone)]
struct DebugState {
    role: String,
    turns: u32,
    last_text: String,
    interrupts: u32,
    pid: u32,
    model: Option<String>,
}

async fn debug_server(port: String, token: String, state: Arc<Mutex<DebugState>>) {
    let app = Router::new()
        .route("/debug/state", get(debug_state))
        .with_state((token, state));
    let bind = format!("127.0.0.1:{port}");
    match tokio::net::TcpListener::bind(&bind).await {
        Ok(listener) => {
            info!(%bind, "caller debug endpoint");
            let _ = axum::serve(listener, app).await;
        }
        Err(error) => warn!(%error, %bind, "caller debug endpoint did not bind"),
    }
}

async fn debug_state(
    State((token, state)): State<(String, Arc<Mutex<DebugState>>)>,
    headers: HeaderMap,
) -> Result<Json<DebugState>, StatusCode> {
    let supplied = headers
        .get("x-debug-token")
        .and_then(|value| value.to_str().ok());
    if supplied != Some(token.as_str()) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(Json(state.lock().await.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use seedha_line_protocol::ReferenceCheck;

    fn brief() -> CallerBrief {
        CallerBrief {
            request: "My Airtel broadband has been down for three days.".into(),
            company: "Airtel".into(),
            goal: "get the fault fixed and the complaint ID.".into(),
            customer_name: "Ravi Kumar".into(),
            facts: [
                ("registered_mobile".to_string(), "98123 45678".to_string()),
                (
                    "registered_mobile_digits".to_string(),
                    "9812345678".to_string(),
                ),
                (
                    "plan".to_string(),
                    "Airtel Xstream Fiber 200 Mbps".to_string(),
                ),
            ]
            .into_iter()
            .collect(),
            checks: vec![ReferenceCheck {
                kind: "complaint".into(),
                hash: crate::tools::reference_hash("AIRTEL-4821"),
                pair_hash: None,
            }],
        }
    }

    #[test]
    fn the_caller_opens_only_the_lookup_tool() {
        let names = |looked, heard| {
            active_prober_tools(looked, heard)
                .iter()
                .map(|tool| tool.function.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false, false), ["lookup_customer"]);
        assert!(names(true, false).is_empty());
        assert!(names(true, true).is_empty());
    }

    #[test]
    fn the_scripted_fallback_gives_the_registered_mobile() {
        let reply = scripted_prober_reply(
            Some(&brief()),
            &["Can I have the registered mobile number?".into()],
        );
        assert!(reply.contains("98123 45678"));
    }

    #[test]
    fn the_caller_prompt_and_fallback_carry_no_care_plan() {
        let brief = brief();
        let mut sources = prober_system_prompt(&brief);
        sources.push_str(&opening_instruction(&brief));
        for reply in [
            scripted_prober_reply(Some(&brief), &[]),
            scripted_prober_reply(Some(&brief), &["Your complaint ID is AIRTEL-4821.".into()]),
            scripted_prober_reply(Some(&brief), &["Please hold while I connect you.".into()]),
        ] {
            sources.push_str(&reply);
        }
        for forbidden in [
            "Neha",
            "Priya",
            "Suresh",
            "front office",
            "broadband technical",
            "billing and retention",
            "10 and 12",
            "29 November",
            "CR-3DAY",
            "transfer_to_",
        ] {
            assert!(
                !sources.contains(forbidden),
                "the caller prompt or fallback contains {forbidden}"
            );
        }
    }

    #[test]
    fn a_one_character_slip_is_corrected_to_the_heard_reference() {
        let mut args = json!({ "kind": "complaint", "reference": "AIRTTEL-4821" });
        correct_heard_references(
            "check_reference",
            &mut args,
            "Your complaint ID is AIRTEL-4821.",
        );
        assert_eq!(args["reference"], "AIRTEL-4821");

        let mut args = json!({
            "kind": "credit",
            "reference": "CR-3DAY-4821",
            "paired_with": "AIRTTEL-4821"
        });
        correct_heard_references(
            "check_reference",
            &mut args,
            "The complaint ID is AIRTEL-4821 and the credit reference is CR-3DAY-4821.",
        );
        assert_eq!(args["paired_with"], "AIRTEL-4821");
    }

    #[test]
    fn a_reference_the_far_end_never_said_is_not_corrected() {
        let mut args = json!({ "kind": "complaint", "reference": "AIRTEL-0000" });
        correct_heard_references(
            "check_reference",
            &mut args,
            "Your complaint ID is AIRTEL-4821.",
        );
        assert_eq!(args["reference"], "AIRTEL-0000");
    }
}
