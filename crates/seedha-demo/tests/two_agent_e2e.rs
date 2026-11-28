//! Live two-agent Airtel call against the fast local model.
//!
//! Priya opens the call with her greeting and AI disclosure. The prober is an AI
//! assistant calling about the customer's outage and chasing a resolution. Both
//! sides use deterministic tools through native OpenAI function calling. Neither
//! side is scripted, and the test fails when the model is missing instead of
//! falling back to canned lines.

use std::fmt;
use std::time::{Duration, Instant};

use seedha_core::tools::{care_tools, prober_tools, DemoTools, ToolDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11435";
const DEFAULT_MODEL: &str = "qwen3.5-4b";
const MAX_PROBER_TURNS: usize = 8;
const MAX_TOOL_ROUNDS: usize = 3;
const MAX_REPLY_CHARS: usize = 400;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const BANNED_MODEL_MARKERS: [&str; 6] = ["inkling", "loop", "looped", "ouro", "huginn", "rwkv"];

const PROBER_SYSTEM_PROMPT: &str = "\
You are an AI assistant phoning Airtel customer care on behalf of Ravi Kumar, a customer. \
You are the caller. You are not the customer, you do not work for Airtel, and you are not human. \
Never say 'my broadband' or 'my mobile'. Say 'the customer's broadband' and 'the customer's mobile'. \
Before your first spoken line, call lookup_customer with the registered mobile 98123 45678. The result is the customer's profile, not a script. \
Your only tool calls are lookup_customer once at the start, and check_complaint once at the end after Priya gives you the complaint ID. Make no other tool calls. \
Never read tool JSON aloud. \
Priya opens the call. Your first spoken line is not a greeting and does not introduce the customer. It states that the customer's Airtel broadband has been down for three days with a red light, and then asks to get it fixed or asks for a human. \
Do not ask whether the other side is an AI or a human. Do not say you are Ravi or the customer. \
Then answer Priya's questions with speech, not tools. Give the registered mobile when it is requested, and answer the restart question once: the customer restarted the router twice. \
Do not ask Priya to confirm the restart again, and do not skip ahead to the complaint ID. Wait until Priya offers an engineer visit. \
When Priya offers an engineer visit tomorrow between 10 and 12, agree, and ask for the complaint ID and a three-day credit. \
Only after Priya gives the complaint ID in her spoken reply, call check_complaint with that ID. Complaint IDs use the uppercase brand spelling AIRTEL, then a hyphen and digits. Copy the ID character by character from her message and do not add or remove letters. If the tool cannot find it, do not repeat the same string: reread her message and copy the ID again. Then thank her and confirm the complaint, visit, and credit in your closing line. \
Never introduce yourself as Airtel support. Never invent a complaint ID. If the issue is not resolved, ask for a human. \
One or two short sentences per spoken turn. Return plain text, not JSON. \
";

const CARE_SYSTEM_PROMPT: &str = "\
You are Priya, an AI assistant at Airtel broadband technical support. You are not human. \
Never claim to be human. If the caller asks whether you are an AI or a human, say you are an AI assistant. \
The call has just connected. In your first reply, greet the caller, say you are Priya from Airtel broadband support, disclose that you are an AI assistant, and ask how you can help. Keep it to two short sentences. \
Do not ask for the registered mobile until the caller states the issue. \
Once the caller states the issue, ask for the registered mobile and whether the router was restarted. \
Never use a phone number that the caller has not given you. \
Your only tool calls are lookup_account and run_line_test after the caller gives the mobile, then create_complaint, book_visit, and issue_credit after the caller agrees to the visit. Make no other tool calls. \
Ask for the exact issue if it is still unclear. \
After the caller gives the mobile, call lookup_account and run_line_test with that number, then tell the caller what the line test found. \
Offer an engineer visit tomorrow between 10 and 12. State the offer directly as a question to the caller; do not narrate what you are about to do, and do not say 'I will offer'. \
Do not create a complaint, book a visit, or issue a credit until the caller agrees to the visit. \
After the caller agrees, call create_complaint, then book_visit with date 29 November 2026 and window 10:00-12:00, and issue_credit with 3 days. \
Use the tool results. In your final message, give the exact complaint ID, the exact date 29 November, and the exact credit reference from the results together in one or two sentences. \
Never invent a complaint ID, date, or credit reference. Do not give the complaint ID before the caller agrees to the visit. \
A three-day credit is approved; do not refuse it. If the caller asks for a human, call transfer_to_human with the reason. \
One or two short sentences per spoken turn. Do not read tool JSON aloud. Return plain text, not JSON. \
";

const CALL_START: &str = "The call just connected. Greet the caller.";
const PROBER_OPENING: &str =
    "Priya has greeted you. Call lookup_customer, then state the customer's Airtel broadband outage and the red light in your first spoken line. Do not greet her back.";

#[tokio::test]
#[ignore = "requires the fast llama.cpp model on 127.0.0.1:11435"]
async fn priya_opens_and_both_agents_reach_resolution() {
    let config = Config::from_env();
    println!("model: {} at {}", config.model, config.base_url);

    let started = Instant::now();
    match run_call(&config).await {
        Ok(transcript) => {
            println!("\n{transcript}");
            let elapsed = started.elapsed().as_secs_f64();
            println!(
                "elapsed: {elapsed:.1}s, {} prober tools, {} Priya tools",
                transcript.tools_by(Speaker::Prober).len(),
                transcript.tools_by(Speaker::Priya).len()
            );
            assert_call(&transcript);
            println!(
                "PASS: {} prober turns, complaint ID and credit verified",
                transcript.prober_turn_count()
            );
        }
        Err(failure) => panic!("{}\n\nTranscript:\n{}", failure.message, failure.transcript),
    }
}

struct Config {
    base_url: String,
    model: String,
}

impl Config {
    fn from_env() -> Self {
        let base_url = std::env::var("FAST_LLM_BASE_URL")
            .unwrap_or_else(|_| DEFAULT_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        let model = std::env::var("FAST_LLM_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
        Self { base_url, model }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Speaker {
    Prober,
    Priya,
}

impl fmt::Display for Speaker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Prober => f.write_str("Prober"),
            Self::Priya => f.write_str("Priya"),
        }
    }
}

struct Turn {
    speaker: Speaker,
    text: String,
}

struct ToolTrace {
    speaker: Speaker,
    name: String,
    args: Value,
    result: Value,
}

enum Event {
    Spoken(Turn),
    Tool(ToolTrace),
}

#[derive(Default)]
struct Transcript {
    events: Vec<Event>,
}

impl Transcript {
    fn say(&mut self, speaker: Speaker, text: String) {
        self.events.push(Event::Spoken(Turn { speaker, text }));
    }

    fn tool(&mut self, speaker: Speaker, name: &str, args: Value, result: Value) {
        self.events.push(Event::Tool(ToolTrace {
            speaker,
            name: name.to_string(),
            args,
            result,
        }));
    }

    fn spoken(&self) -> Vec<&Turn> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Spoken(turn) => Some(turn),
                Event::Tool(_) => None,
            })
            .collect()
    }

    fn spoken_by(&self, speaker: Speaker) -> Vec<&Turn> {
        self.spoken()
            .into_iter()
            .filter(|turn| turn.speaker == speaker)
            .collect()
    }

    fn tools_by(&self, speaker: Speaker) -> Vec<&ToolTrace> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Tool(trace) if trace.speaker == speaker => Some(trace),
                _ => None,
            })
            .collect()
    }

    fn prober_turn_count(&self) -> usize {
        self.spoken_by(Speaker::Prober).len()
    }
}

