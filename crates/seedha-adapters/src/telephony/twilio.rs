use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::Utc;
use seedha_core::leg::EndReason;
use seedha_core::menu::MenuItem;
use seedha_core::EntryPoint;
use serde::Deserialize;
use tokio::sync::broadcast;
use uuid::Uuid;

use super::{AudioClip, LegHandle, Telephony, TelephonyError, TelephonyEvent};

const CHANNEL_CAPACITY: usize = 256;
const TWILIO_API_BASE: &str = "https://api.twilio.com/2010-04-01";

pub struct TwilioConfig {
    pub account_sid: String,
    pub auth_token: String,
    pub from_number: String,
    pub webhook_base_url: String,
    /// Maps the opaque graph channel to an E.164 number. A channel that is
    /// already an E.164 number is accepted without a mapping.
    pub numbers: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateCall {
    pub to: String,
    pub from: String,
    pub url: String,
    pub status_callback: String,
}

#[async_trait]
pub trait TwilioHttp: Send + Sync {
    async fn create_call(&self, call: &CreateCall) -> Result<String, TelephonyError>;
    async fn redirect_call(&self, call_sid: &str, twiml: &str) -> Result<(), TelephonyError>;
    async fn complete_call(&self, call_sid: &str) -> Result<(), TelephonyError>;
}

pub struct TwilioTelephony {
    http: Arc<dyn TwilioHttp>,
    from_number: String,
    webhook_base_url: String,
    numbers: HashMap<String, String>,
    sender: broadcast::Sender<TelephonyEvent>,
    legs: Mutex<HashMap<LegHandle, String>>,
}

impl TwilioTelephony {
    pub fn new(config: TwilioConfig) -> Self {
        let TwilioConfig {
            account_sid,
            auth_token,
            from_number,
            webhook_base_url,
            numbers,
        } = config;
        let http = ReqwestTwilioHttp::new(account_sid, auth_token);

        Self::from_parts(Arc::new(http), from_number, webhook_base_url, numbers)
    }

    pub fn with_http(config: TwilioConfig, http: Arc<dyn TwilioHttp>) -> Self {
        Self::from_parts(
            http,
            config.from_number,
            config.webhook_base_url,
            config.numbers,
        )
    }

    fn from_parts(
        http: Arc<dyn TwilioHttp>,
        from_number: String,
        webhook_base_url: String,
        numbers: HashMap<String, String>,
    ) -> Self {
        let (sender, _) = broadcast::channel(CHANNEL_CAPACITY);

        Self {
            http,
            from_number,
            webhook_base_url: webhook_base_url.trim_end_matches('/').to_string(),
            numbers,
            sender,
            legs: Mutex::new(HashMap::new()),
        }
    }

    fn number_for(&self, channel: &str) -> Result<String, TelephonyError> {
        self.numbers
            .get(channel)
            .cloned()
            .or_else(|| channel.starts_with('+').then(|| channel.to_string()))
            .ok_or_else(|| {
                TelephonyError::Message(format!("twilio: no number mapped for channel {channel}"))
            })
    }

    pub fn handle_webhook(&self, payload: &str) -> Result<(), TelephonyError> {
        let webhook: TwilioWebhook = serde_json::from_str(payload)
            .map_err(|err| TelephonyError::Message(format!("invalid twilio webhook: {err}")))?;
        let leg = self.leg_for_sid(&webhook.call_sid)?;
        let event = webhook.into_event(leg)?;

        // A webhook must succeed even when nobody is listening yet.
        let _ = self.sender.send(event);
        Ok(())
    }

    fn leg_for_sid(&self, call_sid: &str) -> Result<LegHandle, TelephonyError> {
        self.legs
            .lock()
            .expect("twilio leg map")
            .iter()
            .find(|(_, sid)| sid.as_str() == call_sid)
            .map(|(leg, _)| *leg)
            .ok_or_else(|| TelephonyError::Message(format!("unknown twilio call {call_sid}")))
    }

    fn call_sid(&self, handle: &LegHandle) -> Result<String, TelephonyError> {
        self.legs
            .lock()
            .expect("twilio leg map")
            .get(handle)
            .cloned()
            .ok_or(TelephonyError::UnknownLeg(*handle))
    }

