use std::time::{Duration, Instant};

use crate::tools::ToolDefinition;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub enum AgentMessage {
    User(String),
    Assistant(String),
    AssistantToolCalls {
        content: String,
        calls: Vec<ToolCall>,
    },
    Tool {
        tool_call_id: String,
        name: String,
        content: String,
    },
}

impl AgentMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self::User(content.into())
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self::Assistant(content.into())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type", default = "function_kind")]
    pub kind: String,
    pub function: FunctionCall,
}

fn function_kind() -> String {
    "function".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone)]
pub struct AgentReply {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub source: String,
    pub latency_ms: u32,
}

#[derive(Debug, Clone, Copy)]
struct Sampling {
    temperature: f32,
    max_tokens: u32,
    top_p: Option<f32>,
    top_k: Option<u32>,
    min_p: Option<f32>,
    repeat_penalty: Option<f32>,
}

impl Sampling {
    fn from_env() -> Self {
        Self {
            temperature: env_number("LLM_TEMPERATURE").unwrap_or(0.2),
            max_tokens: env_number("LLM_MAX_TOKENS").unwrap_or(128),
            top_p: Some(env_number("LLM_TOP_P").unwrap_or(0.9)),
            top_k: Some(env_number("LLM_TOP_K").unwrap_or(40)),
            min_p: Some(env_number("LLM_MIN_P").unwrap_or(0.05)),
            repeat_penalty: Some(env_number("LLM_REPEAT_PENALTY").unwrap_or(1.05)),
        }
    }
}

fn env_number<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse().ok())
}

#[derive(Clone)]
pub struct ModelClient {
    base_url: String,
    model: String,
    http: reqwest::Client,
    sampling: Sampling,
}

impl ModelClient {
    pub async fn connect(base_url: &str, model_hint: &str) -> Option<Self> {
        let base_url = base_url.trim_end_matches('/').to_string();
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .ok()?;
        let response = http
            .get(format!("{base_url}/v1/models"))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let listing: ModelsResponse = response.json().await.ok()?;
        let loaded = listing
            .data
            .into_iter()
            .next()
            .map(|model| model.id)
            .filter(|id| !id.is_empty());
        let model = match (model_hint.trim(), loaded) {
            ("", Some(loaded)) => loaded,
            (hint, _) => hint.to_string(),
        };
        Some(Self {
            base_url,
            model,
            http,
            sampling: Sampling::from_env(),
        })
    }

    pub fn name(&self) -> &str {
        &self.model
    }

    pub async fn agent_reply(
        &self,
        system: &str,
        messages: &[AgentMessage],
        tools: &[ToolDefinition],
    ) -> Result<AgentReply, String> {
        self.reply(system, messages, tools, self.sampling.temperature, "auto")
            .await
    }

    /// One constrained repair after every retry failed. No tools, greedy
    /// decoding, so the reply is still the model's words and not a script.
    pub async fn agent_reply_constrained(
        &self,
        system: &str,
        messages: &[AgentMessage],
    ) -> Result<AgentReply, String> {
        self.reply(system, messages, &[], 0.0, "none").await
    }

    async fn reply(
        &self,
        system: &str,
        messages: &[AgentMessage],
        tools: &[ToolDefinition],
        temperature: f32,
        tool_choice: &'static str,
    ) -> Result<AgentReply, String> {
        let started = Instant::now();
        let mut wire = Vec::with_capacity(messages.len() + 1);
        wire.push(WireMessage {
            role: "system",
            content: Some(system),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        });
        wire.extend(messages.iter().map(|message| match message {
            AgentMessage::User(content) => WireMessage {
                role: "user",
                content: Some(content),
                tool_calls: None,
                tool_call_id: None,
                name: None,
            },
            AgentMessage::Assistant(content) => WireMessage {
                role: "assistant",
                content: Some(content),
                tool_calls: None,
                tool_call_id: None,
                name: None,
            },
            AgentMessage::AssistantToolCalls { content, calls } => WireMessage {
                role: "assistant",
                content: Some(content),
                tool_calls: Some(calls),
                tool_call_id: None,
                name: None,
            },
            AgentMessage::Tool {
                tool_call_id,
                name,
                content,
            } => WireMessage {
                role: "tool",
                content: Some(content),
                tool_calls: None,
                tool_call_id: Some(tool_call_id),
                name: Some(name),
            },
        }));

        let body = ChatRequest {
            model: &self.model,
            messages: wire,
            tools,
            tool_choice,
            parallel_tool_calls: false,
            stream: false,
            temperature,
            max_tokens: self.sampling.max_tokens,
            top_p: self.sampling.top_p,
            top_k: self.sampling.top_k,
            min_p: self.sampling.min_p,
            repeat_penalty: self.sampling.repeat_penalty,
            chat_template_kwargs: ChatTemplateKwargs {
                enable_thinking: false,
            },
        };

        let response = self
            .http
            .post(format!("{}/v1/chat/completions", self.base_url))
            .json(&body)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        let text = response.text().await.map_err(|error| error.to_string())?;
        if !status.is_success() {
            return Err(format!("llama.cpp {status}: {text}"));
        }

        let chat: ChatResponse =
            serde_json::from_str(&text).map_err(|error| format!("bad chat response: {error}"))?;
        let choice = chat
            .choices
            .first()
            .ok_or_else(|| format!("no choices in the chat response: {text}"))?;
        Ok(AgentReply {
            content: choice.message.content.clone().unwrap_or_default(),
            tool_calls: choice.message.tool_calls.clone(),
            source: format!("llama.cpp:{}", self.model),
            latency_ms: started.elapsed().as_millis() as u32,
        })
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
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repeat_penalty: Option<f32>,
    chat_template_kwargs: ChatTemplateKwargs,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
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
}
