mod guard;
mod model;
mod prompts;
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
    encode_audio, AgentCommand, AgentRole, LineEvent, RoleBrief, Speaker, ToolGate, ToolPlan,
    TurnContext,
};
use serde::Serialize;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, Mutex};
use tracing::{info, warn};

use crate::{
    guard::{care_guard, requires_ai_disclosure},
    model::{AgentMessage, ModelClient, ToolCall},
    prompts::{greeting_instruction, role_prompt},
    tools::{definition, DemoTools, ToolDefinition},
    tts::{estimate_ms, strip_expression_tags},
};

const MAX_TOOL_ROUNDS: usize = 6;
const MAX_REPLY_CHARS: usize = 400;
const MAX_TEXT_ACTIONS: usize = 3;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let line_url = std::env::var("LINE_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".into());
    let debug_port = std::env::var("CARE_DEBUG_PORT").unwrap_or_else(|_| "8092".into());
    let debug_token =
        std::env::var("CARE_DEBUG_TOKEN").unwrap_or_else(|_| "care-debug-token".into());
    let base_url =
        std::env::var("LLAMA_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:11435".to_string());
    let model_hint = std::env::var("LLAMA_MODEL").unwrap_or_default();

    let model = ModelClient::connect(&base_url, &model_hint).await;
    match &model {
        Some(model) => println!("seedha-care model: {}", model.name()),
        None => eprintln!(
            "seedha-care: llama.cpp unreachable at {base_url}, using the scripted fallback"
        ),
    }

    let debug = Arc::new(Mutex::new(DebugState {
        role: None,
        turns: 0,
        last_text: String::new(),
        tool_calls: 0,
        last_transfer: None,
        pid: std::process::id(),
        model: model.as_ref().map(|model| model.name().to_string()),
    }));
    let interrupts = Arc::new(AtomicU32::new(0));

    let token = match join(&line_url).await {
        Ok(token) => token,
        Err(error) => {
            eprintln!("seedha-care cannot join the line: {error}");
            std::process::exit(1);
        }
    };
    println!("seedha-care joined the line");

    let line = LineClient {
        base: line_url.trim_end_matches('/').to_string(),
        token,
        http: reqwest::Client::new(),
    };
    let (tx, mut rx) = mpsc::channel(64);
    tokio::spawn(read_events(line_url.clone(), line.token.clone(), tx));
    tokio::spawn(debug_server(debug_port, debug_token, debug.clone()));

    let mut runtime = Runtime {
        model,
        line,
        brief: None,
        agent: None,
        state: RoleState::default(),
        debug,
        interrupts,
    };

    while let Some(event) = rx.recv().await {
        match event {
            LineEvent::Connect { role, brief, .. } => {
                if let Err(error) = runtime.connect(role, &brief).await {
                    warn!(%error, "care connect failed");
                }
            }
            LineEvent::Transcript {
                speaker: Speaker::Caller,
                text,
                ..
            } => {
                runtime.hear(&text);
            }
            LineEvent::Turn { context, .. } => {
                if let Err(error) = runtime.turn(context).await {
                    warn!(%error, "care turn failed");
                }
            }
            LineEvent::Interrupt { reason, .. } => {
                runtime.interrupts.fetch_add(1, Ordering::SeqCst);
                if let Some(agent) = runtime.agent.as_mut() {
                    agent.messages.push(AgentMessage::user(
                        "The caller interrupted you mid-sentence. Stop and answer what they just said, briefly.",
                    ));
                }
                warn!(%reason, "care was interrupted");
            }
            LineEvent::Ended { reason, .. } => {
                info!(%reason, "care call ended");
                runtime.reset();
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
            .json(&json!({ "role": AgentRole::Care }))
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
            Ok(response) => last = format!("join returned {}", response.status()),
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
        final_segment: bool,
        source: &str,
        latency_ms: u32,
    ) -> Result<(), String> {
        let command = AgentCommand::Say {
            text: text.to_string(),
            audio_ms,
            audio_b64: audio.as_deref().map(encode_audio),
            final_segment,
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

    async fn transfer(&self, department: &str, reason: &str) -> Result<(), String> {
        let command = AgentCommand::Transfer {
            department: department.to_string(),
            reason: reason.to_string(),
        };
        self.post("transfer", &command).await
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

#[derive(Debug, Clone, Default)]
struct RoleState {
    mobile: Option<String>,
    agreed: bool,
    offer_made: bool,
    caller_lines: Vec<String>,
    done: BTreeSet<String>,
    spoken_references: BTreeSet<String>,
    spoken_facts: BTreeSet<String>,
    tool_results: Vec<String>,
    heard: String,
}

struct Runtime {
    model: Option<ModelClient>,
    line: LineClient,
    brief: Option<RoleBrief>,
    agent: Option<Agent>,
    state: RoleState,
    debug: Arc<Mutex<DebugState>>,
    interrupts: Arc<AtomicU32>,
}

impl Runtime {
    fn reset(&mut self) {
        self.brief = None;
        self.agent = None;
        self.state = RoleState::default();
    }

    async fn connect(&mut self, brief: RoleBrief, line_brief: &str) -> Result<(), String> {
        self.brief = Some(brief.clone());
        self.state = RoleState::default();
        self.state.heard = line_brief.to_string();
        let mut agent = Agent::new(role_prompt(&brief));
        agent
            .messages
            .push(AgentMessage::user(line_brief.to_string()));
        agent
            .messages
            .push(AgentMessage::user(greeting_instruction(&brief)));
        self.agent = Some(agent);
        self.debug.lock().await.role = Some(brief.key.clone());
        info!(
            role = %brief.key,
            reference_tools = ?brief.reference_tools,
            tools = ?brief.tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(),
            "care role brief"
        );

        self.greeting().await
    }

    fn hear(&mut self, text: &str) {
        let Some(brief) = self.brief.clone() else {
            return;
        };
        if let Some(agent) = self.agent.as_mut() {
            agent.messages.push(AgentMessage::user(text));
        }
        self.state.caller_lines.push(text.to_string());
        self.state.heard.push(' ');
        self.state.heard.push_str(text);

        let lower = text.to_lowercase();
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        if let Some(mobile_digits) = brief.facts.get("registered_mobile_digits") {
            if digits.contains(mobile_digits) {
                self.state.mobile = brief.facts.get("registered_mobile").cloned();
            }
        }
        if self.state.offer_made && agrees(&lower) {
            self.state.agreed = true;
        }
    }

    async fn greeting(&mut self) -> Result<(), String> {
        let brief = self.brief.clone().ok_or("no role")?;
        self.line
            .thinking(&brief.name, &format!("{} checking", brief.name))
            .await
            .ok();
        let Some(agent) = self.agent.as_ref() else {
            return Err("no agent".into());
        };
        let (text, source, latency) = match &self.model {
            Some(model) => match model.agent_reply(&agent.system, &agent.messages, &[]).await {
                Ok(reply)
                    if !reply.content.trim().is_empty()
                        && reply.content.chars().count() <= MAX_REPLY_CHARS
                        && (brief.human || requires_ai_disclosure(&reply.content)) =>
                {
                    (
                        strip_expression_tags(reply.content.trim()),
                        reply.source,
                        reply.latency_ms,
                    )
                }
                _ => (brief.greeting.clone(), "scripted".into(), 0),
            },
            None => (brief.greeting.clone(), "scripted".into(), 0),
        };
        if text.is_empty() {
            return Err("empty greeting".into());
        }
        self.say(&text, true, &source, latency).await
    }

    async fn say(
        &mut self,
        text: &str,
        final_segment: bool,
        source: &str,
        latency_ms: u32,
    ) -> Result<(), String> {
        let brief = self.brief.clone().ok_or("no role")?;
        let audio = tts::synthesize(text, &brief.voice).await;
        let ms = audio
            .as_ref()
            .map(|audio| audio.ms)
            .unwrap_or_else(|| estimate_ms(text));
        self.line
            .say(
                text,
                audio.map(|audio| audio.bytes),
                ms,
                final_segment,
                source,
                latency_ms,
            )
            .await?;
        if let Some(agent) = self.agent.as_mut() {
            agent.messages.push(AgentMessage::assistant(text));
        }
        let lower = text.to_lowercase();
        if text.contains('?')
            || lower.contains("shall i")
            || lower.contains("would you like")
            || lower.contains("does that work")
        {
            self.state.offer_made = true;
        }
        self.debug.lock().await.last_text = text.to_string();
        self.debug.lock().await.turns += 1;
        Ok(())
    }

    async fn turn(&mut self, _context: TurnContext) -> Result<(), String> {
        let brief = self.brief.clone().ok_or("no role")?;
        let (text, source, latency, transfer) = self.generate(&brief).await;
        let text = strip_expression_tags(&text);
        self.say(&text, true, &source, latency).await?;
        if let Some((department, reason)) = transfer {
            self.line.transfer(&department, &reason).await?;
            self.debug.lock().await.last_transfer = Some(department);
        }
        Ok(())
    }

    async fn generate(
        &mut self,
        brief: &RoleBrief,
    ) -> (String, String, u32, Option<(String, String)>) {
        self.line
            .thinking(&brief.name, &format!("{} checking", brief.name))
            .await
            .ok();
        let Some(model) = self.model.clone() else {
            return self.scripted_turn(brief).await;
        };

        let mut transfer = None;
        for round in 0..=MAX_TOOL_ROUNDS {
            let tools = active_tools(brief, &self.state);
            let Some(agent) = self.agent.as_ref() else {
                break;
            };
            let reply = match model
                .agent_reply(&agent.system, &agent.messages, &tools)
                .await
            {
                Ok(reply) => reply,
                Err(error) => {
                    warn!(%error, "care model failed, using the scripted fallback");
                    break;
                }
            };
            if reply.tool_calls.is_empty() {
                let text = reply.content.trim().to_string();
                if text.is_empty() || text.chars().count() > MAX_REPLY_CHARS {
                    break;
                }
                if transfer.is_none() {
                    if let Some(action) = self.apply_text_tools(brief, &text).await {
                        transfer = Some(action);
                    }
                }
                let pending = pending_references(brief, &self.state);
                if !pending.is_empty() {
                    info!(pending = ?pending, text = %text, "care reference check");
                }
                let missing = pending
                    .iter()
                    .filter(|(_, value)| !text.to_uppercase().contains(&value.to_uppercase()))
                    .cloned()
                    .collect::<Vec<_>>();
                let spoke_one = missing.len() < pending.len();
                if !missing.is_empty() && !spoke_one && round < MAX_TOOL_ROUNDS {
                    info!(missing = ?missing, "care reference retry");
                    if let Some(agent) = self.agent.as_mut() {
                        agent.messages.push(AgentMessage::assistant(&text));
                        agent.messages.push(AgentMessage::user(format!(
                            "The {} tool has returned. Give the exact reference {} now in one short sentence. Do not invent a different value.",
                            missing[0].0, missing[0].1
                        )));
                    }
                    continue;
                }
                if let Err(error) = care_guard(
                    &text,
                    brief,
                    &self.state.done,
                    &self.state.tool_results,
                    &self.state.heard,
                ) {
                    if round < MAX_TOOL_ROUNDS {
                        if let Some(agent) = self.agent.as_mut() {
                            agent.messages.push(AgentMessage::assistant(&text));
                            agent.messages.push(AgentMessage::user(format!(
                                "Your last line was rejected: {error}. Answer again in plain speech, using only the exact tool results and known facts, with no tool syntax, no invented reference, and no invented amount, speed, date, or window."
                            )));
                        }
                        continue;
                    }
                    warn!(%error, text = %text, "care guard rejected the model line");
                    break;
                }
                let lower = text.to_lowercase();
                if (closing_text(&lower) || transfer_text(&lower))
                    && round < MAX_TOOL_ROUNDS
                    && self.complete_missing_reference(brief).await
                {
                    if let Some(agent) = self.agent.as_mut() {
                        agent.messages.push(AgentMessage::assistant(&text));
                        agent.messages.push(AgentMessage::user(
                            "The plan still needs the reference the tool just returned. Give that exact reference in one short sentence now. Do not close yet.",
                        ));
                    }
                    continue;
                }
                mark_spoken(brief, &mut self.state, &text);
                return (text, reply.source, reply.latency_ms, transfer);
            }

            if round == MAX_TOOL_ROUNDS {
                break;
            }

            let calls = reply.tool_calls.clone();
            if let Some(agent) = self.agent.as_mut() {
                agent.messages.push(AgentMessage::AssistantToolCalls {
                    content: reply.content.trim().to_string(),
                    calls: calls.clone(),
                });
            }
            for call in &calls {
                let Some(plan) = brief
                    .tools
                    .iter()
                    .find(|plan| plan.name == call.function.name)
                else {
                    if let Some(agent) = self.agent.as_mut() {
                        push_tool_error(agent, call, "that tool is not part of this role");
                    }
                    continue;
                };
                if !gates_met(plan, &self.state) || self.state.done.contains(&plan.name) {
                    if let Some(agent) = self.agent.as_mut() {
                        push_tool_error(agent, call, "that tool is not available yet");
                    }
                    continue;
                }
                let (args, result) = self.execute_planned(brief, plan).await;
                info!(tool = %plan.name, result = %summarize_result(&plan.name, &result), "care model tool");
                self.line
                    .telemetry(
                        &brief.name.to_uppercase(),
                        &plan.name,
                        &summarize_args(&plan.name, &args),
                        &summarize_result(&plan.name, &result),
                        result.clone(),
                    )
                    .await
                    .ok();
                self.debug.lock().await.tool_calls += 1;
                if plan.name == "transfer" && result.get("error").is_none() {
                    transfer = Some((
                        result
                            .get("department")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        result
                            .get("reason")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    ));
                }
                if let Some(agent) = self.agent.as_mut() {
                    agent.messages.push(AgentMessage::Tool {
                        tool_call_id: call.id.clone(),
                        name: call.function.name.clone(),
                        content: serde_json::to_string(&result).unwrap_or_else(|_| "null".into()),
                    });
                }
            }
        }

        if let Some((fact, value)) = pending_references(brief, &self.state).first().cloned() {
            mark_spoken(brief, &mut self.state, &value);
            return (
                reference_fallback(&fact, &value),
                "scripted".into(),
                0,
                transfer,
            );
        }

        self.scripted_turn(brief).await
    }

    /// The 4B often speaks the action without a tool call. Execute the action
    /// from the line, but only when the plan's gate is met and the line names
    /// the action. The plan's arguments, never the model's, are authoritative.
    async fn apply_text_tools(
        &mut self,
        brief: &RoleBrief,
        text: &str,
    ) -> Option<(String, String)> {
        let lower = text.to_lowercase();
        let mut transfer = None;
        for _ in 0..MAX_TEXT_ACTIONS {
            let plan = brief
                .tools
                .iter()
                .filter(|plan| !self.state.done.contains(&plan.name))
                .filter(|plan| gates_met(plan, &self.state))
                .find(|plan| {
                    plan.say
                        .iter()
                        .any(|word| lower.contains(&word.to_lowercase()))
                })
                .cloned();
            let Some(plan) = plan else {
                break;
            };
            let (args, result) = self.execute_planned(brief, &plan).await;
            let failed = result.get("error").is_some();
            info!(tool = %plan.name, result = %summarize_result(&plan.name, &result), "care text action");
            self.line
                .telemetry(
                    &brief.name.to_uppercase(),
                    &plan.name,
                    &summarize_args(&plan.name, &args),
                    &summarize_result(&plan.name, &result),
                    result.clone(),
                )
                .await
                .ok();
            self.debug.lock().await.tool_calls += 1;
            if plan.name == "transfer" && !failed {
                transfer = Some((
                    result
                        .get("department")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    result
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                ));
            }
            if let Some(agent) = self.agent.as_mut() {
                agent.messages.push(AgentMessage::user(format!(
                    "Tool result {}: {}",
                    plan.name,
                    summarize_result(&plan.name, &result)
                )));
            }
            if failed {
                break;
            }
        }
        transfer
    }

    /// When the role is about to close and the plan still needs a reference,
    /// execute the plan's remaining reference tool and let the model speak the
    /// result. The tool is plan-owned; the line is still the model's.
    async fn complete_missing_reference(&mut self, brief: &RoleBrief) -> bool {
        for (fact, tool_name) in &brief.reference_tools {
            if self.state.done.contains(tool_name) {
                continue;
            }
            let Some(plan) = brief.tools.iter().find(|plan| &plan.name == tool_name) else {
                continue;
            };
            if !gates_met(plan, &self.state) {
                continue;
            }
            let (args, result) = self.execute_planned(brief, plan).await;
            if result.get("error").is_some() {
                continue;
            }
            info!(tool = %plan.name, fact = %fact, "care completed the plan reference tool");
            self.line
                .telemetry(
                    &brief.name.to_uppercase(),
                    &plan.name,
                    &summarize_args(&plan.name, &args),
                    &summarize_result(&plan.name, &result),
                    result.clone(),
                )
                .await
                .ok();
            self.debug.lock().await.tool_calls += 1;
            if let Some(agent) = self.agent.as_mut() {
                agent.messages.push(AgentMessage::user(format!(
                    "Tool result {}: {}",
                    plan.name,
                    summarize_result(&plan.name, &result)
                )));
            }
            return true;
        }
        false
    }

    async fn execute_planned(&mut self, brief: &RoleBrief, plan: &ToolPlan) -> (Value, Value) {
        let mut args = Map::new();
        for (key, value) in &plan.args {
            args.insert(key.clone(), Value::String(value.clone()));
        }
        if tool_needs_phone(&plan.name) {
            let phone = self
                .state
                .mobile
                .clone()
                .or_else(|| brief.facts.get("registered_mobile").cloned())
                .unwrap_or_default();
            args.insert("phone".into(), Value::String(phone));
        }
        if let Some(days) = args
            .get("days")
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<u64>().ok())
        {
            args.insert("days".into(), json!(days));
        }
        let args = Value::Object(args);
        let result = DemoTools {
            facts: brief.facts.clone(),
        }
        .call(&plan.name, args.clone())
        .unwrap_or_else(|error| json!({ "error": error }));
        if result.get("error").is_none() {
            self.state.done.insert(plan.name.clone());
            self.state.tool_results.push(result.to_string());
        }
        (args, result)
    }

    async fn scripted_turn(
        &mut self,
        brief: &RoleBrief,
    ) -> (String, String, u32, Option<(String, String)>) {
        let ready = brief
            .tools
            .iter()
            .filter(|plan| !self.state.done.contains(&plan.name))
            .filter(|plan| gates_met(plan, &self.state))
            .cloned()
            .collect::<Vec<_>>();

        if let Some(plan) = ready.first() {
            if plan.name == "transfer" {
                let department = plan.args.get("department").cloned().unwrap_or_default();
                let reason = plan.args.get("reason").cloned().unwrap_or_default();
                self.state.done.insert(plan.name.clone());
                return (
                    format!("I'll put you through to {department}. Please hold."),
                    "scripted".into(),
                    0,
                    Some((department, reason)),
                );
            }
            let (args, result) = self.execute_planned(brief, plan).await;
            let text = summarize_for_caller(&plan.name, &result);
            self.line
                .telemetry(
                    &brief.name.to_uppercase(),
                    &plan.name,
                    &summarize_args(&plan.name, &args),
                    &summarize_result(&plan.name, &result),
                    result.clone(),
                )
                .await
                .ok();
            self.debug.lock().await.tool_calls += 1;
            return (text, "scripted".into(), 0, None);
        }

        let needs_mobile = brief
            .tools
            .iter()
            .any(|plan| plan.requires.contains(&ToolGate::Mobile));
        if needs_mobile && self.state.mobile.is_none() {
            return (
                "Can I have the registered mobile number, please?".into(),
                "scripted".into(),
                0,
                None,
            );
        }
        let needs_agreement = brief
            .tools
            .iter()
            .any(|plan| plan.requires.contains(&ToolGate::Agreement));
        if needs_agreement && !self.state.agreed {
            return (
                "I can help with that. Shall I go ahead?".into(),
                "scripted".into(),
                0,
                None,
            );
        }
        (
            "Thank you. Is there anything else?".into(),
            "scripted".into(),
            0,
            None,
        )
    }
}

fn push_tool_error(agent: &mut Agent, call: &ToolCall, message: &str) {
    agent.messages.push(AgentMessage::Tool {
        tool_call_id: call.id.clone(),
        name: call.function.name.clone(),
        content: json!({ "error": message }).to_string(),
    });
}

fn gates_met(plan: &ToolPlan, state: &RoleState) -> bool {
    plan.requires.iter().all(|gate| gate_met(gate, state))
}

fn gate_met(gate: &ToolGate, state: &RoleState) -> bool {
    match gate {
        ToolGate::Always => true,
        ToolGate::Mobile => state.mobile.is_some(),
        ToolGate::Agreement => state.agreed,
        ToolGate::CallerTurn { min } => state.caller_lines.len() >= *min,
        ToolGate::After { tool } => state.done.contains(tool),
        ToolGate::CallerSays { words } => state.caller_lines.iter().any(|line| {
            let lower = line.to_lowercase();
            words
                .iter()
                .any(|word| lower.contains(&word.to_lowercase()))
        }),
        ToolGate::Spoken { fact } => state.spoken_facts.contains(fact),
    }
}

fn active_tools(brief: &RoleBrief, state: &RoleState) -> Vec<ToolDefinition> {
    brief
        .tools
        .iter()
        .filter(|plan| !state.done.contains(&plan.name))
        .filter(|plan| gates_met(plan, state))
        .filter_map(|plan| definition(&plan.name))
        .collect()
}

fn pending_references(brief: &RoleBrief, state: &RoleState) -> Vec<(String, String)> {
    brief
        .reference_tools
        .iter()
        .filter_map(|(fact, tool)| {
            if !state.done.contains(tool) {
                return None;
            }
            let value = brief.facts.get(fact)?;
            if value.is_empty() || state.spoken_references.contains(value) {
                return None;
            }
            Some((fact.clone(), value.clone()))
        })
        .collect()
}

fn mark_spoken(brief: &RoleBrief, state: &mut RoleState, text: &str) {
    let upper = text.to_uppercase();
    for fact in brief.reference_tools.keys() {
        let Some(value) = brief.facts.get(fact) else {
            continue;
        };
        if upper.contains(&value.to_uppercase()) {
            state.spoken_references.insert(value.clone());
            state.spoken_facts.insert(fact.clone());
        }
    }
}

fn reference_fallback(fact: &str, value: &str) -> String {
    match fact {
        "complaint_id" => format!("The complaint ID is {value}."),
        "credit_id" => format!("The credit reference is {value}."),
        "cancellation_id" => format!("The cancellation reference is {value}."),
        "order_id" => format!("The order ID is {value}."),
        "visit_id" => format!("The visit reference is {value}."),
        "address_id" => format!("The address reference is {value}."),
        "port_id" => format!("The porting reference is {value}."),
        "bill_id" => format!("The bill reference is {value}."),
        "ticket_id" => format!("The support reference is {value}."),
        "case_id" => format!("The case reference is {value}."),
        "plan_id" => format!("The plan change reference is {value}."),
        _ => format!("The {fact} is {value}."),
    }
}

fn tool_needs_phone(name: &str) -> bool {
    matches!(
        name,
        "lookup_account"
            | "run_line_test"
            | "run_speed_test"
            | "check_network_status"
            | "refresh_network_profile"
            | "run_data_speed_test"
            | "apply_data_fix"
            | "apply_speed_fix"
            | "create_complaint"
            | "issue_credit"
            | "cancel_service"
            | "create_order"
            | "check_complaint"
            | "check_order_status"
            | "update_address"
            | "request_port"
            | "send_duplicate_bill"
            | "reset_app_access"
            | "open_case"
            | "change_plan"
    )
}

fn closing_text(lower: &str) -> bool {
    [
        "anything else",
        "have a great day",
        "have a wonderful day",
        "you're welcome",
        "you are welcome",
        "thank you for calling",
        "take care",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

/// A 4B that announces a transfer without calling the outcome tool must still
/// produce the reference. The recovery runs on the announcement, not only on a
/// closing line, so the transfer gate can open.
fn transfer_text(lower: &str) -> bool {
    [
        "transfer",
        "put you through",
        "putting you through",
        "connect you to",
        "connecting you to",
        "send you to",
        "sending you to",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn agrees(text: &str) -> bool {
    [
        "yes",
        "works",
        "agree",
        "okay",
        "ok ",
        "sure",
        "go ahead",
        "please do",
        "please raise",
        "please book",
        "please cancel",
        "please issue",
        "please credit",
        "please proceed",
        "confirm",
        "proceed",
        "that's fine",
        "need to cancel",
        "want to cancel",
        "moving out",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

fn summarize_for_caller(name: &str, result: &Value) -> String {
    if let Some(error) = result.get("error").and_then(Value::as_str) {
        return format!("I couldn't complete that step: {error}.");
    }
    let field = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or_default();
    match name {
        "lookup_account" => "Thanks. I've pulled up the account.".into(),
        "run_line_test" => format!(
            "The line test shows {}. {}.",
            field("result"),
            field("diagnosis")
        ),
        "run_speed_test" => format!(
            "The speed test shows {} against the {} plan. {}.",
            field("speed_result"),
            field("plan_speed"),
            field("diagnosis")
        ),
        "check_network_status" => format!(
            "The network check shows {}. {}.",
            field("signal_result"),
            field("diagnosis")
        ),
        "refresh_network_profile" => format!(
            "The network profile is refreshed: {}. The fix reference is {}.",
            field("fix"),
            field("fix_id")
        ),
        "run_data_speed_test" => format!(
            "The data speed test shows {} against the {} plan. {}.",
            field("data_speed_result"),
            field("plan_data"),
            field("diagnosis")
        ),
        "apply_data_fix" => format!(
            "The data fix is applied: {}. The fix reference is {}.",
            field("fix"),
            field("fix_id")
        ),
        "apply_speed_fix" => format!(
            "The fix is applied: {}. The fix reference is {}.",
            field("fix"),
            field("fix_id")
        ),
        "create_complaint" => format!(
            "I've raised the complaint. The complaint ID is {}.",
            field("complaint_id")
        ),
        "book_visit" => format!(
            "The engineer is booked for {}, {}. The visit reference is {}.",
            field("date"),
            field("window"),
            field("visit_id")
        ),
        "issue_credit" => format!(
            "The credit is approved. The reference is {} for {}.",
            field("credit_id"),
            field("credit_amount")
        ),
        "cancel_service" => format!(
            "The cancellation is confirmed. The reference is {}. The final bill date is {}.",
            field("cancellation_id"),
            field("final_bill_date")
        ),
        "create_order" => format!(
            "The order is confirmed. The order ID is {}. Installation is on {}, {}.",
            field("order_id"),
            field("install_date"),
            field("install_window")
        ),
        "check_complaint" => format!(
            "The complaint {} is {}, resolved on {}.",
            field("complaint_id"),
            field("status"),
            field("resolved_on")
        ),
        _ => "Done.".into(),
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
        "lookup_account"
        | "run_line_test"
        | "run_speed_test"
        | "issue_credit"
        | "cancel_service"
        | "create_order"
        | "check_complaint"
        | "apply_speed_fix"
        | "check_network_status"
        | "refresh_network_profile"
        | "run_data_speed_test"
        | "apply_data_fix" => text("phone"),
        "create_complaint" => format!("{}, {}", text("phone"), text("issue")),
        "book_visit" => format!("{}, {}", text("date"), text("window")),
        "transfer" => text("department"),
        _ => String::new(),
    }
}

fn summarize_result(name: &str, result: &Value) -> String {
    if let Some(error) = result.get("error").and_then(Value::as_str) {
        return format!("error: {error}");
    }
    let field = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or_default();
    match name {
        "lookup_account" => format!("{}, {}, {}", field("name"), field("status"), field("plan")),
        "run_line_test" => format!("{}, {}", field("result"), field("diagnosis")),
        "run_speed_test" => format!(
            "{}, {}, {}",
            field("speed_result"),
            field("plan_speed"),
            field("diagnosis")
        ),
        "check_network_status" => {
            format!("{}, {}", field("signal_result"), field("diagnosis"))
        }
        "refresh_network_profile" => {
            format!("{}, {}, {}", field("fix_id"), field("fix"), field("status"))
        }
        "run_data_speed_test" => format!(
            "{}, {}, {}",
            field("data_speed_result"),
            field("plan_data"),
            field("diagnosis")
        ),
        "apply_data_fix" => {
            format!("{}, {}, {}", field("fix_id"), field("fix"), field("status"))
        }
        "apply_speed_fix" => format!("{}, {}, {}", field("fix_id"), field("fix"), field("status")),
        "create_complaint" => format!("{}, {}", field("complaint_id"), field("status")),
        "book_visit" => format!(
            "{}, {}, {}",
            field("visit_id"),
            field("date"),
            field("window")
        ),
        "issue_credit" => format!("{}, {}", field("credit_id"), field("credit_amount")),
        "cancel_service" => format!("{}, {}", field("cancellation_id"), field("final_bill_date")),
        "create_order" => format!(
            "{}, {}, {}, {}",
            field("order_id"),
            field("plan"),
            field("install_date"),
            field("install_window")
        ),
        "check_complaint" => format!("{}, {}", field("complaint_id"), field("status")),
        "check_order_status" => format!(
            "{}, {}, {}",
            field("order_id"),
            field("status"),
            field("install_date")
        ),
        "update_address" => format!("{}, {}", field("address_id"), field("effective_date")),
        "request_port" => format!("{}, {}", field("port_id"), field("port_date")),
        "send_duplicate_bill" => format!("{}, {}", field("bill_id"), field("bill_month")),
        "reset_app_access" => format!("{}, {}", field("ticket_id"), field("status")),
        "open_case" => format!(
            "{}, {}, {}",
            field("case_id"),
            field("status"),
            field("next_step")
        ),
        "change_plan" => format!(
            "{}, {}, {}",
            field("plan_id"),
            field("new_plan"),
            field("effective_date")
        ),
        "transfer" => format!("{}, {}", field("status"), field("department")),
        _ => String::new(),
    }
}

#[derive(Serialize, Clone)]
struct DebugState {
    role: Option<String>,
    turns: u32,
    last_text: String,
    tool_calls: u32,
    last_transfer: Option<String>,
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
            info!(%bind, "care debug endpoint");
            let _ = axum::serve(listener, app).await;
        }
        Err(error) => warn!(%error, %bind, "care debug endpoint did not bind"),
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

    fn tool(name: &str, requires: Vec<ToolGate>) -> ToolPlan {
        ToolPlan {
            name: name.into(),
            requires,
            args: Default::default(),
            say: vec![name.into()],
        }
    }

    #[test]
    fn a_transfer_announcement_triggers_the_reference_recovery() {
        assert!(transfer_text(
            "I'm transferring you to billing for the credit note."
        ));
        assert!(transfer_text("Let me put you through to billing."));
        assert!(!transfer_text("Have a great day."));
        assert!(!closing_text("I'm transferring you to billing."));
    }

    #[test]
    fn a_spoken_gate_waits_for_the_reference() {
        let plan = tool(
            "transfer",
            vec![ToolGate::Spoken {
                fact: "complaint_id".into(),
            }],
        );
        let mut state = RoleState::default();
        assert!(!gates_met(&plan, &state));
        state.spoken_facts.insert("complaint_id".into());
        assert!(gates_met(&plan, &state));
    }

    fn brief() -> RoleBrief {
        RoleBrief {
            key: "technical".into(),
            name: "Priya".into(),
            department: "Airtel broadband technical".into(),
            voice: "priya".into(),
            human: false,
            persona: "a technical agent".into(),
            task: "Fix the line.".into(),
            greeting: "Hello.".into(),
            tools: vec![
                tool("lookup_account", vec![ToolGate::Mobile]),
                tool(
                    "run_line_test",
                    vec![ToolGate::After {
                        tool: "lookup_account".into(),
                    }],
                ),
                tool(
                    "create_complaint",
                    vec![
                        ToolGate::After {
                            tool: "run_line_test".into(),
                        },
                        ToolGate::Agreement,
                    ],
                ),
                tool(
                    "book_visit",
                    vec![
                        ToolGate::After {
                            tool: "create_complaint".into(),
                        },
                        ToolGate::Agreement,
                    ],
                ),
                tool(
                    "transfer",
                    vec![
                        ToolGate::After {
                            tool: "book_visit".into(),
                        },
                        ToolGate::CallerSays {
                            words: vec!["credit".into()],
                        },
                    ],
                ),
            ],
            facts: [
                ("registered_mobile".to_string(), "98123 45678".to_string()),
                (
                    "registered_mobile_digits".to_string(),
                    "9812345678".to_string(),
                ),
            ]
            .into_iter()
            .collect(),
            reference_tools: Default::default(),
            transfer_to: None,
            wait_s: 0,
        }
    }

    fn names(brief: &RoleBrief, state: &RoleState) -> Vec<String> {
        active_tools(brief, state)
            .iter()
            .map(|tool| tool.function.name.to_string())
            .collect()
    }

    #[test]
    fn the_technical_tools_follow_the_mobile_and_the_visit() {
        let brief = brief();
        let mut state = RoleState::default();
        assert!(names(&brief, &state).is_empty());

        state.mobile = Some("98123 45678".into());
        assert_eq!(names(&brief, &state), ["lookup_account"]);
        state.done.insert("lookup_account".into());
        assert_eq!(names(&brief, &state), ["run_line_test"]);
        state.done.insert("run_line_test".into());
        assert!(names(&brief, &state).is_empty());
        state.agreed = true;
        assert_eq!(names(&brief, &state), ["create_complaint"]);
        state.done.insert("create_complaint".into());
        assert_eq!(names(&brief, &state), ["book_visit"]);
        state.done.insert("book_visit".into());
        assert!(names(&brief, &state).is_empty());
        state.caller_lines.push("Please issue the credit.".into());
        assert_eq!(names(&brief, &state), ["transfer"]);
    }

    #[test]
    fn the_caller_turn_gate_counts_the_conversation() {
        let brief = RoleBrief {
            tools: vec![tool("transfer", vec![ToolGate::CallerTurn { min: 1 }])],
            ..brief()
        };
        let mut state = RoleState::default();
        assert!(names(&brief, &state).is_empty());
        state.caller_lines.push("My broadband is down.".into());
        assert_eq!(names(&brief, &state), ["transfer"]);
    }

    #[test]
    fn a_reference_is_pending_until_it_is_spoken() {
        let mut brief = brief();
        brief
            .reference_tools
            .insert("cancellation_id".into(), "cancel_service".into());
        brief
            .facts
            .insert("cancellation_id".into(), "CANCEL-7788".into());
        let mut state = RoleState::default();
        assert!(pending_references(&brief, &state).is_empty());
        state.done.insert("cancel_service".into());
        assert_eq!(
            pending_references(&brief, &state),
            [("cancellation_id".to_string(), "CANCEL-7788".to_string())]
        );
        mark_spoken(
            &brief,
            &mut state,
            "The cancellation reference is CANCEL-7788.",
        );
        assert!(pending_references(&brief, &state).is_empty());
    }

    #[test]
    fn the_scripted_summary_names_the_plan_reference() {
        let text = summarize_for_caller(
            "cancel_service",
            &json!({
                "cancellation_id": "CANCEL-7788",
                "final_bill_date": "15 December 2026",
            }),
        );
        assert!(text.contains("CANCEL-7788"));
        assert!(text.contains("15 December 2026"));
    }

    #[test]
    fn a_yes_agrees_only_after_an_offer_in_the_runtime() {
        assert!(agrees("yes, that works"));
        assert!(agrees("please go ahead"));
        assert!(agrees("I'm moving out and need to cancel my service"));
        assert!(!agrees("what is the complaint id"));
    }
}
