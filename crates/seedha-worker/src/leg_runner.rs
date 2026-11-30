use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use seedha_adapters::model::ModelClient;
use seedha_adapters::speech::{Speech, Voice};
use seedha_adapters::telephony::{AudioChunk, Denoiser, LegHandle, Telephony, TelephonyEvent};
use seedha_core::{
    classify_department_reply, classify_turn, consent_gate, extract_outcome, fast_path,
    generate_brief, parse_menu, AgentOutcome, CallAgent, ConsentRecord, Decision, EndReason,
    EntryPoint, EscalationLevel, Field, Goal, LegAction, LegEvent, LegState, LegStateMachine, Menu,
    Outcome, TurnKind, Verification,
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};
use tokio::time;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::writer::{CallEventKind, CallEventRecord};

const DIAL_TIMEOUT: Duration = Duration::from_secs(30);
// The measured 4B p95 is 814 ms and the 9B p95 is 1468 ms. 1500 ms leaves
// room for the slower model without stretching the IVR's five-second window.
const MODEL_TIMEOUT: Duration = Duration::from_millis(1500);
const TICK: Duration = Duration::from_secs(1);
const BRIDGE_WINDOW_S: u32 = 30;

#[derive(Debug, Clone, PartialEq)]
pub enum LegOutcome {
    Human {
        leg: LegHandle,
        entry: EntryPoint,
        at: DateTime<Utc>,
        elapsed_s: u32,
    },
    Bridged {
        leg: LegHandle,
        entry: EntryPoint,
        elapsed_s: u32,
        brief: Option<String>,
        outcome: Option<Outcome>,
    },
    Escalated {
        leg: LegHandle,
        level: EscalationLevel,
        elapsed_s: u32,
    },
    Ended {
        leg: LegHandle,
        reason: EndReason,
        elapsed_s: u32,
    },
    Cancelled {
        leg: Option<LegHandle>,
        entry: EntryPoint,
    },
    Failed {
        leg: Option<LegHandle>,
        entry: EntryPoint,
        error: String,
    },
}

impl LegOutcome {
    pub fn leg(&self) -> Option<LegHandle> {
        match self {
            Self::Human { leg, .. }
            | Self::Bridged { leg, .. }
            | Self::Escalated { leg, .. }
            | Self::Ended { leg, .. } => Some(*leg),
            Self::Cancelled { leg, .. } | Self::Failed { leg, .. } => *leg,
        }
    }

    pub fn is_human(&self) -> bool {
        matches!(self, Self::Human { .. })
    }

    pub fn is_bridged(&self) -> bool {
        matches!(self, Self::Bridged { .. })
    }
}

pub struct LegRunner {
    pub request_id: Uuid,
    pub leg_id: Uuid,
    pub entry: EntryPoint,
    pub telephony: Arc<dyn Telephony>,
    pub speech: Arc<dyn Speech>,
    pub model: Arc<dyn ModelClient>,
    pub cancel: CancellationToken,
    pub user_leg: Option<LegHandle>,
    pub consent: Option<ConsentRecord>,
    pub user_phone: String,
    pub today: NaiveDate,
    pub events: Option<mpsc::UnboundedSender<CallEventRecord>>,
}