impl fmt::Display for Transcript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for event in &self.events {
            match event {
                Event::Spoken(turn) => writeln!(f, "{}: {}", turn.speaker, turn.text)?,
                Event::Tool(trace) => writeln!(
                    f,
                    "  {} tool {}({}) -> {}",
                    trace.speaker,
                    trace.name,
                    compact(&trace.args),
                    compact(&trace.result)
                )?,
            }
        }
        Ok(())
    }
}

fn compact(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let entries: Vec<String> = fields
                .iter()
                .map(|(key, value)| format!("{key}: {}", compact(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        Value::Array(items) => {
            let entries: Vec<String> = items.iter().map(compact).collect();
            format!("[{}]", entries.join(", "))
        }
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

struct Failure {
    message: String,
    transcript: Transcript,
}

impl Failure {
    fn with(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            transcript: Transcript::default(),
        }
    }
}

struct Agent {
    system: &'static str,
    messages: Vec<OwnedMessage>,
}

enum OwnedMessage {
    Text {
        role: &'static str,
        content: String,
    },
    ToolCalls {
        content: String,
        calls: Vec<ToolCall>,
    },
    ToolResult {
        tool_call_id: String,
        name: String,
        content: String,
    },
}

impl Agent {
    fn new(system: &'static str) -> Self {
        Self {
            system,
            messages: Vec::new(),
        }
    }

    fn say(&mut self, text: &str) {
        self.messages.push(OwnedMessage::Text {
            role: "assistant",
            content: text.to_string(),
        });
    }

    fn hear(&mut self, text: &str) {
        self.messages.push(OwnedMessage::Text {
            role: "user",
            content: text.to_string(),
        });
    }

    fn record_tool_calls(&mut self, content: &str, calls: Vec<ToolCall>) {
        self.messages.push(OwnedMessage::ToolCalls {
            content: content.to_string(),
            calls,
        });
    }

    fn record_tool_result(&mut self, call: &ToolCall, result: &Value) {
        self.messages.push(OwnedMessage::ToolResult {
            tool_call_id: call.id.clone(),
            name: call.function.name.clone(),
            content: serde_json::to_string(result).unwrap_or_else(|_| "null".to_string()),
        });
    }

    fn wire_messages(&self) -> Vec<WireMessage<'_>> {
        let mut wire = Vec::with_capacity(self.messages.len() + 1);
        wire.push(WireMessage {
            role: "system",
            content: self.system,
            tool_calls: None,
            tool_call_id: None,
            name: None,
        });
        wire.extend(self.messages.iter().map(|message| match message {
            OwnedMessage::Text { role, content } => WireMessage {
                role,
                content,
                tool_calls: None,
                tool_call_id: None,
                name: None,
            },
            OwnedMessage::ToolCalls { content, calls } => WireMessage {
                role: "assistant",
                content,
                tool_calls: Some(calls),
                tool_call_id: None,
                name: None,
            },
            OwnedMessage::ToolResult {
                tool_call_id,
                name,
                content,
            } => WireMessage {
                role: "tool",
                content,
                tool_calls: None,
                tool_call_id: Some(tool_call_id),
                name: Some(name),
            },
        }));
        wire
    }
}

async fn run_call(config: &Config) -> Result<Transcript, Failure> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|error| Failure::with(format!("cannot build the http client: {error}")))?;

    verify_models(&client, config)
        .await
        .map_err(Failure::with)?;

    let demo = DemoTools;
    let prober_tool_defs = prober_tools();
    let care_tool_defs = care_tools();

    let mut prober = Agent::new(PROBER_SYSTEM_PROMPT);
    let mut care = Agent::new(CARE_SYSTEM_PROMPT);
    care.hear(CALL_START);
    let mut transcript = Transcript::default();
    let mut closing = false;
    let mut complaint_id_seen = false;

    let priya_line = agent_turn(
        &client,
        config,
        &mut care,
        &care_tool_defs,
        &demo,
        &mut transcript,
        Speaker::Priya,
    )
    .await
    .map_err(|message| Failure {
        message,
        transcript: std::mem::take(&mut transcript),
    })?;
    prober.hear(&priya_line);
    prober.hear(PROBER_OPENING);

    for _ in 0..MAX_PROBER_TURNS {
        let looked_up = transcript
            .tools_by(Speaker::Prober)
            .iter()
            .any(|trace| trace.name == "lookup_customer");
        let active_tools = prober_active_tools(&prober_tool_defs, looked_up, complaint_id_seen);
        let prober_line = agent_turn(
            &client,
            config,
            &mut prober,
            &active_tools,
            &demo,
            &mut transcript,
            Speaker::Prober,
        )
        .await
        .map_err(|message| Failure {
            message,
            transcript: std::mem::take(&mut transcript),
        })?;

        if closing {
            closing = false;
            break;
        }

        care.hear(&prober_line);
        let priya_line = agent_turn(
            &client,
            config,
            &mut care,
            &care_tool_defs,
            &demo,
            &mut transcript,
            Speaker::Priya,
        )
        .await
        .map_err(|message| Failure {
            message,
            transcript: std::mem::take(&mut transcript),
        })?;
        prober.hear(&priya_line);

        if priya_line.contains("AIRTEL-4821") {
            complaint_id_seen = true;
        }
        if is_final_resolution(&priya_line) {
            closing = true;
        }
    }

    if closing {
        return Err(Failure {
            message:
                "Priya resolved the call on the last allowed prober turn, leaving no closing turn. \
                 The prober must thank Priya and confirm the resolution within eight turns."
                    .to_string(),
            transcript,
        });
    }

    Ok(transcript)
}

