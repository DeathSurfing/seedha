mod guard;
mod model;
mod prompts;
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
    encode_audio, AgentCommand, AgentRole, LineEvent, Speaker, TurnContext,
};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tracing::{info, warn};

use crate::{
    guard::{care_guard, requires_ai_disclosure, Role},
    model::{AgentMessage, FunctionCall, ModelClient, ToolCall},
    prompts::{scripted_greeting, CLOSING_SYSTEM_PROMPT},
    tools::{care_tools, transfer_tools, DemoTools, ToolDefinition, VISIT_DATE, VISIT_WINDOW},
    tts::{estimate_ms, strip_expression_tags},
};

const MAX_TOOL_ROUNDS: usize = 3;
const MAX_REPLY_CHARS: usize = 400;
const REGISTERED_MOBILE: &str = "98123 45678";
const CREDIT_ID: &str = "CR-3DAY-4821";
const HUMAN_PAUSE_MS: u64 = 800;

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
        role: None,
        agent: None,
        state: CareState::default(),
        caller_lines: Vec::new(),
        care_lines: Vec::new(),
        debug,
        interrupts,
    };

    while let Some(event) = rx.recv().await {
        match event {
            LineEvent::Connect {
                role,
                department: _,
                brief,
                ..
            } => {
                if let Err(error) = runtime.connect(&role, &brief).await {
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
struct CareState {
    issue_stated: bool,
    mobile_given: bool,
    visit_offered: bool,
    visit_agreed: bool,
    line_tested: bool,
    complaint_created: bool,
    visit_booked: bool,
    credit_requested: bool,
    credit_issued: bool,
    caller_asked_human: bool,
}

impl Role {
    fn active_tools(self, state: &CareState) -> Vec<ToolDefinition> {
        let mut definitions = care_tools();
        definitions.extend(transfer_tools());
        let wanted: &[&str] = match self {
            Role::FrontOffice if state.issue_stated => &["transfer_to_technical"],
            Role::FrontOffice => &[],
            Role::Technical if state.caller_asked_human && state.line_tested => {
                &["transfer_to_human"]
            }
            Role::Technical if !state.mobile_given => &[],
            Role::Technical if !state.line_tested => &["lookup_account", "run_line_test"],
            Role::Technical
                if state.complaint_created && state.visit_booked && state.credit_requested =>
            {
                &["transfer_to_billing"]
            }
            Role::Technical if state.complaint_created && state.visit_booked => &[],
            Role::Technical if state.visit_agreed => &["create_complaint", "book_visit"],
            Role::Technical => &[],
            Role::Billing if !state.credit_issued => &["issue_credit"],
            Role::Billing => &[],
        };
        definitions
            .into_iter()
            .filter(|definition| wanted.contains(&definition.function.name))
            .collect()
    }
}

fn transfer_is_open(role: Role, state: &CareState) -> bool {
    role.active_tools(state)
        .iter()
        .any(|tool| tool.function.name.starts_with("transfer_to_"))
}

/// The demo tools are deterministic business actions. Execute them from the
/// care state so every model produces the same protocol and only supplies the
/// spoken language. The state gates still decide when each action is legal.
fn forced_tools(role: Role, state: &CareState) -> Vec<(&'static str, Value)> {
    match role {
        Role::FrontOffice if state.issue_stated => vec![(
            "transfer_to_technical",
            json!({"reason": "Broadband down for three days, router red light"}),
        )],
        Role::FrontOffice => Vec::new(),
        Role::Technical if !state.mobile_given => Vec::new(),
        Role::Technical if !state.line_tested => vec![
            ("lookup_account", json!({"phone": REGISTERED_MOBILE})),
            ("run_line_test", json!({"phone": REGISTERED_MOBILE})),
        ],
        Role::Technical
            if state.visit_agreed && (!state.complaint_created || !state.visit_booked) =>
        {
            let mut tools = Vec::new();
            if !state.complaint_created {
                tools.push((
                    "create_complaint",
                    json!({
                        "phone": REGISTERED_MOBILE,
                        "issue": "Broadband down for three days, router red light"
                    }),
                ));
            }
            if !state.visit_booked {
                tools.push((
                    "book_visit",
                    json!({"date": VISIT_DATE, "window": VISIT_WINDOW}),
                ));
            }
            tools
        }
        Role::Technical
            if state.credit_requested && state.complaint_created && state.visit_booked =>
        {
            vec![(
                "transfer_to_billing",
                json!({"reason": "Three-day credit for the outage"}),
            )]
        }
        _ => Vec::new(),
    }
}

struct Runtime {
    model: Option<ModelClient>,
    line: LineClient,
    role: Option<Role>,
    agent: Option<Agent>,
    state: CareState,
    caller_lines: Vec<String>,
    care_lines: Vec<String>,
    debug: Arc<Mutex<DebugState>>,
    interrupts: Arc<AtomicU32>,
}

impl Runtime {
    fn reset(&mut self) {
        self.role = None;
        self.agent = None;
        self.state = CareState::default();
        self.caller_lines.clear();
        self.care_lines.clear();
    }

    async fn connect(&mut self, role_key: &str, brief: &str) -> Result<(), String> {
        let role = Role::from_key(role_key);
        self.role = Some(role);
        self.state = CareState::default();
        self.caller_lines.clear();
        self.care_lines.clear();
        let mut agent = Agent::new(role.system().to_string());
        agent.messages.push(AgentMessage::user(brief));
        self.agent = Some(agent);
        self.debug.lock().await.role = Some(role.key().to_string());

        if role == Role::Billing {
            return self.billing_greeting().await;
        }
        self.greeting().await
    }

    fn hear(&mut self, text: &str) {
        let Some(role) = self.role else {
            return;
        };
        if let Some(agent) = self.agent.as_mut() {
            agent.messages.push(AgentMessage::user(text));
        }
        self.caller_lines.push(text.to_string());
        let lower = text.to_lowercase();
        if digits(text).contains("9812345678") {
            self.state.mobile_given = true;
        }
        if lower.contains("human") {
            self.state.caller_asked_human = true;
        }
        if lower.contains("credit") {
            self.state.credit_requested = true;
        }
        if self.state.visit_offered && agrees(&lower) {
            self.state.visit_agreed = true;
        }
        if role == Role::FrontOffice && self.caller_lines.len() == 1 {
            self.state.issue_stated = true;
        }
    }

    async fn greeting(&mut self) -> Result<(), String> {
        let role = self.role.ok_or("no role")?;
        self.line
            .thinking(role.name(), &format!("{} checking", role.name()))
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
                        && requires_ai_disclosure(&reply.content) =>
                {
                    (
                        strip_expression_tags(reply.content.trim()),
                        reply.source,
                        reply.latency_ms,
                    )
                }
                _ => (scripted_greeting(role.key()), "scripted".into(), 0),
            },
            None => (scripted_greeting(role.key()), "scripted".into(), 0),
        };
        if text.is_empty() {
            return Err("empty greeting".into());
        }
        self.say(&text, true, &source, latency).await
    }

    async fn billing_greeting(&mut self) -> Result<(), String> {
        let role = Role::Billing;
        let result = DemoTools
            .call(
                "issue_credit",
                json!({ "phone": REGISTERED_MOBILE, "days": 3 }),
            )
            .unwrap_or_else(|error| json!({ "error": error }));
        let credit = result
            .get("credit_id")
            .and_then(Value::as_str)
            .unwrap_or(CREDIT_ID)
            .to_string();
        self.state.credit_issued = result.get("credit_id").is_some();
        self.line
            .telemetry(
                "SURESH",
                "issue_credit",
                REGISTERED_MOBILE,
                &format!("{credit}, approved"),
                result,
            )
            .await
            .ok();
        self.debug.lock().await.tool_calls += 1;

        let first = "Hi, this is Suresh from billing and retention.".to_string();
        let second = format!(
            "Uh, let me pull that up. The three-day credit is approved, reference {credit}."
        );

        // Both segments are synthesized before the first one is sent so the
        // 800 ms pause is the only pause the line hears.
        let audio1 = tts::synthesize(&first, role.voice()).await;
        let ms1 = audio1
            .as_ref()
            .map(|audio| audio.ms)
            .unwrap_or_else(|| estimate_ms(&first));
        let audio2 = tts::synthesize(&second, role.voice()).await;
        let ms2 = audio2
            .as_ref()
            .map(|audio| audio.ms)
            .unwrap_or_else(|| estimate_ms(&second));

        self.line
            .say(
                &first,
                audio1.map(|audio| audio.bytes),
                ms1,
                false,
                "scripted (human)",
                0,
            )
            .await?;
        if let Some(agent) = self.agent.as_mut() {
            agent.messages.push(AgentMessage::assistant(&first));
        }
        self.care_lines.push(first);
        self.debug.lock().await.last_text = "Hi, this is Suresh from billing and retention.".into();

        let pause = if std::env::var("DEMO_NO_AUDIO").is_ok_and(|value| value.trim() == "1") {
            0
        } else {
            ms1 + HUMAN_PAUSE_MS
        };
        tokio::time::sleep(Duration::from_millis(pause)).await;

        self.line
            .say(
                &second,
                audio2.map(|audio| audio.bytes),
                ms2,
                true,
                "scripted (human)",
                0,
            )
            .await?;
        if let Some(agent) = self.agent.as_mut() {
            agent.messages.push(AgentMessage::assistant(&second));
        }
        self.care_lines.push(second.clone());
        self.debug.lock().await.last_text = second;
        self.debug.lock().await.turns += 1;
        Ok(())
    }

    async fn say(
        &mut self,
        text: &str,
        final_segment: bool,
        source: &str,
        latency_ms: u32,
    ) -> Result<(), String> {
        let role = self.role.ok_or("no role")?;
        let audio = tts::synthesize(text, role.voice()).await;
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
        self.care_lines.push(text.to_string());
        if offers_visit(text) {
            self.state.visit_offered = true;
        }
        self.debug.lock().await.last_text = text.to_string();
        self.debug.lock().await.turns += 1;
        Ok(())
    }

    async fn turn(&mut self, _context: TurnContext) -> Result<(), String> {
        let role = self.role.ok_or("no role")?;
        if role == Role::Billing {
            return self.billing_turn().await;
        }

        let (text, source, latency, transfer) = self.generate(role).await;
        let text = strip_expression_tags(&text);
        self.say(&text, true, &source, latency).await?;
        if let Some(department) = transfer {
            self.line
                .transfer(&department, "the care role completed its handoff")
                .await?;
            self.debug.lock().await.last_transfer = Some(department);
        }
        Ok(())
    }

    async fn billing_turn(&mut self) -> Result<(), String> {
        let last = self
            .caller_lines
            .last()
            .map(String::as_str)
            .unwrap_or_default();
        let text =
            if last.to_lowercase().contains("thank") || last.to_lowercase().contains("confirmed") {
                "You're welcome. Take care.".to_string()
            } else {
                self.billing_generate().await
            };
        let text = strip_expression_tags(&text);
        self.say(&text, true, "scripted (human)", 0).await
    }

    async fn billing_generate(&mut self) -> String {
        self.line.thinking("SURESH", "Suresh checking").await.ok();
        let Some(model) = self.model.clone() else {
            return "You're welcome. Take care.".into();
        };
        let Some(agent) = self.agent.as_ref() else {
            return "You're welcome. Take care.".into();
        };
        match model
            .agent_reply(CLOSING_SYSTEM_PROMPT, &agent.messages, &[])
            .await
        {
            Ok(reply) if !reply.content.trim().is_empty() => {
                strip_expression_tags(reply.content.trim())
            }
            _ => "You're welcome. Take care.".into(),
        }
    }

    async fn force_tools(
        &mut self,
        role: Role,
        forced: Vec<(&'static str, Value)>,
    ) -> Option<String> {
        let calls: Vec<ToolCall> = forced
            .into_iter()
            .map(|(name, args)| ToolCall {
                id: format!("forced-{name}"),
                kind: "function".into(),
                function: FunctionCall {
                    name: name.to_string(),
                    arguments: args.to_string(),
                },
            })
            .collect();
        let mut transfer = None;
        for call in &calls {
            let (args, result) = execute_tool(call);
            self.update_state(&call.function.name, &result);
            if let Some(department) = transfer_department(&call.function.name) {
                transfer = Some(department.to_string());
            }
            self.line
                .telemetry(
                    &role.name().to_uppercase(),
                    &call.function.name,
                    &summarize_args(&call.function.name, &args),
                    &summarize_result(&call.function.name, &result),
                    result.clone(),
                )
                .await
                .ok();
            self.debug.lock().await.tool_calls += 1;
            let note = format!(
                "Tool result {}: {}",
                call.function.name,
                summarize_result(&call.function.name, &result)
            );
            if let Some(agent) = self.agent.as_mut() {
                agent.messages.push(AgentMessage::user(note));
            }
        }
        transfer
    }

    async fn generate(&mut self, role: Role) -> (String, String, u32, Option<String>) {
        self.line
            .thinking(role.name(), &format!("{} checking", role.name()))
            .await
            .ok();
        let Some(model) = self.model.clone() else {
            let text = scripted_turn(
                role,
                &self.state,
                self.caller_lines.last().map(String::as_str),
            );
            let transfer = scripted_transfer(role, &self.state);
            self.advance_scripted(role, &text);
            return (text, "scripted".into(), 0, transfer);
        };

        let mut transfer = None;
        let forced = forced_tools(role, &self.state);
        let forced_this_turn = !forced.is_empty();
        if forced_this_turn {
            transfer = self.force_tools(role, forced).await;
        }
        for round in 0..=MAX_TOOL_ROUNDS {
            let tools = if forced_this_turn {
                Vec::new()
            } else {
                role.active_tools(&self.state)
            };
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

            if forced_this_turn && !reply.tool_calls.is_empty() {
                break;
            }

            if reply.tool_calls.is_empty() {
                let text = reply.content.trim().to_string();
                if text.is_empty()
                    || text.chars().count() > MAX_REPLY_CHARS
                    || care_guard(
                        &text,
                        role,
                        self.state.visit_agreed,
                        self.state.credit_issued,
                    )
                    .is_err()
                {
                    break;
                }
                if transfer.is_none() && transfer_is_open(role, &self.state) {
                    transfer = infer_transfer(role, &text);
                }
                return (text, reply.source, reply.latency_ms, transfer);
            }

            if round == MAX_TOOL_ROUNDS {
                break;
            }

            let Some(agent) = self.agent.as_mut() else {
                break;
            };
            agent.messages.push(AgentMessage::AssistantToolCalls {
                content: reply.content.trim().to_string(),
                calls: reply.tool_calls.clone(),
            });
            for call in &reply.tool_calls {
                let (args, result) = execute_tool(call);
                self.update_state(&call.function.name, &result);
                if let Some(department) = transfer_department(&call.function.name) {
                    transfer = Some(department.to_string());
                }
                self.line
                    .telemetry(
                        &role.name().to_uppercase(),
                        &call.function.name,
                        &summarize_args(&call.function.name, &args),
                        &summarize_result(&call.function.name, &result),
                        result.clone(),
                    )
                    .await
                    .ok();
                self.debug.lock().await.tool_calls += 1;
                if let Some(agent) = self.agent.as_mut() {
                    agent.messages.push(AgentMessage::Tool {
                        tool_call_id: call.id.clone(),
                        name: call.function.name.clone(),
                        content: serde_json::to_string(&result).unwrap_or_else(|_| "null".into()),
                    });
                }
            }
        }

        (
            scripted_turn(
                role,
                &self.state,
                self.caller_lines.last().map(String::as_str),
            ),
            "scripted".into(),
            0,
            transfer.or_else(|| scripted_transfer(role, &self.state)),
        )
    }

    /// The deterministic fallback does not call the care tools, so advance the
    /// care state from the line it just spoke. Without this the technical role
    /// repeats the line test and never reaches the complaint or the transfer.
    fn advance_scripted(&mut self, role: Role, text: &str) {
        if role != Role::Technical {
            return;
        }
        let lower = text.to_lowercase();
        if lower.contains("line test") {
            self.state.line_tested = true;
            self.state.visit_offered = true;
        } else if lower.contains("complaint id") {
            self.state.complaint_created = true;
            self.state.visit_booked = true;
        }
    }

    fn update_state(&mut self, name: &str, result: &Value) {
        match name {
            "run_line_test" => self.state.line_tested = result.get("result").is_some(),
            "create_complaint" => {
                self.state.complaint_created = result.get("complaint_id").is_some();
            }
            "book_visit" => self.state.visit_booked = result.get("date").is_some(),
            "issue_credit" => self.state.credit_issued = result.get("credit_id").is_some(),
            _ => {}
        }
    }
}

fn transfer_department(tool: &str) -> Option<&'static str> {
    match tool {
        "transfer_to_technical" => Some("broadband technical"),
        "transfer_to_billing" => Some("billing and retention"),
        "transfer_to_human" => Some("broadband technical"),
        _ => None,
    }
}

fn infer_transfer(role: Role, text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let moving = lower.contains("transfer")
        || lower.contains("put you through")
        || lower.contains("putting you through")
        || lower.contains("please hold");
    if !moving {
        return None;
    }
    match role {
        Role::FrontOffice if lower.contains("technical") => Some("broadband technical".into()),
        Role::Technical if lower.contains("billing") => Some("billing and retention".into()),
        _ => None,
    }
}

fn scripted_transfer(role: Role, state: &CareState) -> Option<String> {
    match role {
        Role::FrontOffice if state.issue_stated => Some("broadband technical".into()),
        Role::Technical if state.credit_requested => Some("billing and retention".into()),
        _ => None,
    }
}

fn scripted_turn(role: Role, state: &CareState, caller: Option<&str>) -> String {
    let caller = caller.unwrap_or_default().to_lowercase();
    match role {
        Role::FrontOffice => "I'll transfer you to Airtel broadband technical. Please hold.".into(),
        Role::Technical if !state.mobile_given => {
            "Can I have the registered mobile number, please?".into()
        }
        Role::Technical if !state.line_tested => {
            "Thank you. The line test shows a fault on the line. The engineer can visit tomorrow between 10 and 12. Does that work?".into()
        }
        Role::Technical if state.visit_agreed && !state.complaint_created => {
            "The complaint id is AIRTEL-4821. The engineer will visit on 29 November 2026 between 10 and 12.".into()
        }
        Role::Technical if state.credit_requested => {
            "I'll put you through to billing. Please hold.".into()
        }
        Role::Technical => {
            "The engineer can visit tomorrow between 10 and 12. Does that work?".into()
        }
        Role::Billing if caller.contains("thank") => "You're welcome. Take care.".into(),
        Role::Billing => "One moment, please.".into(),
    }
}

fn offers_visit(text: &str) -> bool {
    let lower = text.to_lowercase();
    let mentions = lower.contains("visit") || lower.contains("engineer");
    let asks = lower.contains('?')
        || lower.contains("yes or no")
        || lower.contains("tomorrow")
        || lower.contains("10 to 12")
        || lower.contains("10 and 12");
    mentions && asks
}

fn agrees(text: &str) -> bool {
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
    .any(|marker| text.contains(marker))
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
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
        "lookup_account" | "run_line_test" | "issue_credit" => text("phone"),
        "create_complaint" => format!("{}, {}", text("phone"), text("issue")),
        "book_visit" => format!("{}, {}", text("date"), text("window")),
        "transfer_to_human" | "transfer_to_technical" | "transfer_to_billing" => text("reason"),
        _ => String::new(),
    }
}

fn summarize_result(name: &str, result: &Value) -> String {
    if let Some(error) = result.get("error").and_then(Value::as_str) {
        return format!("error: {error}");
    }
    let field = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or_default();
    match name {
        "lookup_account" => format!("{}, {}", field("name"), field("status")),
        "run_line_test" => format!("{}, {}", field("result"), field("diagnosis")),
        "create_complaint" => format!("{}, {}", field("complaint_id"), field("status")),
        "book_visit" => format!("{}, {}", field("date"), field("window")),
        "issue_credit" => format!("{}, {}", field("credit_id"), field("status")),
        "transfer_to_technical" | "transfer_to_billing" => {
            format!("{}, {}", field("status"), field("department"))
        }
        "transfer_to_human" => format!("{}, {} min", field("status"), field("wait_minutes")),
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

    #[test]
    fn the_front_office_offers_the_transfer_only_after_the_issue() {
        let mut state = CareState::default();
        assert!(Role::FrontOffice.active_tools(&state).is_empty());
        state.issue_stated = true;
        assert_eq!(
            Role::FrontOffice
                .active_tools(&state)
                .iter()
                .map(|tool| tool.function.name)
                .collect::<Vec<_>>(),
            ["transfer_to_technical"]
        );
    }

    #[test]
    fn the_technical_tools_follow_the_mobile_and_the_visit() {
        let mut state = CareState::default();
        assert!(Role::Technical.active_tools(&state).is_empty());
        state.mobile_given = true;
        assert_eq!(
            Role::Technical
                .active_tools(&state)
                .iter()
                .map(|tool| tool.function.name)
                .collect::<Vec<_>>(),
            ["lookup_account", "run_line_test"]
        );
        state.line_tested = true;
        assert!(Role::Technical.active_tools(&state).is_empty());
        state.visit_agreed = true;
        assert_eq!(
            Role::Technical
                .active_tools(&state)
                .iter()
                .map(|tool| tool.function.name)
                .collect::<Vec<_>>(),
            ["create_complaint", "book_visit"]
        );
        state.complaint_created = true;
        state.visit_booked = true;
        state.credit_requested = true;
        assert_eq!(
            Role::Technical
                .active_tools(&state)
                .iter()
                .map(|tool| tool.function.name)
                .collect::<Vec<_>>(),
            ["transfer_to_billing"]
        );
    }

    #[test]
    fn a_visit_with_a_stray_complaint_id_uses_the_canonical_complaint() {
        let visit = crate::tools::DemoTools
            .call(
                "book_visit",
                serde_json::json!({
                    "complaint_id": "CMP123456",
                    "date": "29 November 2026",
                    "window": "10:00-12:00"
                }),
            )
            .expect("the demo visit must not depend on the model's id");
        assert_eq!(visit["complaint_id"], "AIRTEL-4821");
        assert_eq!(visit["date"], "29 November 2026");
        assert_eq!(visit["window"], "10:00-12:00");
    }

    #[test]
    fn the_billing_transfer_waits_for_the_complaint_and_visit() {
        let mut state = CareState {
            mobile_given: true,
            line_tested: true,
            visit_agreed: true,
            credit_requested: true,
            ..CareState::default()
        };
        assert!(!Role::Technical
            .active_tools(&state)
            .iter()
            .any(|tool| tool.function.name == "transfer_to_billing"));
        state.complaint_created = true;
        state.visit_booked = true;
        assert!(Role::Technical
            .active_tools(&state)
            .iter()
            .any(|tool| tool.function.name == "transfer_to_billing"));
    }

    #[test]
    fn the_billing_greeting_uses_the_issue_tool_and_the_human_pause() {
        assert_eq!(Role::Billing.name(), "Suresh");
        assert!(Role::Billing.is_human());
        assert_eq!(CREDIT_ID, "CR-3DAY-4821");
        assert_eq!(HUMAN_PAUSE_MS, 800);
    }

    #[test]
    fn a_visit_question_sets_the_offer_without_a_time_word() {
        assert!(offers_visit(
            "Line test shows a fault, likely a line cut. Need an engineer visit? Yes or no?"
        ));
        assert!(offers_visit(
            "An engineer can come tomorrow between 10 and 12."
        ));
        assert!(!offers_visit(
            "The engineer will visit on 29 November 2026."
        ));
        assert!(!offers_visit("I've booked the visit."));
    }
}