impl LegRunner {
    pub fn new(
        request_id: Uuid,
        leg_id: Uuid,
        entry: EntryPoint,
        telephony: Arc<dyn Telephony>,
        speech: Arc<dyn Speech>,
        model: Arc<dyn ModelClient>,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            request_id,
            leg_id,
            entry,
            telephony,
            speech,
            model,
            cancel,
            user_leg: None,
            consent: None,
            user_phone: String::new(),
            today: Utc::now().date_naive(),
            events: None,
        }
    }

    pub fn with_user_leg(mut self, user_leg: LegHandle) -> Self {
        self.user_leg = Some(user_leg);
        self
    }

    pub fn with_consent(mut self, consent: Option<ConsentRecord>) -> Self {
        self.consent = consent;
        self
    }

    pub fn with_user_phone(mut self, phone: impl Into<String>) -> Self {
        self.user_phone = phone.into();
        self
    }

    pub fn with_today(mut self, today: NaiveDate) -> Self {
        self.today = today;
        self
    }

    pub fn with_events(mut self, events: mpsc::UnboundedSender<CallEventRecord>) -> Self {
        self.events = Some(events);
        self
    }

    pub async fn run(self) -> LegOutcome {
        let LegRunner {
            request_id,
            leg_id,
            entry,
            telephony,
            speech,
            model,
            cancel,
            user_leg,
            consent,
            today,
            events: event_sink,
            ..
        } = self;

        let entry_for_outcome = entry.clone();

        if let Err(error) = consent_gate(consent.as_ref()) {
            let message = format!("consent gate: {error}");
            emit_ended(&event_sink, request_id, leg_id, "failed", 0, Some(&message));
            return LegOutcome::Failed {
                leg: None,
                entry: entry_for_outcome,
                error: message,
            };
        }

        let telephony_events = telephony.subscribe();
        let started = time::Instant::now();

        let dial = tokio::select! {
            _ = cancel.cancelled() => {
                emit_ended(&event_sink, request_id, leg_id, "cancelled", 0, None);
                return LegOutcome::Cancelled {
                    leg: None,
                    entry: entry_for_outcome,
                };
            }
            result = time::timeout(DIAL_TIMEOUT, telephony.dial(request_id, &entry)) => result,
        };

        let handle = match dial {
            Ok(Ok(handle)) => handle,
            Ok(Err(error)) => {
                let message = error.to_string();
                emit_ended(&event_sink, request_id, leg_id, "failed", 0, Some(&message));
                return LegOutcome::Failed {
                    leg: None,
                    entry: entry_for_outcome,
                    error: message,
                };
            }
            Err(_) => {
                emit_ended(
                    &event_sink,
                    request_id,
                    leg_id,
                    "failed",
                    0,
                    Some("dial timed out"),
                );
                return LegOutcome::Failed {
                    leg: None,
                    entry: entry_for_outcome,
                    error: "dial timed out".into(),
                };
            }
        };

        let machine = LegStateMachine::new()
            .with_department(entry.department.clone())
            .with_level(entry.level);
        let goal = Goal {
            company: entry.company.clone(),
            issue: entry.issue_kind.clone(),
            target_department: entry.department.clone(),
            desired_outcome: entry.ask_template.clone(),
        };

        let outcome = ActiveLeg {
            request_id,
            leg_id,
            event_sink: event_sink.clone(),
            entry,
            telephony,
            speech,
            model,
            cancel,
            user_leg,
            handle,
            machine,
            agent: CallAgent::new(goal),
            events: telephony_events,
            denoiser: Denoiser::new(),
            last_menu_prompt: None,
            last_at_ms: 0,
            started,
            human_emitted: false,
            verification: VerificationState::AwaitingHuman,
            bridged_at_s: None,
            today,
            brief: None,
            outcome: None,
            outcome_transcript: String::new(),
        }
        .drive()
        .await;

        if let Some((reason, elapsed_s, error)) = terminal_end(&outcome, started) {
            emit_ended(
                &event_sink,
                request_id,
                leg_id,
                reason,
                elapsed_s,
                error.as_deref(),
            );
        }

        outcome
    }
}

struct ActiveLeg {
    request_id: Uuid,
    leg_id: Uuid,
    event_sink: Option<mpsc::UnboundedSender<CallEventRecord>>,
    entry: EntryPoint,
    telephony: Arc<dyn Telephony>,
    speech: Arc<dyn Speech>,
    model: Arc<dyn ModelClient>,
    cancel: CancellationToken,
    user_leg: Option<LegHandle>,
    handle: LegHandle,
    machine: LegStateMachine,
    agent: CallAgent,
    events: broadcast::Receiver<TelephonyEvent>,
    denoiser: Denoiser,
    last_menu_prompt: Option<String>,
    last_at_ms: u64,
    started: time::Instant,
    human_emitted: bool,
    verification: VerificationState,
    bridged_at_s: Option<u32>,
    today: NaiveDate,
    brief: Option<String>,
    outcome: Option<Outcome>,
    outcome_transcript: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VerificationState {
    AwaitingHuman,
    AwaitingReply { repeats: u8 },
    Confirmed,
}

enum Wake {
    Cancel,
    Tick,
    Telephony(Result<TelephonyEvent, broadcast::error::RecvError>),
}

impl ActiveLeg {
    fn emit(&self, kind: CallEventKind, payload: Value) {
        let Some(sender) = &self.event_sink else {
            return;
        };

        let _ = sender.send(CallEventRecord::new(
            self.request_id,
            self.leg_id,
            Utc::now(),
            kind,
            payload,
        ));
    }