    async fn place_call(&self, to: String) -> Result<LegHandle, TelephonyError> {
        let handle = LegHandle::new(Uuid::new_v4());
        let call = CreateCall {
            to,
            from: self.from_number.clone(),
            url: format!("{}/twilio/voice?leg={handle}", self.webhook_base_url),
            status_callback: format!("{}/twilio/status?leg={handle}", self.webhook_base_url),
        };

        let call_sid = self.http.create_call(&call).await?;

        self.legs
            .lock()
            .expect("twilio leg map")
            .insert(handle, call_sid);

        Ok(handle)
    }
}

#[async_trait]
impl Telephony for TwilioTelephony {
    async fn dial(
        &self,
        _request_id: Uuid,
        entry: &EntryPoint,
    ) -> Result<LegHandle, TelephonyError> {
        self.place_call(self.number_for(&entry.channel)?).await
    }

    async fn dial_user(&self, _request_id: Uuid, phone: &str) -> Result<LegHandle, TelephonyError> {
        if phone.trim().is_empty() {
            return Err(TelephonyError::Message(
                "twilio: the user phone is empty".into(),
            ));
        }

        self.place_call(phone.to_string()).await
    }

    async fn press(&self, handle: &LegHandle, digit: char) -> Result<(), TelephonyError> {
        if !is_dtmf(digit) {
            return Err(TelephonyError::Message(format!("invalid digit {digit}")));
        }

        let call_sid = self.call_sid(handle)?;
        self.http
            .redirect_call(&call_sid, &twiml::play_digits(digit))
            .await
    }

    async fn speak(&self, handle: &LegHandle, clip: AudioClip) -> Result<(), TelephonyError> {
        // Twilio needs a public URL for audio; the speech contract carries text bytes.
        let text = String::from_utf8(clip.bytes).map_err(|_| {
            TelephonyError::Message("twilio: the speech clip is not utf-8 text".into())
        })?;

        let call_sid = self.call_sid(handle)?;
        self.http.redirect_call(&call_sid, &twiml::say(&text)).await
    }

    async fn bridge(&self, agent: &LegHandle, user: &LegHandle) -> Result<(), TelephonyError> {
        let agent_sid = self.call_sid(agent)?;
        let user_sid = self.call_sid(user)?;
        let conference = twiml::conference(&conference_name(agent));

        self.http.redirect_call(&agent_sid, &conference).await?;
        self.http.redirect_call(&user_sid, &conference).await
    }

    async fn hangup(&self, handle: &LegHandle) -> Result<(), TelephonyError> {
        let call_sid = self.call_sid(handle)?;
        self.http.complete_call(&call_sid).await
    }

