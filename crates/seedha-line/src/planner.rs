//! The System 1 planner for the line.
//!
//! The live path asks the local Qwen model for a small JSON draft (company,
//! service, intent, route) and validates it with `seedha_core::plan_from_draft`.
//! The deterministic scorer is the fallback, and it is loud about being a
//! fallback: the caller still gets a plan, but the observer sees the source.
//!
//! The user's reference was a System 1 model "like Layla". No Layla model or
//! design exists in this repository or the local model list, so this is the
//! intended fast-decision layer implemented on the local Qwen the demo already
//! runs. It reads the request, not a fixed word table.

use std::time::{Duration, Instant};

use seedha_core::{
    plan_from_draft,
    scenario::{CallPlan, PlanDraft},
};
use serde::Serialize;

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11435";
const DEFAULT_MODEL: &str = "qwen3-4b";
const DEFAULT_TIMEOUT_MS: u64 = 30_000;

pub struct PlannedCall {
    pub plan: CallPlan,
    pub source: String,
    pub model: String,
    pub confidence: Option<f32>,
    pub assessment: String,
    pub latency_ms: u32,
}

pub async fn plan(request: &str) -> PlannedCall {
    let started = Instant::now();
    if planner_disabled() {
        return fallback(request, "the planner is disabled", started);
    }
    match ask_model(request).await {
        Ok(draft) => {
            let plan = plan_from_draft(request, &draft);
            let assessment = plan.assessment.clone();
            let confidence = Some(draft.confidence.clamp(0.0, 1.0));
            PlannedCall {
                plan,
                source: format!("system1:model:{}", model_name()),
                model: model_name(),
                confidence,
                assessment,
                latency_ms: started.elapsed().as_millis() as u32,
            }
        }
        Err(error) => fallback(request, &error, started),
    }
}

fn fallback(request: &str, reason: &str, started: Instant) -> PlannedCall {
    let plan = seedha_core::route(request);
    let assessment = format!(
        "{} The System 1 reader fell back to the deterministic scorer: {reason}",
        plan.assessment
    );
    PlannedCall {
        plan,
        source: "system1:fallback:scorer".into(),
        model: model_name(),
        confidence: None,
        assessment,
        latency_ms: started.elapsed().as_millis() as u32,
    }
}

fn planner_disabled() -> bool {
    std::env::var("SYSTEM1_PLANNER")
        .is_ok_and(|value| matches!(value.trim().to_lowercase().as_str(), "off" | "0" | "false"))
}

fn base_url() -> String {
    std::env::var("LLAMA_BASE_URL")
        .or_else(|_| std::env::var("LLM_BASE_URL"))
        .unwrap_or_else(|_| DEFAULT_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string()
}

fn model_name() -> String {
    std::env::var("LLAMA_MODEL")
        .or_else(|_| std::env::var("LLM_MODEL"))
        .unwrap_or_else(|_| DEFAULT_MODEL.to_string())
}

fn timeout_ms() -> u64 {
    std::env::var("SYSTEM1_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(DEFAULT_TIMEOUT_MS)
}

async fn ask_model(request: &str) -> Result<PlanDraft, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms()))
        .build()
        .map_err(|error| error.to_string())?;
    let prompt = planner_prompt(request);
    let mut last_error = String::new();
    for attempt in 0..2 {
        let body = ChatRequest {
            model: &model_name(),
            messages: vec![
                WireMessage {
                    role: "system",
                    content: SYSTEM_PROMPT,
                },
                WireMessage {
                    role: "user",
                    content: &prompt,
                },
            ],
            temperature: 0.0,
            max_tokens: 260,
            stream: false,
            response_format: Some(ResponseFormat {
                kind: "json_object",
            }),
            chat_template_kwargs: ChatTemplateKwargs {
                enable_thinking: false,
            },
        };
        let response = match client
            .post(format!("{}/v1/chat/completions", base_url()))
            .json(&body)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => {
                last_error = format!("the model request failed: {error}");
                if attempt == 0 {
                    continue;
                }
                return Err(last_error);
            }
        };
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            last_error = format!("the model returned {status}");
            if attempt == 0 {
                continue;
            }
            return Err(last_error);
        }
        match parse_draft(&text) {
            Ok(draft) => return Ok(draft),
            Err(error) => {
                last_error = format!("the model draft was invalid: {error}");
                if attempt == 0 {
                    continue;
                }
            }
        }
    }
    Err(last_error)
}