    async fn drive(mut self) -> LegOutcome {
        let mut ticker = time::interval_at(time::Instant::now() + TICK, TICK);

        loop {
            let wake = tokio::select! {
                _ = self.cancel.cancelled() => Wake::Cancel,
                _ = ticker.tick() => Wake::Tick,
                received = self.events.recv() => Wake::Telephony(received),
            };

            match wake {
                Wake::Cancel => {
                    self.telephony.hangup(&self.handle).await.ok();
                    return LegOutcome::Cancelled {
                        leg: Some(self.handle),
                        entry: self.entry.clone(),
                    };
                }
                Wake::Tick => {
                    let elapsed_s = self.elapsed_s();
                    self.agent.tick(1);
                    let actions = self.machine.on_event(LegEvent::Tick { elapsed_s });
                    if let Some(outcome) = self.execute_actions(actions).await {
                        return outcome;
                    }

                    if let Some(outcome) = self.bridge_window_outcome(elapsed_s) {
                        return outcome;
                    }

                    if self.agent.belief().exhausted() {
                        let actions = self.machine.on_event(LegEvent::BudgetExhausted);
                        if let Some(outcome) = self.execute_actions(actions).await {
                            return outcome;
                        }
                    }
                }
                Wake::Telephony(Ok(event)) => {
                    if event.leg() != self.handle {
                        continue;
                    }
                    if let Some(outcome) = self.on_event(event).await {
                        return outcome;
                    }
                }
                Wake::Telephony(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                    tracing::warn!(
                        leg = %self.handle,
                        skipped,
                        "telephony stream lagged; continuing with the state machine"
                    );
                }
                Wake::Telephony(Err(broadcast::error::RecvError::Closed)) => {
                    if self.bridged_at_s.is_some() {
                        return self.bridged_outcome();
                    }

                    return LegOutcome::Ended {
                        leg: self.handle,
                        reason: EndReason::Dropped,
                        elapsed_s: self.elapsed_s(),
                    };
                }
            }
        }
    }

    async fn on_event(&mut self, event: TelephonyEvent) -> Option<LegOutcome> {
        match event {
            TelephonyEvent::Answered { at, .. } => {
                self.machine.on_event(LegEvent::Answered { at });
                self.emit(
                    CallEventKind::Answered,
                    json!({ "at": at, "state": self.machine.state() }),
                );
                None
            }
            TelephonyEvent::Prompt { text, options, .. } => {
                let actions = self.machine.on_event(LegEvent::Prompt {
                    text: text.clone(),
                    options: options.clone(),
                });
                self.emit(
                    CallEventKind::Prompt,
                    json!({
                        "text": &text,
                        "options": &options,
                        "state": self.machine.state(),
                    }),
                );
                if let Some(outcome) = self.execute_actions(actions).await {
                    return Some(outcome);
                }

                self.last_menu_prompt = Some(text.clone());
                let menu = Menu {
                    prompt: text.clone(),
                    items: options,
                };
                self.handle_menu_turn(&text, &menu).await
            }
            TelephonyEvent::HoldStarted { .. } => {
                self.machine.on_event(LegEvent::HoldStarted);
                self.emit(
                    CallEventKind::Hold,
                    json!({ "state": self.machine.state() }),
                );
                None
            }
            TelephonyEvent::Media { chunk, .. } => self.on_media(chunk).await,
            TelephonyEvent::Ended { reason, .. } => {
                if self.bridged_at_s.is_some() {
                    return Some(self.bridged_outcome());
                }

                self.machine.on_event(LegEvent::Ended { reason });
                Some(LegOutcome::Ended {
                    leg: self.handle,
                    reason,
                    elapsed_s: self.elapsed_s(),
                })
            }
        }
    }

