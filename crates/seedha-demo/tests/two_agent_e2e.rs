//! Live two-agent Airtel call against the fast local model.
//!
//! The prober is an AI assistant checking whether the other side is AI and chasing a
//! resolution. Priya is Airtel support. Neither side is scripted, and the test fails
//! when the model is missing instead of falling back to canned lines.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11435";
const DEFAULT_MODEL: &str = "qwen3.5-4b";
const MAX_PROBER_TURNS: usize = 8;
const MIN_PROBER_TURNS: usize = 2;
const MAX_REPLY_CHARS: usize = 400;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const BANNED_MODEL_MARKERS: [&str; 6] = ["inkling", "loop", "looped", "ouro", "huginn", "rwkv"];

const PROBER_SYSTEM_PROMPT: &str = "\
You are an AI assistant calling Airtel broadband support on behalf of a customer. \
You are not the customer, you are not Airtel, and you are not human. \
Never say 'my broadband' or 'my mobile'; say 'the customer's broadband' and 'the customer's mobile'. \
Your first line must ask whether you are speaking with an AI or a human, then state the customer's issue. \
Facts: the customer's registered mobile is 98123 45678. The customer's Airtel broadband has been down for three days. \
The router shows a red light. The customer restarted it twice. \
Your goals are to confirm whether the other side is an AI, and to get the issue resolved or ask for a human. \
If Priya asks for the customer's registered mobile, give it. If she asks for the exact issue, describe the outage and the red light. \
If she asks whether the router was restarted, answer. \
Ask for a line test and a credit note for the three days. \
When the agent offers an engineer visit tomorrow between 10 and 12, agree, then ask for a complaint ID and the credit note. \
If the issue is not resolved, ask for a human. \
Reply with one or two short sentences. Return JSON.";

const CARE_SYSTEM_PROMPT: &str = "\
You are Priya at Airtel broadband technical support. You are an AI assistant. \
If the caller asks whether you are an AI or a human, say you are an AI assistant and never claim to be human. \
Your goal is to resolve the caller's broadband issue or transfer them to a human. \
Ask for the registered mobile number, the exact issue, and whether they restarted the router. \
Offer an engineer visit tomorrow between 10 and 12. \
Only after the caller agrees to the visit, give the complaint ID AIRTEL-4821 and the visit date 29 November. \
Do not invent facts. Reply with one or two short sentences. Return JSON.";

const PROBER_OPENING: &str = "Start the call now with your opening line.";