const SYSTEM_PROMPT: &str = "You are the System 1 router for a phone-call demo. \
Read the customer's request and return one JSON object. No prose, no markdown. \
Fields: company (the named company, or an empty string), service (broadband, mobile, dth, landline, generic), \
intent (broadband_outage, cancel_broadband, new_connection, new_connection_status, plan_change, billing_dispute, \
duplicate_bill, complaint_status, engineer_visit, dth_no_signal, mobile_no_signal, mobile_data_slow, mobile_port, address_change, app_login, slow_speed, generic_support), \
confidence (0 to 1), reason (under 20 words), unclear (true when the request names no service or no outcome), \
route (an array of {menu, digit} objects; menus are root, technical, retention, sales, billing, complaint). \
An upgrade, a speed increase, or a change to the customer's existing plan is plan_change, never new_connection. \
A mobile with no signal is mobile_no_signal, never dth_no_signal. Slow mobile data is mobile_data_slow, never slow_speed. \
Use generic_support and unclear=true when the request cannot be mapped. Never guess broadband.";

fn planner_prompt(request: &str) -> String {
    let examples = [
        (
            "My DTH set-top box shows no signal and the TV is blank.",
            r#"{"company":"Airtel","service":"dth","intent":"dth_no_signal","confidence":0.93,"reason":"DTH no signal","unclear":false,"route":[{"menu":"root","digit":"6"}]}"#,
        ),
        (
            "My mobile has no signal.",
            r#"{"company":"","service":"mobile","intent":"mobile_no_signal","confidence":0.93,"reason":"mobile network signal lost","unclear":false,"route":[{"menu":"root","digit":"5"},{"menu":"technical","digit":"1"}]}"#,
        ),
        (
            "My mobile internet is slow.",
            r#"{"company":"","service":"mobile","intent":"mobile_data_slow","confidence":0.92,"reason":"slow mobile data needs a data speed test","unclear":false,"route":[{"menu":"root","digit":"5"},{"menu":"technical","digit":"1"}]}"#,
        ),
        (
            "I need to change my address on the account.",
            r#"{"company":"Airtel","service":"broadband","intent":"address_change","confidence":0.9,"reason":"address change","unclear":false,"route":[{"menu":"root","digit":"8"}]}"#,
        ),
        (
            "I want to port my mobile number to another network.",
            r#"{"company":"Jio","service":"mobile","intent":"mobile_port","confidence":0.92,"reason":"mobile port request","unclear":false,"route":[{"menu":"root","digit":"2"},{"menu":"retention","digit":"1"}]}"#,
        ),
        (
            "What is the status of my new connection order?",
            r#"{"company":"Airtel","service":"broadband","intent":"new_connection_status","confidence":0.9,"reason":"order status check","unclear":false,"route":[{"menu":"root","digit":"1"},{"menu":"sales","digit":"2"}]}"#,
        ),
        (
            "I want to upgrade my broadband plan to a higher speed.",
            r#"{"company":"Airtel","service":"broadband","intent":"plan_change","confidence":0.92,"reason":"speed upgrade on the existing plan","unclear":false,"route":[{"menu":"root","digit":"2"},{"menu":"retention","digit":"2"}]}"#,
        ),
        (
            "The Airtel app is not logging in.",
            r#"{"company":"Airtel","service":"mobile","intent":"app_login","confidence":0.88,"reason":"app login failure","unclear":false,"route":[{"menu":"root","digit":"5"},{"menu":"technical","digit":"8"}]}"#,
        ),
        (
            "Please send me the duplicate bill for October.",
            r#"{"company":"Airtel","service":"broadband","intent":"duplicate_bill","confidence":0.9,"reason":"duplicate bill copy","unclear":false,"route":[{"menu":"root","digit":"3"},{"menu":"billing","digit":"3"}]}"#,
        ),
        (
            "My Jio broadband is down and I need a credit.",
            r#"{"company":"Jio","service":"broadband","intent":"broadband_outage","confidence":0.94,"reason":"broadband outage with credit","unclear":false,"route":[{"menu":"root","digit":"5"},{"menu":"technical","digit":"2"}]}"#,
        ),
        (
            "Cancel my subscription from airtel.",
            r#"{"company":"Airtel","service":"broadband","intent":"cancel_broadband","confidence":0.95,"reason":"cancel the subscription","unclear":false,"route":[{"menu":"root","digit":"2"},{"menu":"retention","digit":"1"}]}"#,
        ),
        (
            "My wifi isn't working please help.",
            r#"{"company":"Airtel","service":"broadband","intent":"broadband_outage","confidence":0.9,"reason":"wifi not working, needs a fault repair","unclear":false,"route":[{"menu":"root","digit":"5"},{"menu":"technical","digit":"2"}]}"#,
        ),
        (
            "My wifi is slow please fix.",
            r#"{"company":"Airtel","service":"broadband","intent":"slow_speed","confidence":0.92,"reason":"slow wifi needs a speed test","unclear":false,"route":[{"menu":"root","digit":"5"},{"menu":"technical","digit":"8"}]}"#,
        ),
        (
            "I want to downgrade my plan to a cheaper one.",
            r#"{"company":"Airtel","service":"broadband","intent":"plan_change","confidence":0.9,"reason":"downgrade to a cheaper plan","unclear":false,"route":[{"menu":"root","digit":"2"},{"menu":"retention","digit":"2"}]}"#,
        ),
        (
            "My broadband bill is higher than the plan I bought.",
            r#"{"company":"Airtel","service":"broadband","intent":"billing_dispute","confidence":0.9,"reason":"billing complaint about the plan price","unclear":false,"route":[{"menu":"root","digit":"3"},{"menu":"billing","digit":"1"}]}"#,
        ),
        (
            "I need help with my broadband account.",
            r#"{"company":"Airtel","service":"broadband","intent":"generic_support","confidence":0.7,"reason":"a service request with no named outcome","unclear":false,"route":[{"menu":"root","digit":"2"}]}"#,
        ),
        (
            "Please fix it.",
            r#"{"company":"","service":"generic","intent":"generic_support","confidence":0.2,"reason":"no service or outcome named","unclear":true,"route":[{"menu":"root","digit":"2"}]}"#,
        ),
    ];
    let mut text = String::from("Examples. Return exactly the same fields.\n");
    for (request, draft) in examples {
        text.push_str(&format!("request: {request}\ndraft: {draft}\n"));
    }
    text.push_str("\nrequest: ");
    text.push_str(request);
    text.push_str("\ndraft:");
    text
}