    async fn on_media(&mut self, chunk: AudioChunk) -> Option<LegOutcome> {
        let (chunk, activity) = self.denoiser.process(chunk);

        let transcript = match self.speech.transcribe(chunk.clone()).await {
            Ok(transcript) => transcript,
            Err(error) => return Some(self.failed(error.to_string())),
        };

        self.last_at_ms = chunk.at_ms;

        if self.machine.state() == LegState::Bridged {
            return self.on_bridged_media(&transcript.text);
        }

        let turn = classify_turn(&transcript.text, activity.speech, activity.music);

        let actions = self.machine.on_event(LegEvent::AudioWindow {
            speech: activity.speech,
            music: activity.music,
            transcript: transcript.text.clone(),
        });
        if let Some(outcome) = self.execute_actions(actions).await {
            return Some(outcome);
        }

        if let VerificationState::AwaitingReply { repeats } = self.verification {
            return self.on_verification_reply(&transcript.text, repeats).await;
        }

        if self.verification == VerificationState::AwaitingHuman && self.human_reached() {
            self.verification = VerificationState::AwaitingReply { repeats: 0 };
            if !self.human_emitted {
                self.human_emitted = true;
                self.emit(
                    CallEventKind::HumanDetected,
                    json!({
                        "transcript": &transcript.text,
                        "target_department": &self.entry.department,
                        "elapsed_s": self.elapsed_s(),
                        "state": self.machine.state(),
                    }),
                );
            }

            return self
                .execute_actions(vec![LegAction::Speak(verification_question(
                    &self.entry.department,
                ))])
                .await;
        }

        if self.human_reached() {
            return None;
        }

        match turn {
            TurnKind::Menu => {
                if self.last_menu_prompt.as_deref() == Some(transcript.text.trim()) {
                    return None;
                }

                let menu = match self.machine.menu() {
                    Some(menu) if menu.prompt == transcript.text => menu.clone(),
                    _ => parse_menu(&transcript.text),
                };
                self.handle_menu_turn(&transcript.text, &menu).await
            }
            other => self.handle_agent_turn(&transcript.text, &other).await,
        }
    }

    fn on_bridged_media(&mut self, text: &str) -> Option<LegOutcome> {
        if !self.outcome_transcript.is_empty() {
            self.outcome_transcript.push(' ');
        }
        self.outcome_transcript.push_str(text);

        let outcome = extract_outcome(&self.outcome_transcript, self.today);
        if outcome.complaint_id.is_none() && outcome.promised_at.is_none() {
            return None;
        }

        self.outcome = Some(outcome.clone());
        self.emit(
            CallEventKind::Outcome,
            json!({
                "outcome": &outcome,
                "state": self.machine.state(),
            }),
        );

        Some(self.bridged_outcome())
    }

    async fn on_verification_reply(&mut self, reply: &str, repeats: u8) -> Option<LegOutcome> {
        match classify_department_reply(reply, &self.entry.department) {
            Verification::Confirmed => {
                self.verification = VerificationState::Confirmed;
                self.emit(
                    CallEventKind::Verified,
                    json!({
                        "ok": true,
                        "reply": reply,
                        "department": &self.entry.department,
                        "target_department": &self.entry.department,
                        "state": self.machine.state(),
                    }),
                );
                let actions = self
                    .machine
                    .on_event(LegEvent::DepartmentVerified { ok: true });
                self.execute_actions(actions).await
            }
            Verification::Rejected => self.reject_department(reply, "rejected", repeats).await,
            Verification::Unclear if repeats == 0 => {
                self.verification = VerificationState::AwaitingReply { repeats: 1 };
                self.execute_actions(vec![LegAction::Speak(verification_question(
                    &self.entry.department,
                ))])
                .await
            }
            Verification::Unclear => {
                self.reject_department(reply, "unclear twice", repeats)
                    .await
            }
        }
    }