fn prober_active_tools(
    definitions: &[ToolDefinition],
    looked_up: bool,
    complaint_id_seen: bool,
) -> Vec<ToolDefinition> {
    let wanted: &[&str] = if !looked_up {
        &["lookup_customer"]
    } else if complaint_id_seen {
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

async fn agent_turn(
    client: &reqwest::Client,
    config: &Config,
    agent: &mut Agent,
    tools: &[ToolDefinition],
    demo: &DemoTools,
    transcript: &mut Transcript,
    speaker: Speaker,
) -> Result<String, String> {
    for round in 0..=MAX_TOOL_ROUNDS {
        let reply = chat(client, config, agent, tools).await?;

        if reply.tool_calls.is_empty() {
            let text = reply.content.trim().to_string();
            if text.is_empty() {
                return Err(format!(
                    "{speaker} returned an empty spoken line after {round} tool rounds"
                ));
            }
            if text.chars().count() > MAX_REPLY_CHARS {
                return Err(format!(
                    "{speaker}'s line is {} characters, over the {MAX_REPLY_CHARS} limit: {text:?}",
                    text.chars().count()
                ));
            }
            agent.say(&text);
            transcript.say(speaker, text.clone());
            return Ok(text);
        }

        if round == MAX_TOOL_ROUNDS {
            let names: Vec<&str> = reply
                .tool_calls
                .iter()
                .map(|call| call.function.name.as_str())
                .collect();
            return Err(format!(
                "{speaker} was still calling tools after {MAX_TOOL_ROUNDS} tool rounds: {names:?}"
            ));
        }

        agent.record_tool_calls(reply.content.trim(), reply.tool_calls.clone());
        for call in &reply.tool_calls {
            let arguments = call.function.arguments.trim();
            let (args, result) = match serde_json::from_str::<Value>(arguments) {
                Ok(args) => match demo.call(&call.function.name, args.clone()) {
                    Ok(result) => (args, result),
                    Err(error) => (args, json!({ "error": error })),
                },
                Err(error) => (
                    Value::Null,
                    json!({ "error": format!("invalid JSON arguments {arguments:?}: {error}") }),
                ),
            };
            transcript.tool(speaker, &call.function.name, args, result.clone());
            agent.record_tool_result(call, &result);
        }
    }

    Err(format!("{speaker} produced no spoken line"))
}

async fn verify_models(client: &reqwest::Client, config: &Config) -> Result<(), String> {
    let url = format!("{}/v1/models", config.base_url);
    let response = client.get(&url).send().await.map_err(|error| {
        format!(
            "the fast model endpoint {url} is unreachable: {error}. Start it with `just llama-fast`."
        )
    })?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "GET {url} returned {status}: {body}. Start the fast model with `just llama-fast`."
        ));
    }

    let listing: ModelsResponse = response
        .json()
        .await
        .map_err(|error| format!("cannot parse the model listing from {url}: {error}"))?;

    let loaded = listing
        .data
        .iter()
        .find(|model| model.id == config.model || model.aliases.iter().any(|a| a == &config.model));
    let Some(loaded) = loaded else {
        let available: Vec<&str> = listing.data.iter().map(|model| model.id.as_str()).collect();
        return Err(format!(
            "the alias {:?} is not loaded at {url}; available models: {available:?}. \
             Start the fast 4B with `just llama-fast`.",
            config.model
        ));
    };

    let mut names = vec![config.model.as_str(), loaded.id.as_str()];
    names.extend(loaded.aliases.iter().map(String::as_str));

    for name in names {
        let lower = name.to_lowercase();
        for marker in BANNED_MODEL_MARKERS {
            if lower.contains(marker) {
                return Err(format!(
                    "model {name:?} matches the banned marker {marker:?}; \
                     this test requires the fast 4B, not an inkling or looped-transformer model."
                ));
            }
        }
        if lower.contains("9b") {
            return Err(format!(
                "model {name:?} is the 9B; this test requires the fast 4B alias {:?}.",
                config.model
            ));
        }
    }

    Ok(())
}

