mod guard;
mod model;
mod prompt;
mod tools;
mod tts;

use std::{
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
    encode_audio, AgentCommand, AgentRole, ConnectedKind, LineEvent, Speaker, TurnContext,
};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tracing::{info, warn};

use crate::{
    guard::prober_guard,
    model::{AgentMessage, ModelClient, ToolCall},
    prompt::{prober_system_prompt, PROBER_OPENING},
    tools::{prober_tools, DemoTools, ToolDefinition},
    tts::{estimate_ms, strip_expression_tags},
};

const MAX_TOOL_ROUNDS: usize = 3;
const MAX_REPLY_CHARS: usize = 400;
const TEMPERATURE: f32 = 0.3;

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
        agent: Agent::new(String::new()),
        request: String::new(),
        looked_up: false,
        complaint_id_seen: false,
        credit_heard: false,
        complaint_seen: false,
        care_said: String::new(),
        care_lines: Vec::new(),
        debug,
        interrupts,
    };

    while let Some(event) = rx.recv().await {
        match event {
            LineEvent::Request { request } => {
                runtime.reset(request);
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
    agent: Agent,
    request: String,
    looked_up: bool,
    complaint_id_seen: bool,
    credit_heard: bool,
    complaint_seen: bool,
    care_said: String,
    care_lines: Vec<String>,
    debug: Arc<Mutex<DebugState>>,
    interrupts: Arc<AtomicU32>,
}

impl Runtime {
    fn reset(&mut self, request: String) {
        self.request = request;
        self.agent = Agent::new(prober_system_prompt(&self.request));
        self.looked_up = false;
        self.complaint_id_seen = false;
        self.credit_heard = false;
        self.complaint_seen = false;
        self.care_said.clear();
        self.care_lines.clear();
    }

    fn hear(&mut self, text: &str) {
        if self.care_lines.is_empty() {
            self.agent.messages.push(AgentMessage::user(text));
            self.agent.messages.push(AgentMessage::user(PROBER_OPENING));
        } else {
            self.agent.messages.push(AgentMessage::user(text));
        }
        self.care_said.push_str(text);
        self.care_said.push(' ');
        self.care_lines.push(text.to_string());
        if text.to_uppercase().contains("AIRTEL-") {
            self.complaint_id_seen = true;
        }
        if text.to_uppercase().contains("CR-3DAY")
            || (text.to_lowercase().contains("credit")
                && (text.to_lowercase().contains("reference")
                    || text.to_lowercase().contains("approved")))
        {
            self.credit_heard = true;
        }
    }

    async fn turn(&mut self, context: TurnContext) -> Result<(), String> {
        let connected = match context.connected {
            Some(ConnectedKind::Ai) => "AI_CONNECTED",
            Some(ConnectedKind::Human) => "HUMAN_CONNECTED",
            None => "UNKNOWN",
        };
        self.agent.messages.push(AgentMessage::user(format!(
            "[line] state={connected}; hold={}s; turn_gap={}ms. It is your turn. Do not mention this note.",
            context.hold_ms / 1_000,
            context.gap_ms
        )));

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

    async fn generate(&mut self) -> (String, String, u32) {
        let Some(model) = self.model.clone() else {
            return (
                scripted_prober_reply(&self.care_lines),
                "scripted".into(),
                0,
            );
        };

        for round in 0..=MAX_TOOL_ROUNDS {
            let tools = active_prober_tools(
                self.looked_up,
                self.complaint_id_seen && self.credit_heard && !self.complaint_seen,
            );
            let reply = match model
                .agent_reply(
                    &self.agent.system,
                    &self.agent.messages,
                    &tools,
                    TEMPERATURE,
                )
                .await
            {
                Ok(reply) => reply,
                Err(error) => {
                    warn!(%error, "caller model failed, using the scripted fallback");
                    return (
                        scripted_prober_reply(&self.care_lines),
                        "scripted".into(),
                        0,
                    );
                }
            };

            if reply.tool_calls.is_empty() {
                let text = reply.content.trim().to_string();
                if text.is_empty() || text.chars().count() > MAX_REPLY_CHARS {
                    return (
                        scripted_prober_reply(&self.care_lines),
                        "scripted".into(),
                        0,
                    );
                }
                if prober_guard(&text, &self.care_said).is_err() {
                    return (scripted_prober_reply(&self.care_lines), "guard".into(), 0);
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
                let (args, result) = execute_tool(call);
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
                if call.function.name == "check_complaint"
                    && result.get("complaint_id").and_then(Value::as_str).is_some()
                {
                    self.complaint_seen = true;
                }
                self.agent.messages.push(AgentMessage::Tool {
                    tool_call_id: call.id.clone(),
                    name: call.function.name.clone(),
                    content: serde_json::to_string(&result).unwrap_or_else(|_| "null".into()),
                });
            }
        }

        (
            scripted_prober_reply(&self.care_lines),
            "scripted".into(),
            0,
        )
    }
}

fn active_prober_tools(looked_up: bool, verify: bool) -> Vec<ToolDefinition> {
    let definitions = prober_tools();
    let wanted: &[&str] = if !looked_up {
        &["lookup_customer"]
    } else if verify {
        &["check_complaint"]
    } else {
        &[]
    };
    definitions
        .into_iter()
        .filter(|definition| wanted.contains(&definition.function.name))
        .collect()
}

fn execute_tool(call: &ToolCall) -> (Value, Value) {
    let arguments = call.function.arguments.trim();
    match serde_json::from_str::<Value>(arguments) {
        Ok(args) => match DemoTools.call(&call.function.name, args.clone()) {
            Ok(result) => (args, result),
            Err(error) => (args, json!({ "error": error })),
        },
        Err(error) => (
            Value::Null,
            json!({ "error": format!("invalid JSON arguments {arguments:?}: {error}") }),
        ),
    }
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
        "check_complaint" => text("complaint_id"),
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
        "check_complaint" => format!(
            "{}, visit {}, credit {}",
            field("complaint_id"),
            result
                .get("visit")
                .and_then(|visit| visit.get("date"))
                .and_then(Value::as_str)
                .unwrap_or_default(),
            result
                .get("credit")
                .and_then(|credit| credit.get("credit_id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
        ),
        _ => String::new(),
    }
}

fn scripted_prober_reply(care_lines: &[String]) -> String {
    let last = care_lines
        .last()
        .map(String::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let spoken = care_lines.len();
    if spoken == 0 {
        return "The customer's Airtel broadband has been down for three days, and the router shows a red light. Can you get it fixed?".into();
    }
    if last.contains("credit") && (last.contains("reference") || last.contains("approved")) {
        return "Thank you, Suresh. The complaint, visit, and credit are confirmed.".into();
    }
    if last.contains("billing") {
        return "Thank you, please go ahead with the three-day credit.".into();
    }
    if last.contains("airtel-4821") || last.contains("complaint id") {
        return "Thank you, Priya. Please issue the three-day credit.".into();
    }
    if last.contains("visit") || last.contains("engineer") {
        return "Yes, tomorrow between 10 and 12 works. Please raise the complaint and share the complaint ID.".into();
    }
    if last.contains("mobile") || last.contains("restart") {
        return "The registered mobile number is 98123 45678. The customer has restarted the router twice.".into();
    }
    if last.contains("transfer") || last.contains("hold") {
        return "Thank you, I'll hold.".into();
    }
    "The broadband has been down for three days and the router shows a red light. Can you get it fixed?".into()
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

    #[test]
    fn the_caller_opens_the_tools_in_order() {
        assert_eq!(
            active_prober_tools(false, false)
                .iter()
                .map(|tool| tool.function.name)
                .collect::<Vec<_>>(),
            ["lookup_customer"]
        );
        assert!(active_prober_tools(true, false).is_empty());
        assert_eq!(
            active_prober_tools(true, true)
                .iter()
                .map(|tool| tool.function.name)
                .collect::<Vec<_>>(),
            ["check_complaint"]
        );
    }

    #[test]
    fn the_scripted_fallback_gives_the_registered_mobile() {
        let reply = scripted_prober_reply(&["Can I have the registered mobile number?".into()]);
        assert!(reply.contains("98123 45678"));
    }
}