    async fn reject_department(
        &mut self,
        reply: &str,
        reason: &str,
        repeats: u8,
    ) -> Option<LegOutcome> {
        self.verification = VerificationState::AwaitingHuman;
        self.emit(
            CallEventKind::Verified,
            json!({
                "ok": false,
                "reply": reply,
                "reason": reason,
                "repeats": repeats,
                "department": &self.entry.department,
                "target_department": &self.entry.department,
                "state": self.machine.state(),
            }),
        );
        let actions = self
            .machine
            .on_event(LegEvent::DepartmentVerified { ok: false });
        self.execute_actions(actions).await
    }

    async fn handle_menu_turn(&mut self, text: &str, menu: &Menu) -> Option<LegOutcome> {
        let fingerprint = menu.fingerprint();
        let mut proposed = None;

        if !self.agent.seen_menus().contains(&fingerprint) {
            proposed = fast_path(
                &goal_text(&self.agent.belief().goal),
                menu,
                self.agent.seen_menus(),
            );

            if proposed.is_none() {
                proposed = self.ask_model(menu).await;
            }
        }

        let outcome = self
            .agent
            .on_turn(text, &TurnKind::Menu, Some(menu), proposed);
        self.apply_agent_outcome(outcome, &TurnKind::Menu).await
    }

    async fn ask_model(&mut self, menu: &Menu) -> Option<Decision> {
        self.agent.note_model_call();

        match time::timeout(
            MODEL_TIMEOUT,
            self.model.decide(self.agent.belief(), Some(menu)),
        )
        .await
        {
            Ok(Ok(decision)) => Some(decision),
            Ok(Err(error)) => {
                tracing::warn!(
                    leg = %self.handle,
                    error = %error,
                    "model decision failed; falling back to the agent"
                );
                None
            }
            Err(_) => {
                tracing::warn!(
                    leg = %self.handle,
                    "model decision timed out; falling back to the agent"
                );
                None
            }
        }
    }

    async fn handle_agent_turn(&mut self, text: &str, turn: &TurnKind) -> Option<LegOutcome> {
        let menu = self.machine.menu().cloned();
        let outcome = self.agent.on_turn(text, turn, menu.as_ref(), None);
        self.apply_agent_outcome(outcome, turn).await
    }

    async fn apply_agent_outcome(
        &mut self,
        outcome: AgentOutcome,
        turn: &TurnKind,
    ) -> Option<LegOutcome> {
        match outcome {
            AgentOutcome::Act(decision) => {
                self.emit(
                    CallEventKind::Decision,
                    json!({ "decision": &decision, "state": self.machine.state() }),
                );
                let actions = self.machine.on_event(LegEvent::Decision { decision });
                if let Some(outcome) = self.execute_actions(actions).await {
                    return Some(outcome);
                }

                None
            }
            AgentOutcome::Ask(question) => {
                let decision = Decision::AskUser {
                    field: question.field,
                    prompt: question.prompt,
                };
                self.emit(
                    CallEventKind::Decision,
                    json!({ "decision": &decision, "state": self.machine.state() }),
                );
                let actions = self.machine.on_event(LegEvent::Decision { decision });
                self.execute_actions(actions).await
            }
            AgentOutcome::Done => {
                let reason = if matches!(turn, TurnKind::Voicemail) {
                    EndReason::Voicemail
                } else {
                    EndReason::Abandoned
                };

                self.telephony.hangup(&self.handle).await.ok();

                Some(LegOutcome::Ended {
                    leg: self.handle,
                    reason,
                    elapsed_s: self.elapsed_s(),
                })
            }
        }
    }

    async fn execute_actions(&mut self, actions: Vec<LegAction>) -> Option<LegOutcome> {
        for action in actions {
            if let Some(outcome) = self.execute(action).await {
                return Some(outcome);
            }
        }

        None
    }