fn parse_draft(body: &str) -> Result<PlanDraft, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|error| format!("chat envelope: {error}"))?;
    let content = value["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default();
    let start = content.find('{').ok_or("no JSON object in the reply")?;
    let end = content.rfind('}').ok_or("no closing brace in the reply")?;
    if end <= start {
        return Err("empty JSON object".into());
    }
    serde_json::from_str(&content[start..=end]).map_err(|error| error.to_string())
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<WireMessage<'a>>,
    temperature: f32,
    max_tokens: u32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
    chat_template_kwargs: ChatTemplateKwargs,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct ResponseFormat {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct ChatTemplateKwargs {
    enable_thinking: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use seedha_core::scenario::ScenarioId;

    #[test]
    fn a_model_reply_is_parsed_into_a_draft() {
        let body = r#"{"choices":[{"message":{"content":"{\"company\":\"Jio\",\"service\":\"broadband\",\"intent\":\"broadband_outage\",\"confidence\":0.9,\"reason\":\"outage\",\"unclear\":false,\"route\":[{\"menu\":\"root\",\"digit\":\"5\"},{\"menu\":\"technical\",\"digit\":\"2\"}]}"}}]}"#;
        let draft = parse_draft(body).expect("draft");
        assert_eq!(draft.company, "Jio");
        assert_eq!(draft.intent, "broadband_outage");
        assert_eq!(draft.route.len(), 2);
    }

    #[test]
    fn a_markdown_wrapped_reply_is_still_parsed() {
        let body = r#"{"choices":[{"message":{"content":"```json\n{\"intent\":\"dth_no_signal\",\"unclear\":false}\n```"}}]}"#;
        let draft = parse_draft(body).expect("draft");
        assert_eq!(
            ScenarioId::from_key(&draft.intent),
            Some(ScenarioId::DthNoSignal)
        );
    }

    #[test]
    fn the_prompt_names_every_intent() {
        let prompt = format!("{SYSTEM_PROMPT} {}", planner_prompt("my request"));
        for id in ScenarioId::ALL {
            assert!(
                prompt.contains(id.as_str()),
                "the prompt omits {}",
                id.as_str()
            );
        }
    }

    #[test]
    fn the_fallback_for_an_unseen_request_is_not_broadband() {
        let planned = fallback("something unusual happened", "test", Instant::now());
        assert_eq!(planned.plan.id, ScenarioId::GenericSupport);
        assert!(planned.source.contains("fallback"));
        assert!(planned.assessment.contains("did not name"));
    }

    #[test]
    fn the_fallback_does_not_cancel_a_disconnecting_service() {
        let planned = fallback(
            "My corporate VPN keeps disconnecting every ten minutes.",
            "test",
            Instant::now(),
        );
        assert_eq!(planned.plan.id, ScenarioId::GenericSupport);
        assert_eq!(planned.plan.outcome.label, "CASE");
        assert!(planned.confidence.is_none());
    }
}