    fn subscribe(&self) -> broadcast::Receiver<TelephonyEvent> {
        self.sender.subscribe()
    }
}

fn is_dtmf(digit: char) -> bool {
    digit.is_ascii_digit() || digit == '*' || digit == '#'
}

fn conference_name(agent: &LegHandle) -> String {
    format!("seedha-{agent}")
}

pub mod twiml {
    pub fn play_digits(digit: char) -> String {
        format!(r#"<Response><Play digits="{digit}"/></Response>"#)
    }

    pub fn say(text: &str) -> String {
        format!("<Response><Say>{}</Say></Response>", escape(text))
    }

    pub fn conference(name: &str) -> String {
        format!(
            "<Response><Dial><Conference>{}</Conference></Dial></Response>",
            escape(name)
        )
    }

    fn escape(text: &str) -> String {
        let mut escaped = String::with_capacity(text.len());

        for ch in text.chars() {
            match ch {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '"' => escaped.push_str("&quot;"),
                '\'' => escaped.push_str("&apos;"),
                other => escaped.push(other),
            }
        }

        escaped
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TwilioWebhook {
    #[serde(rename = "CallSid")]
    pub call_sid: String,
    #[serde(rename = "CallStatus", default)]
    pub call_status: Option<String>,
    #[serde(default)]
    pub prompt: Option<TwilioPrompt>,
    #[serde(default)]
    pub reason: Option<EndReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TwilioPrompt {
    pub text: String,
    #[serde(default)]
    pub options: Vec<MenuItem>,
}

impl TwilioWebhook {
    fn into_event(self, leg: LegHandle) -> Result<TelephonyEvent, TelephonyError> {
        if let Some(prompt) = self.prompt {
            return Ok(TelephonyEvent::Prompt {
                leg,
                text: prompt.text,
                options: prompt.options,
            });
        }

        match self.call_status.as_deref() {
            Some("in-progress" | "answered") => Ok(TelephonyEvent::Answered {
                leg,
                at: Utc::now(),
            }),
            Some("completed") => Ok(TelephonyEvent::Ended {
                leg,
                reason: self.reason.unwrap_or(EndReason::Completed),
            }),
            Some("busy" | "failed" | "no-answer" | "canceled" | "cancelled") => {
                Ok(TelephonyEvent::Ended {
                    leg,
                    reason: self.reason.unwrap_or(EndReason::Dropped),
                })
            }
            Some(other) => Err(TelephonyError::Message(format!(
                "unknown twilio call status {other}"
            ))),
            None => Err(TelephonyError::Message(
                "the twilio webhook has no prompt or call status".into(),
            )),
        }
    }
}

pub struct ReqwestTwilioHttp {
    client: reqwest::Client,
    account_sid: String,
    auth_token: String,
    api_base: String,
}

impl ReqwestTwilioHttp {
    pub fn new(account_sid: impl Into<String>, auth_token: impl Into<String>) -> Self {
        Self::with_api_base(account_sid, auth_token, TWILIO_API_BASE)
    }

    pub fn with_api_base(
        account_sid: impl Into<String>,
        auth_token: impl Into<String>,
        api_base: impl Into<String>,
    ) -> Self {
        Self {
            client: reqwest::Client::new(),
            account_sid: account_sid.into(),
            auth_token: auth_token.into(),
            api_base: api_base.into(),
        }
    }

    fn calls_url(&self) -> String {
        format!(
            "{}/Accounts/{}/Calls.json",
            self.api_base.trim_end_matches('/'),
            self.account_sid
        )
    }

    fn call_url(&self, call_sid: &str) -> String {
        format!(
            "{}/Accounts/{}/Calls/{call_sid}.json",
            self.api_base.trim_end_matches('/'),
            self.account_sid
        )
    }
}

#[async_trait]
impl TwilioHttp for ReqwestTwilioHttp {
    async fn create_call(&self, call: &CreateCall) -> Result<String, TelephonyError> {
        let response = self
            .client
            .post(self.calls_url())
            .basic_auth(&self.account_sid, Some(&self.auth_token))
            .form(&[
                ("To", call.to.as_str()),
                ("From", call.from.as_str()),
                ("Url", call.url.as_str()),
                ("StatusCallback", call.status_callback.as_str()),
            ])
            .send()
            .await
            .map_err(http_error)?;

        check_status("create call", response.status())?;

        let body: CreateCallResponse = response.json().await.map_err(http_error)?;
        Ok(body.sid)
    }

    async fn redirect_call(&self, call_sid: &str, twiml: &str) -> Result<(), TelephonyError> {
        let response = self
            .client
            .post(self.call_url(call_sid))
            .basic_auth(&self.account_sid, Some(&self.auth_token))
            .form(&[("Twiml", twiml)])
            .send()
            .await
            .map_err(http_error)?;

        check_status("redirect call", response.status())
    }

    async fn complete_call(&self, call_sid: &str) -> Result<(), TelephonyError> {
        let response = self
            .client
            .post(self.call_url(call_sid))
            .basic_auth(&self.account_sid, Some(&self.auth_token))
            .form(&[("Status", "completed")])
            .send()
            .await
            .map_err(http_error)?;

        check_status("complete call", response.status())
    }
}

#[derive(Debug, Deserialize)]
struct CreateCallResponse {
    sid: String,
}

fn check_status(action: &str, status: reqwest::StatusCode) -> Result<(), TelephonyError> {
    if status.is_success() {
        Ok(())
    } else {
        Err(TelephonyError::Message(format!(
            "twilio: {action} failed with HTTP {status}"
        )))
    }
}

fn http_error(error: reqwest::Error) -> TelephonyError {
    TelephonyError::Message(format!("twilio: {error}"))
}