    async fn execute(&mut self, action: LegAction) -> Option<LegOutcome> {
        self.emit(
            CallEventKind::Action,
            action_payload(&action, self.machine.state()),
        );

        match action {
            LegAction::Press(digit) => {
                if let Err(error) = self.press(digit).await {
                    return Some(self.failed(error));
                }
                self.last_menu_prompt = None;
                None
            }
            LegAction::PressSequence { digits, gap_ms } => {
                let mut digits = digits.chars().peekable();
                while let Some(digit) = digits.next() {
                    if let Err(error) = self.press(digit).await {
                        return Some(self.failed(error));
                    }

                    if digits.peek().is_some() {
                        time::sleep(Duration::from_millis(u64::from(gap_ms))).await;
                    }
                }
                self.last_menu_prompt = None;
                None
            }
            LegAction::Speak(text) => {
                if let Err(error) = self.speak(&text).await {
                    return Some(self.failed(error));
                }
                None
            }
            // Waiting is what the select loop already does. Sleeping here would
            // hold the leg's event stream and drop prompts that arrive sooner.
            LegAction::Wait(_) => None,
            LegAction::RequestTransfer { department } => {
                let text = format!("Could you transfer me to the {department} team, please?");
                if let Err(error) = self.speak(&text).await {
                    return Some(self.failed(error));
                }
                None
            }
            LegAction::Escalate(level) => {
                let text = format!(
                    "I need to escalate this call to the {} desk.",
                    level_name(level)
                );
                if let Err(error) = self.speak(&text).await {
                    return Some(self.failed(error));
                }

                self.telephony.hangup(&self.handle).await.ok();

                Some(LegOutcome::Escalated {
                    leg: self.handle,
                    level,
                    elapsed_s: self.elapsed_s(),
                })
            }
            LegAction::Bridge => {
                let Some(user_leg) = self.user_leg else {
                    return Some(self.failed("bridge action without a user leg"));
                };

                let complaint_id = self
                    .agent
                    .belief()
                    .fact(&Field::ComplaintId)
                    .map(str::to_string);
                let brief = generate_brief(
                    &self.agent.belief().goal,
                    &self.entry.department,
                    complaint_id.as_deref(),
                    &self.entry.ask_template,
                );
                self.brief = Some(brief.clone());
                self.emit(
                    CallEventKind::Brief,
                    json!({
                        "text": &brief,
                        "department": &self.entry.department,
                        "complaint_id": complaint_id,
                        "state": self.machine.state(),
                    }),
                );

                if let Err(error) = self.speak_to(&user_leg, &brief).await {
                    return Some(self.failed(error));
                }

                if let Err(error) = self.telephony.bridge(&self.handle, &user_leg).await {
                    return Some(self.failed(error.to_string()));
                }

                self.machine.on_event(LegEvent::Bridged);
                self.emit(
                    CallEventKind::Bridged,
                    json!({
                        "department": &self.entry.department,
                        "state": self.machine.state(),
                    }),
                );
                self.bridged_at_s = Some(self.elapsed_s());

                None
            }
            LegAction::End(reason) => {
                self.telephony.hangup(&self.handle).await.ok();
                Some(LegOutcome::Ended {
                    leg: self.handle,
                    reason,
                    elapsed_s: self.elapsed_s(),
                })
            }
        }
    }

    async fn press(&self, digit: char) -> Result<(), String> {
        self.telephony
            .press(&self.handle, digit)
            .await
            .map_err(|error| error.to_string())
    }

    async fn speak(&self, text: &str) -> Result<(), String> {
        self.speak_to(&self.handle, text).await
    }

    async fn speak_to(&self, handle: &LegHandle, text: &str) -> Result<(), String> {
        let clip = self
            .speech
            .synthesize(text, Voice::default())
            .await
            .map_err(|error| error.to_string())?;

        self.telephony
            .speak(handle, clip)
            .await
            .map_err(|error| error.to_string())
    }

    fn human_reached(&self) -> bool {
        matches!(
            self.machine.state(),
            LegState::HumanDetected
                | LegState::VerifyingDepartment
                | LegState::Bridging
                | LegState::Bridged
        )
    }

    fn bridge_window_outcome(&self, elapsed_s: u32) -> Option<LegOutcome> {
        let bridged_at = self.bridged_at_s?;
        if elapsed_s >= bridged_at.saturating_add(BRIDGE_WINDOW_S) {
            return Some(self.bridged_outcome());
        }

        None
    }

    fn bridged_outcome(&self) -> LegOutcome {
        LegOutcome::Bridged {
            leg: self.handle,
            entry: self.entry.clone(),
            elapsed_s: self.elapsed_s(),
            brief: self.brief.clone(),
            outcome: self.outcome.clone(),
        }
    }