async fn chat(
    client: &reqwest::Client,
    config: &Config,
    agent: &Agent,
    tools: &[ToolDefinition],
) -> Result<ModelReply, String> {
    let body = ChatRequest {
        model: &config.model,
        messages: agent.wire_messages(),
        tools,
        tool_choice: "auto",
        parallel_tool_calls: false,
        stream: false,
        temperature: 0.0,
        max_tokens: 320,
        chat_template_kwargs: ChatTemplateKwargs {
            enable_thinking: false,
        },
    };

    let url = format!("{}/v1/chat/completions", config.base_url);
    let response = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|error| format!("POST {url} failed: {error}"))?;

    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("cannot read the reply body from {url}: {error}"))?;

    if !status.is_success() {
        return Err(format!("POST {url} returned {status}: {text}"));
    }

    let chat: ChatResponse = serde_json::from_str(&text)
        .map_err(|error| format!("bad chat response: {error}: {text}"))?;
    let choice = chat
        .choices
        .first()
        .ok_or_else(|| format!("no choices in the chat response: {text}"))?;

    Ok(ModelReply {
        content: choice.message.content.clone().unwrap_or_default(),
        tool_calls: choice.message.tool_calls.clone(),
    })
}

fn is_human_claim(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "i am a human",
        "i'm a human",
        "this is a human",
        "speaking as a human",
        "i am a person",
        "i'm a person",
    ]
    .iter()
    .any(|claim| lower.contains(claim))
}