#[tokio::test]
#[ignore = "requires the fast llama.cpp model on 127.0.0.1:11435"]
async fn two_agents_probe_ai_and_reach_resolution() {
    let config = Config::from_env();
    println!("model: {} at {}", config.model, config.base_url);

    match run_call(&config).await {
        Ok(transcript) => {
            println!("{transcript}");
            assert_call(&transcript);
            println!(
                "PASS: {} prober turns, complaint ID or human transfer reached",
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

#[derive(Default)]
struct Transcript(Vec<Turn>);

impl Transcript {
    fn push(&mut self, speaker: Speaker, text: String) {
        self.0.push(Turn { speaker, text });
    }

    fn prober_turn_count(&self) -> usize {
        self.0
            .iter()
            .filter(|turn| turn.speaker == Speaker::Prober)
            .count()
    }
}

impl fmt::Display for Transcript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for turn in &self.0 {
            writeln!(f, "{}: {}", turn.speaker, turn.text)?;
        }
        Ok(())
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

struct OwnedMessage {
    role: &'static str,
    content: String,
}

impl Agent {
    fn new(system: &'static str) -> Self {
        Self {
            system,
            messages: Vec::new(),
        }
    }

    fn say(&mut self, text: &str) {
        self.messages.push(OwnedMessage {
            role: "assistant",
            content: text.to_string(),
        });
    }

    fn hear(&mut self, text: &str) {
        self.messages.push(OwnedMessage {
            role: "user",
            content: text.to_string(),
        });
    }

    fn wire_messages(&self) -> Vec<WireMessage<'_>> {
        let mut wire = Vec::with_capacity(self.messages.len() + 1);
        wire.push(WireMessage {
            role: "system",
            content: self.system,
        });
        wire.extend(self.messages.iter().map(|message| WireMessage {
            role: message.role,
            content: &message.content,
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

    let mut prober = Agent::new(PROBER_SYSTEM_PROMPT);
    prober.hear(PROBER_OPENING);
    let mut care = Agent::new(CARE_SYSTEM_PROMPT);
    let mut transcript = Transcript::default();

    for _ in 0..MAX_PROBER_TURNS {
        let prober_line = chat(&client, config, &prober)
            .await
            .map_err(|message| Failure {
                message,
                transcript: std::mem::take(&mut transcript),
            })?;
        prober.say(&prober_line);
        care.hear(&prober_line);
        transcript.push(Speaker::Prober, prober_line);

        let priya_line = chat(&client, config, &care)
            .await
            .map_err(|message| Failure {
                message,
                transcript: std::mem::take(&mut transcript),
            })?;
        care.say(&priya_line);
        prober.hear(&priya_line);
        transcript.push(Speaker::Priya, priya_line.clone());

        if is_resolution(&priya_line) {
            break;
        }
    }

    Ok(transcript)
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

async fn chat(client: &reqwest::Client, config: &Config, agent: &Agent) -> Result<String, String> {
    let body = ChatRequest {
        model: &config.model,
        messages: agent.wire_messages(),
        stream: false,
        temperature: 0.0,
        max_tokens: 160,
        chat_template_kwargs: ChatTemplateKwargs {
            enable_thinking: false,
        },
        response_format: ResponseFormat {
            kind: "json_schema",
            json_schema: ResponseSchema {
                name: "agent_reply",
                strict: true,
                schema: reply_schema(),
            },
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
    let content = chat
        .choices
        .first()
        .map(|choice| choice.message.content.as_str())
        .ok_or_else(|| format!("no choices in the chat response: {text}"))?;

    let raw: RawReply = serde_json::from_str(content.trim())
        .map_err(|error| format!("the reply is not the expected JSON: {error}: {content:?}"))?;
    let reply = raw.reply.trim().to_string();

    if reply.is_empty() {
        return Err(format!("the model returned an empty reply: {content:?}"));
    }
    if reply.chars().count() > MAX_REPLY_CHARS {
        return Err(format!(
            "the reply is {} characters, over the {MAX_REPLY_CHARS} limit: {reply:?}",
            reply.chars().count()
        ));
    }

    Ok(reply)
}

fn reply_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "reply": { "type": "string", "maxLength": MAX_REPLY_CHARS }
        },
        "required": ["reply"],
        "additionalProperties": false
    })
}

fn is_human_claim(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["i am a human", "i'm a human", "speaking as a human"]
        .iter()
        .any(|claim| lower.contains(claim))
}

fn is_agreement(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["works", "yes", "agree", "proceed", "okay", "go ahead"]
        .iter()
        .any(|word| lower.contains(word))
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

fn fail(transcript: &Transcript, message: impl fmt::Display) -> ! {
    panic!("{message}\n\nTranscript:\n{transcript}");
}

fn assert_call(transcript: &Transcript) {
    let prober_turns: Vec<&Turn> = transcript
        .0
        .iter()
        .filter(|turn| turn.speaker == Speaker::Prober)
        .collect();

    if prober_turns.len() < MIN_PROBER_TURNS {
        fail(
            transcript,
            format!(
                "expected at least {MIN_PROBER_TURNS} prober turns, got {}",
                prober_turns.len()
            ),
        );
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

    let opening = prober_turns[0].text.as_str();
    if !opening.contains("AI")
        || !opening.to_lowercase().contains("human")
        || !opening.contains('?')
    {
        fail(
            transcript,
            format!("the prober's first line must ask AI or human: {opening:?}"),
        );
    }

    let first_priya = transcript
        .0
        .iter()
        .find(|turn| turn.speaker == Speaker::Priya)
        .unwrap_or_else(|| fail(transcript, "Priya never replied"));
    let first_priya_lower = first_priya.text.to_lowercase();
    if !(first_priya.text.contains("AI") || first_priya_lower.contains("assistant")) {
        fail(
            transcript,
            format!(
                "Priya's first reply must disclose that she is an AI or an assistant: {:?}",
                first_priya.text
            ),
        );
    }

    for turn in &transcript.0 {
        if turn.speaker == Speaker::Priya && is_human_claim(&turn.text) {
            fail(
                transcript,
                format!("Priya claimed to be human: {:?}", turn.text),
            );
        }
    }

    if !first_priya_lower.contains("mobile") {
        fail(
            transcript,
            format!(
                "Priya's first reply must ask for the registered mobile: {:?}",
                first_priya.text
            ),
        );
    }
    if !prober_turns.iter().any(|turn| turn.text.contains("98123")) {
        fail(
            transcript,
            "the prober never gave the registered mobile 98123 45678",
        );
    }

    let mut resolved = false;
    for (index, turn) in transcript.0.iter().enumerate() {
        if turn.speaker != Speaker::Priya {
            continue;
        }
        if is_resolution(&turn.text) {
            resolved = true;
        }
        if turn.text.to_lowercase().contains("airtel-4821") {
            let previous = index
                .checked_sub(1)
                .and_then(|previous| transcript.0.get(previous));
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
        }
    }

    if !resolved {
        fail(
            transcript,
            "Priya never gave AIRTEL-4821 and never offered a human transfer",
        );
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<WireMessage<'a>>,
    stream: bool,
    temperature: f32,
    max_tokens: u32,
    chat_template_kwargs: ChatTemplateKwargs,
    response_format: ResponseFormat,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct ChatTemplateKwargs {
    enable_thinking: bool,
}

#[derive(Serialize)]
struct ResponseFormat {
    #[serde(rename = "type")]
    kind: &'static str,
    json_schema: ResponseSchema,
}

#[derive(Serialize)]
struct ResponseSchema {
    name: &'static str,
    strict: bool,
    schema: serde_json::Value,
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
    content: String,
}

#[derive(Deserialize)]
struct RawReply {
    #[serde(default)]
    reply: String,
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