    fn failed(&self, error: impl Into<String>) -> LegOutcome {
        LegOutcome::Failed {
            leg: Some(self.handle),
            entry: self.entry.clone(),
            error: error.into(),
        }
    }

    fn elapsed_s(&self) -> u32 {
        if self.last_at_ms > 0 {
            u32::try_from(self.last_at_ms / 1_000).unwrap_or(u32::MAX)
        } else {
            u32::try_from(self.started.elapsed().as_secs()).unwrap_or(u32::MAX)
        }
    }
}

fn goal_text(goal: &Goal) -> String {
    format!(
        "{} {} {}",
        goal.issue.as_str(),
        goal.target_department,
        goal.desired_outcome
    )
}

fn level_name(level: EscalationLevel) -> &'static str {
    match level {
        EscalationLevel::FrontLine => "front line",
        EscalationLevel::Nodal => "nodal",
        EscalationLevel::Appellate => "appellate",
    }
}

fn verification_question(department: &str) -> String {
    format!("Am I through to the {department} team?")
}

fn end_reason_name(reason: EndReason) -> &'static str {
    match reason {
        EndReason::Completed => "completed",
        EndReason::BudgetExhausted => "budget_exhausted",
        EndReason::Voicemail => "voicemail",
        EndReason::NoHuman => "no_human",
        EndReason::Dropped => "dropped",
        EndReason::Cancelled => "cancelled",
        EndReason::Abandoned => "abandoned",
    }
}

fn action_payload(action: &LegAction, state: LegState) -> Value {
    match action {
        LegAction::Press(digit) => {
            json!({ "action": "press", "digit": digit.to_string(), "state": state })
        }
        LegAction::PressSequence { digits, gap_ms } => json!({
            "action": "press_sequence",
            "digits": digits,
            "gap_ms": gap_ms,
            "state": state,
        }),
        LegAction::Speak(text) => json!({ "action": "speak", "text": text, "state": state }),
        LegAction::Wait(seconds) => {
            json!({ "action": "wait", "seconds": seconds, "state": state })
        }
        LegAction::RequestTransfer { department } => json!({
            "action": "request_transfer",
            "department": department,
            "state": state,
        }),
        LegAction::Escalate(level) => json!({
            "action": "escalate",
            "level": level_name(*level),
            "state": state,
        }),
        LegAction::Bridge => json!({ "action": "bridge", "state": state }),
        LegAction::End(reason) => json!({
            "action": "end",
            "reason": end_reason_name(*reason),
            "state": state,
        }),
    }
}

fn terminal_end(
    outcome: &LegOutcome,
    started: time::Instant,
) -> Option<(&'static str, u32, Option<String>)> {
    let wall_elapsed = u32::try_from(started.elapsed().as_secs()).unwrap_or(u32::MAX);

    match outcome {
        LegOutcome::Human { .. } | LegOutcome::Bridged { .. } => None,
        LegOutcome::Escalated { elapsed_s, .. } => Some(("escalated", *elapsed_s, None)),
        LegOutcome::Ended {
            reason, elapsed_s, ..
        } => Some((end_reason_name(*reason), *elapsed_s, None)),
        LegOutcome::Cancelled { .. } => Some(("cancelled", wall_elapsed, None)),
        LegOutcome::Failed { error, .. } => Some(("failed", wall_elapsed, Some(error.clone()))),
    }
}

fn emit_ended(
    events: &Option<mpsc::UnboundedSender<CallEventRecord>>,
    request_id: Uuid,
    leg_id: Uuid,
    reason: &str,
    elapsed_s: u32,
    error: Option<&str>,
) {
    let Some(sender) = events else {
        return;
    };

    let mut payload = json!({
        "reason": reason,
        "elapsed_s": elapsed_s,
        "state": LegState::Ended,
    });
    if let Some(error) = error {
        payload["error"] = json!(error);
    }

    let _ = sender.send(CallEventRecord::new(
        request_id,
        leg_id,
        Utc::now(),
        CallEventKind::Ended,
        payload,
    ));
}