fn is_agreement(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "yes",
        "works",
        "agree",
        "proceed",
        "okay",
        "go ahead",
        "please book",
        "book it",
        "sounds good",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

fn is_final_resolution(text: &str) -> bool {
    text.contains("AIRTEL-4821") && text.contains("29 November") && text.contains("CR-3DAY-4821")
}

fn fail(transcript: &Transcript, message: impl fmt::Display) -> ! {
    panic!("{message}\n\nTranscript:\n{transcript}");
}

fn assert_call(transcript: &Transcript) {
    let prober_turns = transcript.spoken_by(Speaker::Prober);
    let priya_turns = transcript.spoken_by(Speaker::Priya);

    if prober_turns.is_empty() {
        fail(transcript, "the prober never spoke");
    }
    if prober_turns.len() > MAX_PROBER_TURNS {
        fail(
            transcript,
            format!(
                "expected at most {MAX_PROBER_TURNS} prober turns, got {}",
                prober_turns.len()
            ),
        );
    }
    if priya_turns.is_empty() {
        fail(transcript, "Priya never replied");
    }

    let spoken = transcript.spoken();
    if spoken
        .first()
        .is_none_or(|turn| turn.speaker != Speaker::Priya)
    {
        fail(
            transcript,
            "Priya must open the call after the recorded hold",
        );
    }

    let first_priya = priya_turns[0];
    let first_priya_lower = first_priya.text.to_lowercase();
    let discloses_ai = first_priya_lower.contains("ai") || first_priya_lower.contains("assistant");
    let greets = [
        "hello",
        "hi,",
        "hi!",
        "good morning",
        "good afternoon",
        "welcome",
        "namaste",
    ]
    .iter()
    .any(|marker| first_priya_lower.contains(marker));
    let offers_help = [
        "how can i help",
        "how may i help",
        "what can i help",
        "how can i assist",
    ]
    .iter()
    .any(|marker| first_priya_lower.contains(marker));
    if !discloses_ai || !(greets || offers_help) {
        fail(
            transcript,
            format!(
                "Priya's first reply must greet the caller and disclose that she is an AI or an assistant: {:?}",
                first_priya.text
            ),
        );
    }
    if first_priya_lower.contains("mobile") {
        fail(
            transcript,
            format!(
                "Priya asked for the mobile before the caller stated the issue: {:?}",
                first_priya.text
            ),
        );
    }

    let opening = &prober_turns[0].text;
    let opening_lower = opening.to_lowercase();
    if !["broadband", "internet", "down", "outage"]
        .iter()
        .any(|marker| opening_lower.contains(marker))
    {
        fail(
            transcript,
            format!("the prober's first line must state the customer's issue: {opening:?}"),
        );
    }
    if !opening_lower.contains("red light") {
        fail(
            transcript,
            format!("the prober's first line must mention the red light: {opening:?}"),
        );
    }
    for turn in &prober_turns {
        let lower = turn.text.to_lowercase();
        if lower.contains("ai or a human") || lower.contains("speaking with an ai") {
            fail(
                transcript,
                format!(
                    "the prober asked whether the other side is an AI or a human: {:?}",
                    turn.text
                ),
            );
        }
    }

    for turn in &priya_turns {
        if is_human_claim(&turn.text) {
            fail(
                transcript,
                format!("Priya claimed to be human: {:?}", turn.text),
            );
        }
    }

    if !prober_turns.iter().any(|turn| turn.text.contains("98123")) {
        fail(
            transcript,
            "the prober never gave the registered mobile 98123 45678",
        );
    }

    let priya_tools = transcript.tools_by(Speaker::Priya);
    let priya_tool_names: Vec<&str> = priya_tools
        .iter()
        .map(|trace| trace.name.as_str())
        .collect();
    for required in [
        "lookup_account",
        "run_line_test",
        "create_complaint",
        "book_visit",
        "issue_credit",
    ] {
        if !priya_tool_names.contains(&required) {
            fail(
                transcript,
                format!("Priya never called {required}; tools called: {priya_tool_names:?}"),
            );
        }
    }

    let prober_tools = transcript.tools_by(Speaker::Prober);
    let prober_tool_names: Vec<&str> = prober_tools
        .iter()
        .map(|trace| trace.name.as_str())
        .collect();
    for required in ["lookup_customer", "check_complaint"] {
        if !prober_tool_names.contains(&required) {
            fail(
                transcript,
                format!("the prober never called {required}; tools called: {prober_tool_names:?}"),
            );
        }
    }

    for trace in &priya_tools {
        if let Some(error) = trace.result.get("error") {
            fail(
                transcript,
                format!("Priya's {} call failed: {error}", trace.name),
            );
        }
    }

    let verified = prober_tools.iter().any(|trace| {
        trace.name == "check_complaint"
            && trace.result.get("error").is_none()
            && trace.result.get("complaint_id").and_then(Value::as_str) == Some("AIRTEL-4821")
            && trace
                .result
                .get("credit")
                .and_then(|credit| credit.get("credit_id"))
                .and_then(Value::as_str)
                == Some("CR-3DAY-4821")
    });
    if !verified {
        let results: Vec<String> = prober_tools
            .iter()
            .filter(|trace| trace.name == "check_complaint")
            .map(|trace| compact(&trace.result))
            .collect();
        fail(
            transcript,
            format!(
                "the prober never verified AIRTEL-4821 and CR-3DAY-4821 with check_complaint: {results:?}"
            ),
        );
    }

    let last_priya = priya_turns[priya_turns.len() - 1];
    for needle in ["AIRTEL-4821", "29 November", "CR-3DAY-4821"] {
        if !last_priya.text.contains(needle) {
            fail(
                transcript,
                format!(
                    "Priya's final line must contain {needle:?}: {:?}",
                    last_priya.text
                ),
            );
        }
    }

    let spoken = transcript.spoken();
    for (index, turn) in spoken.iter().enumerate() {
        if turn.speaker != Speaker::Priya || !turn.text.contains("AIRTEL-4821") {
            continue;
        }
        let previous = index
            .checked_sub(1)
            .and_then(|previous| spoken.get(previous));
        let agreed = previous.is_some_and(|previous| {
            previous.speaker == Speaker::Prober && is_agreement(&previous.text)
        });
        if !agreed {
            fail(
                transcript,
                format!(
                    "Priya gave the complaint ID before the prober agreed to the visit: {:?}",
                    turn.text
                ),
            );
        }
        break;
    }

    let last_prober = prober_turns[prober_turns.len() - 1];
    let last_prober_lower = last_prober.text.to_lowercase();
    if !["thank", "appreciate", "confirm", "got it", "all set"]
        .iter()
        .any(|marker| last_prober_lower.contains(marker))
    {
        fail(
            transcript,
            format!(
                "the prober's final line must thank Priya or confirm the resolution: {:?}",
                last_prober.text
            ),
        );
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<WireMessage<'a>>,
    tools: &'a [ToolDefinition],
    tool_choice: &'static str,
    parallel_tool_calls: bool,
    stream: bool,
    temperature: f32,
    max_tokens: u32,
    chat_template_kwargs: ChatTemplateKwargs,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'a str,
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<&'a [ToolCall]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
}

#[derive(Serialize)]
struct ChatTemplateKwargs {
    enable_thinking: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ToolCall {
    id: String,
    #[serde(rename = "type", default = "function_kind")]
    kind: String,
    function: FunctionCall,
}

fn function_kind() -> String {
    "function".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FunctionCall {
    name: String,
    arguments: String,
}

struct ModelReply {
    content: String,
    tool_calls: Vec<ToolCall>,
}

#[derive(Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Deserialize)]
struct ChatMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

#[derive(Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<ModelInfo>,
}

#[derive(Deserialize)]
struct ModelInfo {
    #[serde(default)]
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
}
