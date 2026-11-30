use std::time::{Duration, Instant};

use chrono::{Days, Local, NaiveDate};
use seedha_core::{
    conversation::{ConversationMachine, MachineAction, MachineEvent, SpeechKind, TurnPolicy},
    extract_outcome,
    human::HumanDetector,
    parse_menu,
    scenario::{CallPlan, IvrStep},
};
use seedha_line_protocol::{
    AgentRole, ConnectedKind, LineEvent, LineState, ReferenceCheck, RoleBrief, Speaker,
    TurnContext, TurnReason,
};
use serde_json::Value;
use tokio::time::sleep;
use tracing::{info, warn};

use crate::{
    app::{AppState, Command, RoleSession},
    audio,
    clips::Clips,
    detector::{DetectorClient, Frame},
    events::{AudioView, OptionView, UiEvent},
    evidence::{
        DetectorRecord as EvidenceDetector, EndRecord, EvidenceRecorder, HoldRecord,
        InterruptRecord, LineLog, SpeechRecord, TransferRecord, TurnRecord,
    },
    planner, tts,
};

const MAX_TURNS: usize = 16;
const HOLD_CONFIRM_TIMEOUT_MS: u64 = 10_000;
const GREETING_TIMEOUT_MS: u64 = 60_000;
const SAY_TIMEOUT_MS: u64 = 60_000;
const BARGE_SILENCE_MS: u64 = 500;
const TAIL_SILENCE_MS: u64 = 600;
const HOLD_TAIL_MS: u64 = 1_000;
const HOLD_MUSIC_OFFSET_MS: u64 = 5_000;

const RETENTION_TOP_TEXT: &str =
    "For new connections press 1. For existing services press 2. For billing press 3.";
const RETENTION_TOP_OPTIONS: &[(char, &str)] = &[
    ('1', "new connections"),
    ('2', "existing services"),
    ('3', "billing"),
];
const RETENTION_SECOND_TEXT: &str =
    "For billing press 1. For account changes press 2. To repeat this menu, press 9.";
const RETENTION_SECOND_OPTIONS: &[(char, &str)] = &[
    ('1', "billing"),
    ('2', "account changes"),
    ('9', "repeat this menu"),
];
const CARE_LANGUAGE_TEXT: &str = "For Hindi press 1. For English press 2.";
const CARE_LANGUAGE_OPTIONS: &[(char, &str)] = &[('1', "Hindi"), ('2', "English")];
const CARE_SERVICE_TEXT: &str = "For mobile press 1. For broadband press 2. For DTH press 3.";
const CARE_SERVICE_OPTIONS: &[(char, &str)] = &[('1', "mobile"), ('2', "broadband"), ('3', "DTH")];

#[derive(Debug, Clone)]
struct SayCommand {
    text: String,
    audio: Option<Vec<u8>>,
    audio_ms: u64,
    final_segment: bool,
    source: String,
    latency_ms: u32,
}

#[derive(Debug, Clone)]
struct ToolData {
    name: String,
    data: Value,
}

#[derive(Debug, Clone)]
struct TransferRequest {
    department: String,
    reason: String,
}

struct OutcomeView {
    label: String,
    reference: String,
    extra_label: String,
    extra_reference: String,
    detail: String,
    follow_up: String,
    verified: Vec<String>,
}

struct Call {
    app: AppState,
    started: Instant,
    call_id: String,
    plan: CallPlan,
    plan_source: String,
    plan_confidence: Option<f32>,
    machine: ConversationMachine,
    detector: DetectorClient,
    caller: RoleSession,
    care: RoleSession,
    commands: tokio::sync::mpsc::Receiver<Command>,
    clips: Clips,
    last_state_at: u64,
    last_state: Option<LineState>,
    transfers: u32,
    total_wait_s: u32,
    leg_index: usize,
    role: Option<RoleBrief>,
    connected: Option<ConnectedKind>,
    hold_ms: u64,
    caller_lines: Vec<String>,
    care_lines: Vec<String>,
    care_tools: Vec<ToolData>,
    caller_tools: Vec<ToolData>,
    last_caller_text: String,
    last_care_text: String,
    last_turn_text: String,
    pending_transfer: Option<TransferRequest>,
    close_after_care: bool,
    bridged: bool,
    barge_in: bool,
    care_barge_done: bool,
    caller_barge_done: bool,
    last_barge_end: u64,
    verified_checks: Vec<String>,
    hold_scale: f64,
    stream_seq: u32,
}

pub async fn run_call(app: AppState, request: String, call_id: String) {
    let started = Instant::now();
    let result = run(&app, &request, &call_id, started).await;
    if let Err(reason) = result {
        let at = started.elapsed().as_millis() as u64;
        let text = end_text(&reason);
        app.emit(UiEvent::Error {
            message: reason.clone(),
        })
        .await;
        app.emit(UiEvent::Ended {
            at_ms: at,
            reason: reason.clone(),
            text: text.clone(),
        })
        .await;
        if let Some(recorder) = app.evidence.lock().await.as_mut() {
            recorder.end(EndRecord {
                at_ms: at,
                reason,
                text,
            });
        }
    }
    app.write_evidence().await;
    app.stop();
    *app.command_tx.write().await = None;
}

async fn run(app: &AppState, request: &str, call_id: &str, started: Instant) -> Result<(), String> {
    app.emit(UiEvent::Thinking {
        leg: "route".into(),
        note: "System 1 reading the request".into(),
    })
    .await;
    let planner::PlannedCall {
        plan,
        source,
        model,
        confidence,
        assessment,
        latency_ms,
    } = planner::plan(request).await;
    sleep(Duration::from_millis(250)).await;

    let (caller, care) = wait_for_agents(app).await?;
    let (command_tx, command_rx) = tokio::sync::mpsc::channel(256);
    *app.command_tx.write().await = Some(command_tx);

    let mut detector = DetectorClient::new(&app.detector_url, call_id);
    let health = if app.detector_enabled {
        match detector.health().await {
            Ok(health) => {
                info!(
                    model = %health.music_model,
                    license = %health.music_license,
                    size_mb = health.music_size_mb,
                    "system 1 detector is up"
                );
                Some(health)
            }
            Err(error) => {
                app.emit(UiEvent::Detector {
                    enabled: true,
                    ok: false,
                    model: "unreachable".into(),
                    license: "".into(),
                    url: app.detector_url.clone(),
                })
                .await;
                return Err(format!("detector_down: {error}"));
            }
        }
    } else {
        None
    };

    let detector_record = EvidenceDetector {
        enabled: app.detector_enabled,
        bypassed: app.detector_bypass.is_some(),
        bypass_reason: app.detector_bypass.clone(),
        url: app.detector_url.clone(),
        model: health
            .as_ref()
            .map(|health| health.music_model.clone())
            .unwrap_or_else(|| "bypassed".into()),
        license: health
            .as_ref()
            .map(|health| health.music_license.clone())
            .unwrap_or_default(),
        size_mb: health
            .as_ref()
            .map(|health| health.music_size_mb)
            .unwrap_or_default(),
        ok: health.is_some(),
    };
    app.emit(UiEvent::Detector {
        enabled: app.detector_enabled,
        ok: health.is_some(),
        model: detector_record.model.clone(),
        license: detector_record.license.clone(),
        url: app.detector_url.clone(),
    })
    .await;

    let policy = policy_from_env();
    let mut recorder = EvidenceRecorder::new(
        app.evidence_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("seedha-line"),
        call_id,
        detector_record,
    );
    recorder.set_started(started.elapsed().as_millis() as u64);
    app.set_evidence(recorder).await;
    app.emit(UiEvent::Started {
        company: plan.company.clone(),
        issue: request.into(),
        model: model.clone(),
        plan: plan.id.as_str().into(),
        department: plan.department().into(),
        source: source.clone(),
        assessment: assessment.clone(),
        latency_ms,
    })
    .await;

    let mut call = Call {
        app: app.clone(),
        started,
        call_id: call_id.to_string(),
        plan: plan.clone(),
        plan_source: source.clone(),
        plan_confidence: confidence,
        machine: ConversationMachine::new(policy),
        detector,
        caller,
        care,
        commands: command_rx,
        clips: app.clips.clone(),
        last_state_at: u64::MAX,
        last_state: None,
        transfers: 0,
        total_wait_s: 0,
        leg_index: 0,
        role: None,
        connected: None,
        hold_ms: 0,
        caller_lines: Vec::new(),
        care_lines: Vec::new(),
        care_tools: Vec::new(),
        caller_tools: Vec::new(),
        last_caller_text: String::new(),
        last_care_text: String::new(),
        last_turn_text: String::new(),
        pending_transfer: None,
        close_after_care: false,
        bridged: false,
        barge_in: std::env::var("LINE_BARGE_IN").is_ok_and(|value| value.trim() == "1"),
        care_barge_done: false,
        caller_barge_done: false,
        last_barge_end: 0,
        verified_checks: Vec::new(),
        hold_scale: hold_scale(),
        stream_seq: 0,
    };

    call.send(
        AgentRole::Caller,
        LineEvent::Request {
            brief: plan.caller.clone(),
        },
    )?;
    call.publish_state().await;
    let result: Result<(), String> = async {
        call.precall().await?;
        call.dialogue().await?;
        Ok(())
    }
    .await;
    if let Err(error) = &result {
        let text = end_text(error);
        let reason = format!("error: {error}");
        call.finish(&reason, &text).await.ok();
    }
    result
}

fn policy_from_env() -> TurnPolicy {
    let mut policy = TurnPolicy::default();
    if let Ok(value) = std::env::var("LINE_AI_GAP_MS") {
        if let Ok(ms) = value.trim().parse::<u64>() {
            policy.ai_gap_ms = ms.clamp(550, 700);
        }
    }
    if let Ok(value) = std::env::var("LINE_HUMAN_GAP_MS") {
        if let Ok(ms) = value.trim().parse::<u64>() {
            policy.human_gap_ms = ms.clamp(900, 1_100);
        }
    }
    if let Ok(value) = std::env::var("LINE_IVR_GAP_MS") {
        if let Ok(ms) = value.trim().parse::<u64>() {
            policy.ivr_gap_ms = ms;
        }
    }
    if let Ok(value) = std::env::var("LINE_CALLER_GAP_MS") {
        if let Ok(ms) = value.trim().parse::<u64>() {
            policy.caller_gap_ms = ms;
        }
    }
    if let Ok(value) = std::env::var("LINE_REPROMPT_MS") {
        if let Ok(ms) = value.trim().parse::<u64>() {
            policy.reprompt_ms = ms;
        }
    }
    if let Ok(value) = std::env::var("LINE_CLOSE_MS") {
        if let Ok(ms) = value.trim().parse::<u64>() {
            policy.close_ms = ms;
        }
    }
    policy
}

fn hold_scale() -> f64 {
    std::env::var("DEMO_HOLD_SCALE")
        .ok()
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(1.0)
}

fn end_text(reason: &str) -> String {
    match reason {
        value if value.starts_with("no_hold") => {
            "The hold audio was never detected, so the transfer was not advanced.".into()
        }
        value if value.starts_with("no_answer") => {
            "The line stayed open, but nobody answered. The call was closed politely.".into()
        }
        value if value.starts_with("detector_down") => {
            "The System 1 detector was unreachable, so the line refused to guess a turn.".into()
        }
        other => format!("The call ended: {other}"),
    }
}

async fn wait_for_agents(app: &AppState) -> Result<(RoleSession, RoleSession), String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let sessions = app.sessions.lock().await;
        let caller = sessions
            .values()
            .find(|session| session.role == AgentRole::Caller)
            .cloned();
        let care = sessions
            .values()
            .find(|session| session.role == AgentRole::Care)
            .cloned();
        drop(sessions);

        if let (Some(caller), Some(care)) = (caller, care) {
            return Ok((caller, care));
        }
        if Instant::now() >= deadline {
            return Err("agents_did_not_join".into());
        }
        let _ = tokio::time::timeout(Duration::from_millis(500), app.joined.notified()).await;
    }
}

struct SpeechArgs<'a> {
    speaker: &'a str,
    text: &'a str,
    url: Option<String>,
    ms: u64,
    at_ms: u64,
    far_end: bool,
    source: &'a str,
    latency_ms: u32,
}

impl Call {
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn send(&self, role: AgentRole, event: LineEvent) -> Result<(), String> {
        let tx = match role {
            AgentRole::Caller => &self.caller.tx,
            AgentRole::Care => &self.care.tx,
        };
        tx.send(event)
            .map(|_| ())
            .map_err(|_| format!("{} is not listening", role.as_str()))
    }

    fn role_of(&self, token: &str) -> Option<AgentRole> {
        if token == self.caller.token {
            Some(AgentRole::Caller)
        } else if token == self.care.token {
            Some(AgentRole::Care)
        } else {
            None
        }
    }

    async fn log(&self, record: LineLog) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.line(record);
        }
    }

    async fn record_state(&mut self) {
        let Some(record) = self.machine.transitions().last().cloned() else {
            return;
        };
        if self.last_state == Some(record.state) && self.last_state_at == record.at_ms {
            return;
        }
        self.last_state = Some(record.state);
        self.last_state_at = record.at_ms;
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.state(record.clone());
        }
        self.app
            .emit(UiEvent::Line {
                state: record.state,
                at_ms: record.at_ms,
                since_ms: record.since_ms,
                detail: Some(record.detail.clone()),
            })
            .await;
        let event = LineEvent::State {
            at_ms: record.at_ms,
            since_ms: record.since_ms,
            state: record.state,
            detail: Some(record.detail.clone()),
        };
        let _ = self.send(AgentRole::Caller, event.clone());
        let _ = self.send(AgentRole::Care, event);
        self.log(LineLog::State {
            at_ms: record.at_ms,
            since_ms: record.since_ms,
            state: record.state,
            detail: record.detail,
        })
        .await;
    }

    async fn on(&mut self, event: MachineEvent) -> Vec<MachineAction> {
        let actions = self.machine.on(event);
        self.record_state().await;
        actions
    }

    async fn publish_state(&mut self) {
        self.record_state().await;
    }

    async fn ensure_silence_until(&mut self, due_ms: u64) -> Result<(), String> {
        let now = self.now();
        if due_ms > now + 30 {
            self.stream_silence(due_ms - now).await?;
        }
        Ok(())
    }

    async fn stream_silence(&mut self, ms: u64) -> Result<(), String> {
        if !self.app.detector_enabled || ms == 0 {
            let ms = if self.app.audio_skipped() { 0 } else { ms };
            sleep(Duration::from_millis(ms)).await;
            return Ok(());
        }
        let start = self.now();
        let started = Instant::now();
        let chunks = ms.div_ceil(audio::CHUNK_MS);
        for index in 0..chunks {
            sleep_until(started + Duration::from_millis(index * audio::CHUNK_MS)).await;
            let pcm = vec![0u8; audio::CHUNK_SAMPLES_16K * 2];
            let response = self
                .detector
                .ingest(start + index * audio::CHUNK_MS, &pcm)
                .await?;
            self.record_frames(&response.frames).await;
            if !response.windows.is_empty() {
                self.record_windows(&response.windows).await;
            }
        }
        sleep_until(started + Duration::from_millis(ms)).await;
        Ok(())
    }

    async fn stream_samples(
        &mut self,
        samples: &[f32],
        start_ms: u64,
    ) -> Result<Vec<Frame>, String> {
        if !self.app.detector_enabled {
            let duration = if self.app.audio_skipped() {
                0
            } else {
                audio::duration_ms_16k(samples.len())
            };
            sleep(Duration::from_millis(duration)).await;
            return Ok(Vec::new());
        }

        let started = Instant::now();
        let mut frames = Vec::new();
        let chunks = samples.len().div_ceil(audio::CHUNK_SAMPLES_16K);
        for index in 0..chunks {
            sleep_until(started + Duration::from_millis(index as u64 * audio::CHUNK_MS)).await;
            let offset = index * audio::CHUNK_SAMPLES_16K;
            let end = (offset + audio::CHUNK_SAMPLES_16K).min(samples.len());
            let pcm = audio::pcm16(&samples[offset..end]);
            let response = self
                .detector
                .ingest(start_ms + index as u64 * audio::CHUNK_MS, &pcm)
                .await?;
            for frame in &response.frames {
                frames.push(frame.clone());
            }
            self.record_frames(&response.frames).await;
            self.record_windows(&response.windows).await;
        }
        sleep_until(started + Duration::from_millis(audio::duration_ms_16k(samples.len()))).await;
        Ok(frames)
    }

    async fn record_frames(&self, frames: &[Frame]) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            for frame in frames {
                recorder.frame(frame.clone());
            }
        }
    }

    async fn record_windows(&self, windows: &[crate::detector::MusicWindow]) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            for window in windows {
                recorder.window(window.clone());
            }
        }
    }

    async fn record_speech(&self, speech: SpeechRecord) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.speech(speech);
        }
    }

    async fn record_turn(&self, turn: TurnRecord) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.turn(turn);
        }
    }

    async fn record_interrupt(&self, interrupt: InterruptRecord) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.interrupt(interrupt);
        }
    }

    async fn record_hold(&self, hold: HoldRecord) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.hold(hold);
        }
    }

    async fn record_transfer(&self, transfer: TransferRecord) {
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.transfer(transfer);
        }
    }

    async fn emit_speech(&self, speech: SpeechArgs<'_>) {
        self.app
            .emit(UiEvent::Speech {
                leg: "route".into(),
                speaker: speech.speaker.into(),
                text: speech.text.into(),
                url: speech.url,
                ms: speech.ms,
                source: speech.source.into(),
                latency_ms: speech.latency_ms,
                at_ms: speech.at_ms,
                far_end: speech.far_end,
            })
            .await;
    }

    async fn precall(&mut self) -> Result<(), String> {
        for losing in self.plan.losing_legs.clone() {
            self.app
                .emit(UiEvent::LegOpened {
                    leg: losing.leg,
                    department: losing.department,
                    channel: losing.channel,
                    expected_wait_s: losing.wait_s,
                })
                .await;
        }
        self.app
            .emit(UiEvent::LegOpened {
                leg: "route".into(),
                department: self.plan.department().into(),
                channel: format!(
                    "{}:{}",
                    self.plan.company.to_lowercase(),
                    self.plan.id.as_str()
                ),
                expected_wait_s: 11,
            })
            .await;

        let disclosure = self.clips.get("agent-disclosure").clone();
        let disclosure_ms = if self.app.audio_skipped() {
            0
        } else {
            disclosure.ms
        };
        self.emit_speech(SpeechArgs {
            speaker: "agent",
            text: &disclosure.text,
            url: Some(self.clips.audio_url("agent-disclosure")),
            ms: disclosure.ms,
            at_ms: self.now(),
            far_end: false,
            source: "recorded",
            latency_ms: 0,
        })
        .await;
        sleep(Duration::from_millis(disclosure_ms)).await;

        // The losing legs are visual, as before. They never touch the real line.
        self.prompt("retention", RETENTION_TOP_TEXT, RETENTION_TOP_OPTIONS, None)
            .await;
        sleep(Duration::from_millis(250)).await;
        self.decision("retention", '2', "existing services").await;
        self.prompt(
            "retention",
            RETENTION_SECOND_TEXT,
            RETENTION_SECOND_OPTIONS,
            None,
        )
        .await;
        sleep(Duration::from_millis(250)).await;
        self.decision("retention", '1', "billing").await;
        self.prompt("care", CARE_LANGUAGE_TEXT, CARE_LANGUAGE_OPTIONS, None)
            .await;
        sleep(Duration::from_millis(250)).await;
        self.decision("care", '2', "English").await;
        self.prompt("care", CARE_SERVICE_TEXT, CARE_SERVICE_OPTIONS, None)
            .await;
        sleep(Duration::from_millis(250)).await;
        self.decision("care", '2', "broadband").await;

        for step in self.plan.route.clone() {
            self.play_route_step(&step).await?;
        }

        for losing in &self.plan.losing_legs {
            self.app
                .emit(UiEvent::Holding {
                    leg: losing.leg.clone(),
                    seconds: losing.wait_s,
                    note: "Recorded message. No human yet.".into(),
                })
                .await;
        }
        self.app
            .emit(UiEvent::Holding {
                leg: "route".into(),
                seconds: 11,
                note: "Recorded hold music. Waiting for a human.".into(),
            })
            .await;

        self.initial_hold().await?;
        let first = self.plan.legs.first().cloned().ok_or("empty_plan")?;
        let brief = format!("The call just connected. Greet the caller. {}", first.task);
        self.connect_role(first, brief).await
    }

    async fn prompt(
        &self,
        leg: &str,
        text: &str,
        options: &[(char, &str)],
        audio: Option<AudioView>,
    ) {
        let parsed = parse_menu(&text.replace(',', " "));
        let option_views = if parsed.is_empty() {
            options
                .iter()
                .map(|(digit, label)| OptionView::new(*digit, label))
                .collect()
        } else {
            parsed
                .items
                .iter()
                .map(|item| OptionView::new(item.digit, &item.label))
                .collect()
        };
        self.app
            .emit(UiEvent::Prompt {
                leg: leg.into(),
                text: text.into(),
                options: option_views,
                audio,
            })
            .await;
    }

    async fn decision(&self, leg: &str, digit: char, label: &str) {
        let (source, assessment) = if leg == "route" {
            let source = if self.plan_source.contains("model") {
                "system 1 intent, validated route"
            } else {
                "system 1 fallback, validated route"
            };
            (source, self.plan.assessment.clone())
        } else {
            (
                "fast path",
                format!("The route needs {label}; the prompt has ended."),
            )
        };
        self.app
            .emit(UiEvent::Decision {
                leg: leg.into(),
                action: format!("press {digit}"),
                digit: Some(digit.to_string()),
                assessment,
                plan: vec![format!("press {digit} for {label}")],
                confidence: self.plan_confidence.unwrap_or(0.0),
                source: source.into(),
                latency_ms: 0,
            })
            .await;
    }

    async fn play_route_step(&mut self, step: &IvrStep) -> Result<(), String> {
        let (text, bytes, url, ms) = if !step.clip.is_empty() {
            let clip = self.clips.get(&step.clip).clone();
            let bytes = self.clips.bytes(&step.clip)?;
            (
                clip.text,
                Some(bytes),
                Some(self.clips.audio_url(&step.clip)),
                clip.ms,
            )
        } else {
            let text = step.text.clone();
            match tts::synthesize(&text, "prober").await {
                Some(generated) => {
                    let url = self.app.store_audio(generated.bytes.clone()).await;
                    (text, Some(generated.bytes), Some(url), generated.ms)
                }
                None => (text, None, None, 0),
            }
        };
        let ms = if ms == 0 { tts::estimate_ms(&text) } else { ms };

        self.prompt("route", &text, &[], url.map(|url| AudioView { url, ms }))
            .await;
        self.on(MachineEvent::IvrStarted { at_ms: self.now() })
            .await;

        let start = self.now();
        match bytes {
            Some(bytes) => {
                let wav = audio::read_wav(&bytes)?;
                let samples = audio::to_mono_16k(&wav);
                self.stream_samples(&samples, start).await?;
            }
            None => {
                let wait = if self.app.audio_skipped() { 0 } else { ms };
                self.stream_silence(wait).await?;
            }
        }
        self.stream_silence(TAIL_SILENCE_MS).await?;
        let frames = self.detector_frames_between(start, self.now());
        let segments = self.speech_segments(&frames);
        let speech_end = segments
            .last()
            .map(|segment| segment.end_ms)
            .unwrap_or(start + ms);
        self.on(MachineEvent::IvrSpeechEnded { at_ms: speech_end })
            .await;

        let press_at = speech_end + self.machine.policy().ivr_gap_ms;
        self.ensure_silence_until(press_at).await?;
        let pressed_at = self.now().max(press_at);
        self.decision("route", step.digit, &step.label).await;
        self.on(MachineEvent::DtmfPressed { at_ms: pressed_at })
            .await;
        self.log(LineLog::Dtmf {
            at_ms: pressed_at,
            digit: step.digit.to_string(),
            menu: step.menu.clone(),
        })
        .await;
        self.app
            .emit(UiEvent::Thinking {
                leg: "route".into(),
                note: "IVR checking".into(),
            })
            .await;
        Ok(())
    }

    async fn initial_hold(&mut self) -> Result<(), String> {
        let clip = self.clips.get("hold").clone();
        self.on(MachineEvent::TransferRequested { at_ms: self.now() })
            .await;
        self.run_hold_music(clip.ms, 11, true).await?;
        Ok(())
    }

    async fn run_hold(&mut self, wait_s: u32) -> Result<(), String> {
        let wait_ms = (f64::from(wait_s) * self.hold_scale * 1000.0).round() as u64;
        self.on(MachineEvent::TransferRequested { at_ms: self.now() })
            .await;
        self.run_hold_music(wait_ms, wait_s, false).await
    }

    async fn run_hold_music(
        &mut self,
        wait_ms: u64,
        declared_s: u32,
        initial: bool,
    ) -> Result<(), String> {
        // Each hold is a new detector stream so a previous hold's music
        // confirmation cannot backdate this one.
        self.stream_seq += 1;
        self.detector = DetectorClient::new(
            &self.app.detector_url,
            format!("{}-hold-{}-{}", self.call_id, self.stream_seq, declared_s),
        );

        if !self.app.detector_enabled {
            let wait = if self.app.audio_skipped() { 0 } else { wait_ms };
            if wait > 0 {
                sleep(Duration::from_millis(wait)).await;
            }
            let now = self.now();
            self.on(MachineEvent::HoldMusicConfirmed {
                at_ms: now,
                since_ms: now.saturating_sub(wait),
            })
            .await;
            self.record_hold(HoldRecord {
                declared_s,
                source_start_ms: now.saturating_sub(wait),
                source_end_ms: now,
                confirmed_at_ms: now,
                since_ms: now.saturating_sub(wait),
                hold_state_ms: wait,
                first_music_ms: Some(now.saturating_sub(wait)),
                last_music_ms: Some(now),
                music_windows: 0,
            })
            .await;
            return Ok(());
        }

        let bytes = self.clips.bytes("hold")?;
        let wav = audio::read_wav(&bytes)?;
        let samples = audio::to_mono_16k(&wav);
        if samples.is_empty() {
            return Err("hold_audio_empty".into());
        }

        let silent =
            !initial && std::env::var("LINE_HOLD_SILENT").is_ok_and(|value| value.trim() == "1");
        let source_start = self.now();
        let stream_started = Instant::now();
        let offset_samples = if initial {
            0
        } else {
            HOLD_MUSIC_OFFSET_MS as usize * 16
        };
        let mut music_start: Option<u64> = None;
        let mut confirmed_at: Option<u64> = None;
        let mut hold_end: Option<u64> = None;
        let mut first_music: Option<u64> = None;
        let mut last_music: Option<u64> = None;
        let mut window_count = 0usize;
        let mut index = 0u64;

        loop {
            let chunk_start = source_start + index * audio::CHUNK_MS;
            if let Some(end) = hold_end {
                if chunk_start >= end {
                    break;
                }
            }
            if !initial
                && confirmed_at.is_none()
                && chunk_start.saturating_sub(source_start) > HOLD_CONFIRM_TIMEOUT_MS
            {
                return Err("no_hold: no music was detected".into());
            }

            let offset =
                (offset_samples + (index as usize) * audio::CHUNK_SAMPLES_16K) % samples.len();
            let chunk = take_wrapped(&samples, offset, audio::CHUNK_SAMPLES_16K, silent);
            sleep_until(stream_started + Duration::from_millis(index * audio::CHUNK_MS)).await;
            let pcm = audio::pcm16(&chunk);
            let response = self
                .detector
                .ingest(chunk_start, &pcm)
                .await
                .map_err(|error| format!("detector_down: {error}"))?;
            self.record_frames(&response.frames).await;
            self.record_windows(&response.windows).await;
            window_count += response.windows.len();

            for frame in &response.frames {
                if frame.music >= 0.5 {
                    first_music.get_or_insert(frame.t_ms);
                    last_music = Some(frame.t_ms);
                }
            }

            if response.music_confirmed && confirmed_at.is_none() {
                let confirmed = self.now();
                let since = response.music_start_ms.unwrap_or(chunk_start);
                confirmed_at = Some(confirmed);
                music_start = Some(since);
                let end = confirmed + wait_ms;
                hold_end = Some(end);
                self.on(MachineEvent::HoldMusicConfirmed {
                    at_ms: confirmed,
                    since_ms: confirmed,
                })
                .await;
                info!(
                    declared_s,
                    source_start = since,
                    confirmed,
                    hold_end = end,
                    initial,
                    "hold music confirmed"
                );
            }

            if index % 10 == 0 {
                self.ensure_silence_until(chunk_start).await.ok();
            }
            index += 1;
        }

        let Some(source_music) = music_start else {
            return Err("no_hold: no music was detected".into());
        };
        let Some(confirmed_at) = confirmed_at else {
            return Err("no_hold: no music was detected".into());
        };
        let hold_end = hold_end.unwrap_or_else(|| confirmed_at + wait_ms);
        self.stream_silence(HOLD_TAIL_MS).await?;

        let state_ms = hold_end.saturating_sub(confirmed_at);
        self.record_hold(HoldRecord {
            declared_s,
            source_start_ms: source_start,
            source_end_ms: hold_end,
            confirmed_at_ms: confirmed_at,
            since_ms: confirmed_at,
            hold_state_ms: state_ms,
            first_music_ms: first_music,
            last_music_ms: last_music,
            music_windows: window_count,
        })
        .await;
        let _ = source_music;
        Ok(())
    }

    async fn connect_role(&mut self, role: RoleBrief, brief: String) -> Result<(), String> {
        self.role = Some(role.clone());

        self.app
            .emit(UiEvent::Human {
                leg: "route".into(),
                name: role.name.clone(),
                department: role.department.clone(),
                text: format!("{} joined the {} line.", role.name, role.department),
            })
            .await;

        if std::env::var("LINE_SUPPRESS_GREETING").is_ok_and(|value| value.trim() == "1") {
            self.on(MachineEvent::ConnectRequested { at_ms: self.now() })
                .await;
            return self.suppressed_greeting().await;
        }

        let at = self.now();
        self.send(
            AgentRole::Care,
            LineEvent::Connect {
                at_ms: at,
                role: role.clone(),
                brief,
            },
        )?;
        self.log(LineLog::Connect {
            at_ms: at,
            role: role.key.clone(),
            department: role.department.clone(),
        })
        .await;
        self.on(MachineEvent::ConnectRequested { at_ms: at }).await;

        let greeting = self
            .wait_for_say(AgentRole::Care, GREETING_TIMEOUT_MS)
            .await?;
        let (speech_end, _) = self.play_care_turn(greeting).await?;
        let text = self.last_turn_text.clone();
        let mut detector = HumanDetector::new();
        let kind = if role.human {
            ConnectedKind::Human
        } else {
            detector
                .observe_connect(&text, 1.0, 0.0)
                .unwrap_or(ConnectedKind::Ai)
        };
        self.connected = Some(kind);
        self.on(MachineEvent::Connected {
            at_ms: speech_end,
            kind,
        })
        .await;
        if kind == ConnectedKind::Ai {
            self.app
                .emit(UiEvent::Verified {
                    leg: "route".into(),
                    department: role.department.clone(),
                })
                .await;
        }
        self.grant_caller(speech_end, TurnReason::Connect).await
    }

    async fn suppressed_greeting(&mut self) -> Result<(), String> {
        let start = self.now();
        loop {
            sleep(Duration::from_millis(100)).await;
            let actions = self.on(MachineEvent::Tick { at_ms: self.now() }).await;
            for action in actions {
                match action {
                    MachineAction::Reprompt { at_ms } => {
                        self.app
                            .emit(UiEvent::Reprompt {
                                at_ms,
                                text: "The line is still open, but nobody answered.".into(),
                            })
                            .await;
                    }
                    MachineAction::Close { at_ms } => {
                        let _ = start;
                        return Err(format!("no_answer: polite close at {at_ms} ms"));
                    }
                    _ => {}
                }
            }
        }
    }

    async fn grant_caller(&mut self, speech_end: u64, reason: TurnReason) -> Result<(), String> {
        let gap = self.machine.turn_gap_ms();
        let due = speech_end + gap;
        self.ensure_silence_until(due).await?;
        let actions = self.on(MachineEvent::Tick { at_ms: due }).await;
        let granted = actions.iter().find_map(|action| match action {
            MachineAction::GrantTurn { at_ms, .. } => Some(*at_ms),
            _ => None,
        });
        let Some(at) = granted else {
            return Err("turn_not_granted: the line has no confirmed far-end speech end".into());
        };
        let context = TurnContext {
            state: LineState::YourTurn,
            connected: self.connected,
            hold_ms: self.hold_ms,
            far_end_speech_end_ms: speech_end,
            gap_ms: gap,
            reason,
        };
        self.send(
            AgentRole::Caller,
            LineEvent::Turn {
                at_ms: at,
                context: context.clone(),
            },
        )?;
        self.record_turn(TurnRecord {
            role: "caller".into(),
            at_ms: at,
            reason: format!("{reason:?}"),
            context: context.clone(),
        })
        .await;
        self.log(LineLog::Turn {
            at_ms: at,
            role: "caller".into(),
            context,
        })
        .await;
        Ok(())
    }

    async fn grant_care(&mut self, caller_end: u64) -> Result<(), String> {
        let gap = self.machine.policy().caller_gap_ms;
        let due = caller_end + gap;
        self.ensure_silence_until(due).await?;
        let context = TurnContext {
            state: LineState::YourTurn,
            connected: self.connected,
            hold_ms: self.hold_ms,
            far_end_speech_end_ms: caller_end,
            gap_ms: gap,
            reason: TurnReason::Reply,
        };
        self.send(
            AgentRole::Care,
            LineEvent::Turn {
                at_ms: due,
                context: context.clone(),
            },
        )?;
        self.record_turn(TurnRecord {
            role: "care".into(),
            at_ms: due,
            reason: "Reply".into(),
            context: context.clone(),
        })
        .await;
        self.log(LineLog::Turn {
            at_ms: due,
            role: "care".into(),
            context,
        })
        .await;
        Ok(())
    }

    /// The other side interrupted the caller. Wait out the fixed barge silence,
    /// then hand the caller a turn so its model can answer what it just heard.
    async fn grant_caller_after_barge(&mut self, barge_end: u64) -> Result<(), String> {
        let due = barge_end + BARGE_SILENCE_MS;
        self.ensure_silence_until(due).await?;
        let context = TurnContext {
            state: LineState::YourTurn,
            connected: self.connected,
            hold_ms: self.hold_ms,
            far_end_speech_end_ms: barge_end,
            gap_ms: BARGE_SILENCE_MS,
            reason: TurnReason::Reply,
        };
        self.send(
            AgentRole::Caller,
            LineEvent::Turn {
                at_ms: due,
                context: context.clone(),
            },
        )?;
        self.record_turn(TurnRecord {
            role: "caller".into(),
            at_ms: due,
            reason: "Barge".into(),
            context: context.clone(),
        })
        .await;
        self.log(LineLog::Turn {
            at_ms: due,
            role: "caller".into(),
            context,
        })
        .await;
        Ok(())
    }

    /// The caller interrupted the care role. Wait out the fixed barge silence,
    /// then hand the care role a turn so its model answers the interruption.
    async fn grant_care_after_barge(&mut self, barge_end: u64) -> Result<(), String> {
        let due = barge_end + BARGE_SILENCE_MS;
        self.ensure_silence_until(due).await?;
        let context = TurnContext {
            state: LineState::YourTurn,
            connected: self.connected,
            hold_ms: self.hold_ms,
            far_end_speech_end_ms: barge_end,
            gap_ms: BARGE_SILENCE_MS,
            reason: TurnReason::Reply,
        };
        self.send(
            AgentRole::Care,
            LineEvent::Turn {
                at_ms: due,
                context: context.clone(),
            },
        )?;
        self.record_turn(TurnRecord {
            role: "care".into(),
            at_ms: due,
            reason: "Barge".into(),
            context: context.clone(),
        })
        .await;
        self.log(LineLog::Turn {
            at_ms: due,
            role: "care".into(),
            context,
        })
        .await;
        Ok(())
    }

    async fn wait_for_say(
        &mut self,
        role: AgentRole,
        timeout_ms: u64,
    ) -> Result<SayCommand, String> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            if Instant::now() >= deadline {
                return Err(format!("{}_say_timeout", role.as_str()));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait = remaining.min(Duration::from_millis(100));
            tokio::select! {
                command = self.commands.recv() => {
                    let Some(command) = command else {
                        return Err("command_channel_closed".into());
                    };
                    match command {
                        Command::Say { token, text, audio, audio_ms, final_segment, source, latency_ms } => {
                            if self.role_of(&token) != Some(role) {
                                warn!(%text, "ignoring a say from the wrong role");
                                continue;
                            }
                            return Ok(SayCommand { text, audio, audio_ms, final_segment, source, latency_ms });
                        }
                        Command::Transfer { token, department, reason } => {
                            if self.role_of(&token) != Some(AgentRole::Care) {
                                continue;
                            }
                            self.pending_transfer = Some(TransferRequest { department, reason });
                        }
                        Command::Telemetry { token, agent, kind, name, args, result, data } => {
                            if self.role_of(&token) != Some(role) {
                                continue;
                            }
                            self.handle_telemetry(agent, kind, name, args, result, data).await;
                        }
                        Command::Leave { token } => {
                            if self.role_of(&token) == Some(role) {
                                return Err(format!("{}_left", role.as_str()));
                            }
                        }
                    }
                }
                _ = sleep(wait) => {}
            }
        }
    }

    async fn handle_telemetry(
        &mut self,
        agent: String,
        kind: String,
        name: String,
        args: String,
        result: String,
        data: Value,
    ) {
        if kind == "thinking" {
            self.app
                .emit(UiEvent::Thinking {
                    leg: "technical".into(),
                    note: result,
                })
                .await;
            return;
        }
        self.app
            .emit(UiEvent::Tool {
                leg: "technical".into(),
                agent: agent.clone(),
                name: name.clone(),
                args: args.clone(),
                result: result.clone(),
            })
            .await;
        if agent == "ASSISTANT"
            && name == "check_reference"
            && data.get("valid").and_then(Value::as_bool).unwrap_or(false)
        {
            if let Some(kind) = data.get("kind").and_then(Value::as_str) {
                if !self.verified_checks.iter().any(|value| value == kind) {
                    self.verified_checks.push(kind.to_string());
                }
            }
        }
        if name == "run_line_test" && !self.bridged {
            self.bridged = true;
            let phone = self
                .plan
                .caller
                .facts
                .get("registered_mobile")
                .cloned()
                .unwrap_or_default();
            let result = data
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or("complete");
            let diagnosis = data.get("diagnosis").and_then(Value::as_str).unwrap_or("");
            let visit = if self
                .plan
                .legs
                .iter()
                .any(|leg| leg.tools.iter().any(|tool| tool.name == "book_visit"))
            {
                " The engineer visit is next."
            } else {
                ""
            };
            self.app
                .emit(UiEvent::Bridged {
                    leg: "route".into(),
                    phone,
                    brief: format!("Line test: {result}. {diagnosis}.{visit}"),
                })
                .await;
        }
        let tool = ToolData {
            name: name.clone(),
            data,
        };
        if agent == "ASSISTANT" {
            self.caller_tools.push(tool);
        } else {
            self.care_tools.push(tool);
        }
    }

    async fn play_care_turn(&mut self, first: SayCommand) -> Result<(u64, bool), String> {
        self.last_turn_text.clear();
        let mut last = first;
        let (mut speech_end, mut barged) = self.say_far_end(&last).await?;
        self.last_turn_text.push_str(&last.text);
        while !last.final_segment && !barged {
            // The care process sleeps for the human pause before it sends the
            // next segment. The line waits; it does not grant a turn from the
            // pause because the pause is mid-turn.
            let next = self.wait_for_say(AgentRole::Care, SAY_TIMEOUT_MS).await?;
            let (end, next_barged) = self.say_far_end(&next).await?;
            speech_end = end;
            barged = next_barged;
            self.last_turn_text.push(' ');
            self.last_turn_text.push_str(&next.text);
            last = next;
        }
        Ok((speech_end, barged))
    }

    async fn say_far_end(&mut self, say: &SayCommand) -> Result<(u64, bool), String> {
        let at = self.now();
        let url = match &say.audio {
            Some(bytes) => Some(self.app.store_audio(bytes.clone()).await),
            None => None,
        };
        let (samples, audio_ms) = match &say.audio {
            Some(bytes) => {
                let wav = audio::read_wav(bytes)?;
                let samples = audio::to_mono_16k(&wav);
                let ms = audio::duration_ms_16k(samples.len());
                (Some(samples), ms)
            }
            None => (None, say.audio_ms),
        };

        let speaker = self
            .role
            .as_ref()
            .map(|role| role.name.to_lowercase())
            .unwrap_or_else(|| "care".to_string());
        let source = if say.source.is_empty() {
            "generated"
        } else {
            &say.source
        };
        self.emit_speech(SpeechArgs {
            speaker: &speaker,
            text: &say.text,
            url,
            ms: audio_ms,
            at_ms: at,
            far_end: true,
            source,
            latency_ms: say.latency_ms,
        })
        .await;
        self.last_care_text = say.text.clone();
        self.care_lines.push(say.text.clone());
        self.log(LineLog::Transcript {
            at_ms: at,
            speaker: Speaker::Care,
            text: say.text.clone(),
        })
        .await;
        if say.audio.is_some() {
            self.log(LineLog::Audio {
                at_ms: at,
                role: "care".into(),
                ms: audio_ms,
                bytes: say.audio.as_ref().map(Vec::len).unwrap_or(0),
            })
            .await;
        }
        let _ = self.send(
            AgentRole::Caller,
            LineEvent::Transcript {
                at_ms: at,
                speaker: Speaker::Care,
                text: say.text.clone(),
            },
        );

        self.on(MachineEvent::FarEndSpeechStart {
            at_ms: at,
            kind: SpeechKind::Care,
        })
        .await;

        let barge_due = self.barge_in
            && self.plan.barge.is_some()
            && !self.care_barge_done
            && !self.close_after_care
            && samples.is_some()
            && self.care_lines.len() >= 2
            && !self.caller_lines.is_empty();
        if barge_due {
            let samples = samples.as_ref().expect("a barge needs the care audio");
            if let Some(barge_end) = self
                .play_caller_barge(say, samples, at, audio_ms, &speaker)
                .await?
            {
                return Ok((barge_end, true));
            }
        }

        let speech_end = if self.app.detector_enabled {
            let Some(samples) = samples else {
                return Err("care_no_audio: the detector needs the far-end audio".into());
            };
            self.stream_samples(&samples, at).await?;
            self.stream_silence(TAIL_SILENCE_MS).await?;
            let frames = self.detector_frames_between(at, self.now());
            let segments = self.speech_segments(&frames);
            let end = segments
                .last()
                .map(|segment| segment.end_ms)
                .unwrap_or(at + audio_ms);
            let start = segments
                .first()
                .map(|segment| segment.start_ms)
                .unwrap_or(at);
            self.record_speech(SpeechRecord {
                speaker: speaker.clone(),
                far_end: true,
                start_ms: start,
                end_ms: end,
                text: say.text.clone(),
                interrupted_ms: 0,
            })
            .await;
            end
        } else {
            let duration = if self.app.audio_skipped() {
                0
            } else {
                audio_ms
            };
            sleep(Duration::from_millis(duration)).await;
            self.record_speech(SpeechRecord {
                speaker: speaker.clone(),
                far_end: true,
                start_ms: at,
                end_ms: at + audio_ms,
                text: say.text.clone(),
                interrupted_ms: 0,
            })
            .await;
            at + audio_ms
        };

        self.on(MachineEvent::FarEndSpeechEnd { at_ms: speech_end })
            .await;
        Ok((speech_end, false))
    }

    /// The caller interrupts the care line. The plan supplies the interjection;
    /// the detector confirms the caller's speech onset, and only then does the
    /// line cut the care audio and hand the care role a 500 ms turn.
    async fn play_caller_barge(
        &mut self,
        say: &SayCommand,
        care_samples: &[f32],
        at: u64,
        care_ms: u64,
        speaker: &str,
    ) -> Result<Option<u64>, String> {
        let Some(barge) = self.plan.barge.clone() else {
            return Ok(None);
        };
        let caller_line = if self.outcome_complete() {
            barge.caller_line.clone()
        } else {
            barge.caller_line_early.clone()
        };
        let Some(generated) = tts::synthesize(&caller_line, "prober").await else {
            warn!("the caller barge was skipped because TTS returned no audio");
            return Ok(None);
        };
        let barge_url = self.app.store_audio(generated.bytes.clone()).await;
        let wav = audio::read_wav(&generated.bytes)?;
        let barge_samples = audio::to_mono_16k(&wav);
        let barge_ms = audio::duration_ms_16k(barge_samples.len());

        let half = (care_samples.len() / 2).max(1);
        self.stream_samples(&care_samples[..half], at).await?;
        let interrupted_at = self.now();
        let remaining = care_ms.saturating_sub(interrupted_at.saturating_sub(at));
        let (onset, consumed) = self
            .stream_until_speech(&barge_samples, interrupted_at, 700)
            .await?;
        self.on(MachineEvent::BargeIn {
            at_ms: onset.unwrap_or(interrupted_at),
        })
        .await;

        self.app
            .emit(UiEvent::Interrupt {
                at_ms: interrupted_at,
                remaining_ms: remaining,
                reason: "the caller spoke during the care line".into(),
            })
            .await;
        let _ = self.send(
            AgentRole::Care,
            LineEvent::Interrupt {
                at_ms: interrupted_at,
                reason: "the caller spoke during your line".into(),
            },
        );
        self.record_interrupt(InterruptRecord {
            at_ms: interrupted_at,
            reason: "the caller spoke during the care line".into(),
            remaining_ms: remaining,
            speaker: "care".into(),
        })
        .await;
        self.log(LineLog::Interrupt {
            at_ms: interrupted_at,
            reason: "the caller spoke during the care line".into(),
            remaining_ms: remaining,
        })
        .await;
        self.record_speech(SpeechRecord {
            speaker: speaker.to_string(),
            far_end: true,
            start_ms: at,
            end_ms: interrupted_at,
            text: say.text.clone(),
            interrupted_ms: remaining,
        })
        .await;

        self.emit_speech(SpeechArgs {
            speaker: "agent",
            text: &caller_line,
            url: Some(barge_url),
            ms: barge_ms,
            at_ms: interrupted_at,
            far_end: false,
            source: "barge",
            latency_ms: 0,
        })
        .await;
        self.on(MachineEvent::SelfSpeechStart {
            at_ms: interrupted_at,
            reprompt: false,
        })
        .await;
        let rest_start = interrupted_at + audio::duration_ms_16k(consumed);
        self.stream_samples(&barge_samples[consumed..], rest_start)
            .await?;
        let barge_end = self.now();
        self.on(MachineEvent::SelfSpeechEnd { at_ms: barge_end })
            .await;

        self.record_speech(SpeechRecord {
            speaker: "agent".into(),
            far_end: false,
            start_ms: interrupted_at,
            end_ms: barge_end,
            text: caller_line.clone(),
            interrupted_ms: 0,
        })
        .await;
        self.last_caller_text = caller_line.clone();
        self.caller_lines.push(caller_line.clone());
        self.log(LineLog::Transcript {
            at_ms: barge_end,
            speaker: Speaker::Caller,
            text: caller_line.clone(),
        })
        .await;
        let _ = self.send(
            AgentRole::Care,
            LineEvent::Transcript {
                at_ms: barge_end,
                speaker: Speaker::Caller,
                text: caller_line,
            },
        );
        self.care_barge_done = true;
        self.last_barge_end = barge_end;
        Ok(Some(barge_end))
    }

    /// The care role interrupts the caller. The plan supplies the interjection
    /// in the current role's voice; the detector confirms the far-end onset
    /// before the line cuts the caller and grants the caller a 500 ms turn.
    async fn play_care_barge(
        &mut self,
        caller_text: &str,
        caller_ms: u64,
        at: u64,
    ) -> Result<Option<u64>, String> {
        let Some(barge) = self.plan.barge.clone() else {
            return Ok(None);
        };
        let Some(role) = self.role.clone() else {
            return Ok(None);
        };
        let Some(generated) = tts::synthesize(&barge.care_line, &role.voice).await else {
            warn!("the care barge was skipped because TTS returned no audio");
            return Ok(None);
        };
        let barge_url = self.app.store_audio(generated.bytes.clone()).await;
        let wav = audio::read_wav(&generated.bytes)?;
        let barge_samples = audio::to_mono_16k(&wav);
        let barge_ms = audio::duration_ms_16k(barge_samples.len());

        let half_ms = (caller_ms / 2).max(1);
        self.stream_silence(half_ms).await?;
        let interrupted_at = self.now();
        let remaining = caller_ms.saturating_sub(interrupted_at.saturating_sub(at));
        let (onset, consumed) = self
            .stream_until_speech(&barge_samples, interrupted_at, 700)
            .await?;
        self.on(MachineEvent::FarEndSpeechStart {
            at_ms: onset.unwrap_or(interrupted_at),
            kind: SpeechKind::Care,
        })
        .await;

        self.app
            .emit(UiEvent::Interrupt {
                at_ms: interrupted_at,
                remaining_ms: remaining,
                reason: "far end spoke during the caller's line".into(),
            })
            .await;
        let _ = self.send(
            AgentRole::Caller,
            LineEvent::Interrupt {
                at_ms: interrupted_at,
                reason: "far end spoke during your line".into(),
            },
        );
        self.record_interrupt(InterruptRecord {
            at_ms: interrupted_at,
            reason: "far end spoke during the caller's line".into(),
            remaining_ms: remaining,
            speaker: "agent".into(),
        })
        .await;
        self.log(LineLog::Interrupt {
            at_ms: interrupted_at,
            reason: "far end spoke during the caller's line".into(),
            remaining_ms: remaining,
        })
        .await;
        self.record_speech(SpeechRecord {
            speaker: "agent".into(),
            far_end: false,
            start_ms: at,
            end_ms: interrupted_at,
            text: caller_text.to_string(),
            interrupted_ms: remaining,
        })
        .await;

        self.emit_speech(SpeechArgs {
            speaker: &role.name.to_lowercase(),
            text: &barge.care_line,
            url: Some(barge_url),
            ms: barge_ms,
            at_ms: interrupted_at,
            far_end: true,
            source: "barge",
            latency_ms: 0,
        })
        .await;
        let rest_start = interrupted_at + audio::duration_ms_16k(consumed);
        self.stream_samples(&barge_samples[consumed..], rest_start)
            .await?;
        let barge_end = self.now();
        self.on(MachineEvent::FarEndSpeechEnd { at_ms: barge_end })
            .await;
        self.record_speech(SpeechRecord {
            speaker: role.name.to_lowercase(),
            far_end: true,
            start_ms: interrupted_at,
            end_ms: barge_end,
            text: barge.care_line.clone(),
            interrupted_ms: 0,
        })
        .await;
        self.log(LineLog::Transcript {
            at_ms: barge_end,
            speaker: Speaker::Care,
            text: barge.care_line.clone(),
        })
        .await;
        let _ = self.send(
            AgentRole::Caller,
            LineEvent::Transcript {
                at_ms: barge_end,
                speaker: Speaker::Care,
                text: barge.care_line,
            },
        );
        self.caller_barge_done = true;
        self.last_barge_end = barge_end;
        Ok(Some(barge_end))
    }

    /// Stream a generated barge line until the detector confirms speech. The
    /// returned sample count lets the caller play the rest from the same point.
    async fn stream_until_speech(
        &mut self,
        samples: &[f32],
        start_ms: u64,
        max_ms: u64,
    ) -> Result<(Option<u64>, usize), String> {
        if samples.is_empty() {
            return Ok((None, 0));
        }
        if !self.app.detector_enabled {
            self.stream_samples(samples, start_ms).await?;
            return Ok((Some(start_ms), samples.len()));
        }
        let started = Instant::now();
        let chunks = samples.len().div_ceil(audio::CHUNK_SAMPLES_16K);
        let max_chunks = ((max_ms / audio::CHUNK_MS).max(2)) as usize;
        let mut consumed = 0;
        let mut onset = None;
        for index in 0..chunks.min(max_chunks) {
            sleep_until(started + Duration::from_millis(index as u64 * audio::CHUNK_MS)).await;
            let offset = index * audio::CHUNK_SAMPLES_16K;
            let end = (offset + audio::CHUNK_SAMPLES_16K).min(samples.len());
            let pcm = audio::pcm16(&samples[offset..end]);
            let response = self
                .detector
                .ingest(start_ms + index as u64 * audio::CHUNK_MS, &pcm)
                .await?;
            self.record_frames(&response.frames).await;
            if onset.is_none() && response.frames.iter().any(|frame| frame.speech >= 0.5) {
                onset = Some(start_ms + index as u64 * audio::CHUNK_MS);
            }
            consumed = end;
            if onset.is_some() && index as u64 * audio::CHUNK_MS >= 140 {
                break;
            }
        }
        sleep_until(started + Duration::from_millis(audio::duration_ms_16k(consumed))).await;
        Ok((onset, consumed))
    }

    async fn play_caller(&mut self, say: &SayCommand) -> Result<(u64, bool), String> {
        let at = self.now();
        let url = match &say.audio {
            Some(bytes) => Some(self.app.store_audio(bytes.clone()).await),
            None => None,
        };
        let audio_ms = match &say.audio {
            Some(bytes) => {
                let wav = audio::read_wav(bytes)?;
                audio::duration_ms_16k(audio::to_mono_16k(&wav).len())
            }
            None => say.audio_ms,
        };

        let source = if say.source.is_empty() {
            "generated"
        } else {
            &say.source
        };
        self.emit_speech(SpeechArgs {
            speaker: "agent",
            text: &say.text,
            url,
            ms: audio_ms,
            at_ms: at,
            far_end: false,
            source,
            latency_ms: say.latency_ms,
        })
        .await;
        self.last_caller_text = say.text.clone();
        self.caller_lines.push(say.text.clone());
        self.log(LineLog::Transcript {
            at_ms: at,
            speaker: Speaker::Caller,
            text: say.text.clone(),
        })
        .await;
        if say.audio.is_some() {
            self.log(LineLog::Audio {
                at_ms: at,
                role: "caller".into(),
                ms: audio_ms,
                bytes: say.audio.as_ref().map(Vec::len).unwrap_or(0),
            })
            .await;
        }
        let _ = self.send(
            AgentRole::Care,
            LineEvent::Transcript {
                at_ms: at,
                speaker: Speaker::Caller,
                text: say.text.clone(),
            },
        );

        self.on(MachineEvent::SelfSpeechStart {
            at_ms: at,
            reprompt: false,
        })
        .await;

        let barge_due = self.barge_in
            && self.plan.barge.is_some()
            && !self.caller_barge_done
            && !self.close_after_care
            && !self.care_lines.is_empty()
            && self.caller_lines.len() >= 2;
        if barge_due {
            if let Some(barge_end) = self.play_care_barge(&say.text, audio_ms, at).await? {
                return Ok((barge_end, true));
            }
        }

        if self.app.detector_enabled {
            self.stream_silence(audio_ms).await?;
        } else {
            let duration = if self.app.audio_skipped() {
                0
            } else {
                audio_ms
            };
            sleep(Duration::from_millis(duration)).await;
        }
        let end = self.now();
        self.record_speech(SpeechRecord {
            speaker: "agent".into(),
            far_end: false,
            start_ms: at,
            end_ms: end,
            text: say.text.clone(),
            interrupted_ms: 0,
        })
        .await;
        self.on(MachineEvent::SelfSpeechEnd { at_ms: end }).await;
        Ok((end, false))
    }

    async fn take_transfer(&mut self) -> Result<Option<TransferRequest>, String> {
        if let Some(transfer) = self.pending_transfer.take() {
            return Ok(Some(transfer));
        }
        let grace_ms = if self
            .role
            .as_ref()
            .and_then(|role| role.transfer_to.as_deref())
            .is_some()
        {
            5_000
        } else {
            500
        };
        let deadline = Instant::now() + Duration::from_millis(grace_ms);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            match tokio::time::timeout(remaining, self.commands.recv()).await {
                Ok(Some(Command::Transfer {
                    token,
                    department,
                    reason,
                })) if self.role_of(&token) == Some(AgentRole::Care) => {
                    return Ok(Some(TransferRequest { department, reason }));
                }
                Ok(Some(Command::Telemetry {
                    token,
                    agent,
                    kind,
                    name,
                    args,
                    result,
                    data,
                })) if self.role_of(&token) == Some(AgentRole::Care) => {
                    self.handle_telemetry(agent, kind, name, args, result, data)
                        .await;
                }
                Ok(Some(other)) => {
                    warn!(?other, "unexpected command while waiting for a transfer");
                }
                Ok(None) => return Err("command_channel_closed".into()),
                Err(_) => return Ok(None),
            }
        }
    }

    fn outcome_keys(&self, tool: &str) -> Vec<String> {
        let mut keys = Vec::new();
        if tool == self.plan.outcome.reference_tool {
            keys.push(self.plan.outcome.reference_key.clone());
        }
        if self.plan.outcome.detail_tool.as_deref() == Some(tool) {
            keys.extend(self.plan.outcome.detail_keys.iter().cloned());
        }
        for extra in &self.plan.outcome.additional_references {
            if extra.tool == tool {
                keys.push(extra.key.clone());
            }
        }
        keys
    }

    /// A tool counts only when every key the plan expects from it is present.
    /// The broadband outcome needs the complaint, the visit, and the credit.
    fn outcome_complete(&self) -> bool {
        self.plan.outcome.required_tools.iter().all(|tool| {
            let keys = self.outcome_keys(tool);
            if keys.is_empty() {
                return false;
            }
            let Some(trace) = self
                .care_tools
                .iter()
                .rev()
                .find(|trace| &trace.name == tool)
            else {
                return false;
            };
            keys.iter().all(|key| {
                trace
                    .data
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty())
            })
        })
    }

    /// A role that owns the outcome reference cannot hand the call to the next
    /// leg until the caller has verified that reference. The line holds the
    /// transfer and grants the caller a turn instead.
    fn transfer_reference_ready(&self) -> bool {
        let Some(role) = self.role.as_ref() else {
            return true;
        };
        if !role
            .tools
            .iter()
            .any(|tool| tool.name == self.plan.outcome.reference_tool)
        {
            return true;
        }
        let Some(check) = self.plan.caller.checks.first() else {
            return true;
        };
        self.verified_checks.iter().any(|kind| kind == &check.kind)
    }

    /// The care model is the talker, but the plan owns the next leg. When the
    /// current role has finished its own tools and the next leg is the credit
    /// leg the caller asked for, the line executes the plan's transfer instead
    /// of looping on a 4B that forgot to call it.
    fn auto_transfer_due(&self) -> Option<TransferRequest> {
        if !self.transfer_reference_ready() {
            return None;
        }
        let role = self.role.as_ref()?;
        let to = role.transfer_to.as_deref()?;
        let next = self.plan.legs.iter().position(|leg| {
            leg.department.eq_ignore_ascii_case(to) || leg.key.eq_ignore_ascii_case(to)
        })?;
        if next <= self.leg_index {
            return None;
        }
        let next_leg = &self.plan.legs[next];
        let credit_leg = next_leg
            .tools
            .iter()
            .any(|tool| tool.name == "issue_credit");
        if !credit_leg {
            // The front office exists to hand the fault to technical. A 4B
            // that answers the issue without calling its transfer must not
            // strand the call; the plan hands off after the caller's first
            // substantive turn.
            if !non_credit_transfer_due(
                &self.plan,
                self.leg_index,
                to,
                !self.caller_lines.is_empty(),
            ) {
                return None;
            }
            return Some(TransferRequest {
                department: to.to_string(),
                reason: "the front office hands the fault to the technical leg".into(),
            });
        }
        // Only the tools the outcome needs gate the credit transfer.
        // Informational tools such as lookup_account must not strand a call
        // that already has the complaint and the visit.
        if !outcome_tools_done(&self.plan, self.leg_index, &self.care_tools) {
            return None;
        }
        let asked = self.caller_lines.iter().any(|line| {
            let lower = line.to_lowercase();
            ["credit", "billing", "refund", "dispute", "compensation"]
                .iter()
                .any(|word| lower.contains(word))
        });
        if !asked {
            return None;
        }
        let reference = self
            .plan
            .legs
            .iter()
            .find_map(|leg| leg.facts.get(&self.plan.outcome.reference_key))?;
        if !self
            .care_lines
            .iter()
            .any(|line| line.to_uppercase().contains(&reference.to_uppercase()))
        {
            return None;
        }
        Some(TransferRequest {
            department: to.to_string(),
            reason: "the credit leg is due after the visit".into(),
        })
    }

    async fn dialogue(&mut self) -> Result<(), String> {
        for _ in 0..MAX_TURNS {
            let caller = self.wait_for_say(AgentRole::Caller, SAY_TIMEOUT_MS).await?;
            let text = caller.text.to_lowercase();
            let (mut caller_end, barged) = self.play_caller(&caller).await?;
            if barged {
                self.grant_caller_after_barge(caller_end).await?;
                let response = self.wait_for_say(AgentRole::Caller, SAY_TIMEOUT_MS).await?;
                let (response_end, _) = self.play_caller(&response).await?;
                caller_end = response_end;
            }

            let outcome_done = self.outcome_complete();
            let outcome_reference = self
                .plan
                .legs
                .iter()
                .find_map(|leg| leg.facts.get(&self.plan.outcome.reference_key))
                .cloned();
            let confirms = outcome_reference
                .as_deref()
                .is_some_and(|reference| caller_confirms(&text, reference));
            if outcome_done
                && checks_verified(&self.plan.caller.checks, &self.verified_checks)
                && (caller_closes(&text) || confirms)
            {
                self.close_after_care = true;
            }

            self.grant_care(caller_end).await?;
            let care = self.wait_for_say(AgentRole::Care, SAY_TIMEOUT_MS).await?;
            let (mut speech_end, mut care_barged) = self.play_care_turn(care).await?;
            let mut barge_rounds = 0;
            while care_barged && barge_rounds < 2 {
                self.grant_care_after_barge(self.last_barge_end).await?;
                let response = self.wait_for_say(AgentRole::Care, SAY_TIMEOUT_MS).await?;
                let (end, next_barged) = self.play_care_turn(response).await?;
                speech_end = end;
                care_barged = next_barged;
                barge_rounds += 1;
            }

            if let Some(transfer) = self.take_transfer().await? {
                if self.transfer_reference_ready() {
                    self.handle_transfer(transfer, speech_end).await?;
                } else {
                    info!("holding the transfer until the caller verifies the reference");
                    self.pending_transfer = Some(transfer);
                    self.grant_caller(speech_end, TurnReason::Reply).await?;
                }
                continue;
            }
            if let Some(transfer) = self.auto_transfer_due() {
                info!(reason = %transfer.reason, "plan transfer");
                self.handle_transfer(transfer, speech_end).await?;
                continue;
            }

            if self.close_after_care {
                self.finish_conversation().await?;
                return Ok(());
            }

            self.grant_caller(speech_end, TurnReason::Reply).await?;
        }
        Err("turn_budget_exhausted".into())
    }

    async fn handle_transfer(
        &mut self,
        transfer: TransferRequest,
        speech_end: u64,
    ) -> Result<(), String> {
        info!(reason = %transfer.reason, "transfer requested by the care role");
        let next_index = self
            .plan
            .legs
            .iter()
            .position(|leg| {
                leg.department.eq_ignore_ascii_case(&transfer.department)
                    || leg.key.eq_ignore_ascii_case(&transfer.department)
            })
            .filter(|index| *index > self.leg_index);
        let Some(next_index) = next_index else {
            return Err(format!("unknown_transfer_target: {}", transfer.department));
        };
        let next = self.plan.legs[next_index].clone();
        let wait_s = next.wait_s;
        let from = self
            .role
            .as_ref()
            .map(|role| role.name.clone())
            .unwrap_or_else(|| "the previous agent".to_string());
        let to = next.name.clone();
        self.leg_index = next_index;
        self.transfers += 1;
        self.total_wait_s += wait_s;
        self.hold_ms = u64::from(wait_s) * 1_000;

        let hold_silent = std::env::var("LINE_HOLD_SILENT").is_ok_and(|value| value.trim() == "1");
        self.app
            .emit(UiEvent::Transfer {
                from: from.clone(),
                to: to.clone(),
                department: next.department.clone(),
                wait_s,
                note: format!("{wait_s} s hold. {to} joins the call."),
                hold_offset_ms: HOLD_MUSIC_OFFSET_MS,
                silent: hold_silent,
            })
            .await;
        let transfer_at = self.now();
        self.record_transfer(TransferRecord {
            at_ms: transfer_at,
            from: from.clone(),
            to: to.clone(),
            department: next.department.clone(),
            wait_s,
            hold_start_ms: transfer_at,
            hold_end_ms: transfer_at,
        })
        .await;
        self.on(MachineEvent::TransferRequested { at_ms: transfer_at })
            .await;

        if wait_s > 0 {
            self.run_hold(wait_s).await?;
        }

        let brief = self.transfer_brief(&next);
        self.connect_role(next, brief).await?;
        let _ = speech_end;
        Ok(())
    }

    fn transfer_brief(&self, next: &RoleBrief) -> String {
        let caller = if self.last_caller_text.is_empty() {
            self.caller_lines.last().cloned().unwrap_or_default()
        } else {
            self.last_caller_text.clone()
        };
        let previous = if self.last_care_text.is_empty() {
            self.care_lines.last().cloned().unwrap_or_default()
        } else {
            self.last_care_text.clone()
        };
        let mobile_digits = self
            .plan
            .caller
            .facts
            .get("registered_mobile")
            .map(|value| value.replace(' ', ""))
            .unwrap_or_default();
        let mobile = self
            .caller_lines
            .iter()
            .rev()
            .find(|line| digits(line).contains(&mobile_digits))
            .cloned()
            .unwrap_or_default();
        let from = self
            .role
            .as_ref()
            .map(|role| role.name.clone())
            .unwrap_or_else(|| "the previous agent".to_string());
        let from_department = self
            .role
            .as_ref()
            .map(|role| role.department.clone())
            .unwrap_or_default();

        let mut brief = format!(
            "{from} from {from_department} has transferred the call to you, {to} in {to_department}. {from} is the agent who transferred the call, not the caller. The caller said: \"{caller}\"",
            to = next.name,
            to_department = next.department,
        );
        if !previous.is_empty() {
            brief.push_str(&format!(" {from} said: \"{previous}\""));
        }
        if !mobile.is_empty() {
            brief.push_str(&format!(
                " The caller gave the registered mobile: \"{mobile}\""
            ));
        }
        brief
    }

    async fn finish_conversation(&mut self) -> Result<(), String> {
        let outcome = self.outcome();
        self.app
            .emit(UiEvent::Outcome {
                label: outcome.label,
                reference: outcome.reference,
                extra_label: outcome.extra_label,
                extra_reference: outcome.extra_reference,
                detail: outcome.detail,
                follow_up: outcome.follow_up,
                user_wait_s: self.total_wait_s,
                transfers: self.transfers,
                verified: outcome.verified,
            })
            .await;
        self.finish("completed", "Everything's confirmed.").await
    }

    async fn finish(&mut self, reason: &str, text: &str) -> Result<(), String> {
        let at = self.now();
        self.on(MachineEvent::Ended { at_ms: at }).await;
        self.app
            .emit(UiEvent::Ended {
                at_ms: at,
                reason: reason.into(),
                text: text.into(),
            })
            .await;
        let _ = self.send(
            AgentRole::Caller,
            LineEvent::Ended {
                at_ms: at,
                reason: reason.into(),
            },
        );
        let _ = self.send(
            AgentRole::Care,
            LineEvent::Ended {
                at_ms: at,
                reason: reason.into(),
            },
        );
        if let Some(recorder) = self.app.evidence.lock().await.as_mut() {
            recorder.end(EndRecord {
                at_ms: at,
                reason: reason.into(),
                text: text.into(),
            });
        }
        for losing in &self.plan.losing_legs {
            self.app
                .emit(UiEvent::Cancelled {
                    leg: losing.leg.clone(),
                    reason: "Another leg reached a verified human first.".into(),
                })
                .await;
        }
        self.app.emit(UiEvent::Finished).await;
        Ok(())
    }

    fn outcome(&self) -> OutcomeView {
        let now = Local::now().date_naive();
        let extracted = extract_outcome(&self.care_lines.join(" "), now);
        let tool_field = |tool: &str, key: &str| {
            self.care_tools
                .iter()
                .rev()
                .filter(|trace| trace.name == tool)
                .find_map(|trace| trace.data.get(key).and_then(Value::as_str))
                .map(str::to_string)
        };

        let reference = tool_field(
            &self.plan.outcome.reference_tool,
            &self.plan.outcome.reference_key,
        )
        .or_else(|| {
            if self.plan.id.as_str() == "broadband_outage" {
                extracted.complaint_id.clone()
            } else {
                None
            }
        })
        .unwrap_or_else(|| self.plan.outcome.fallback_ref.clone());

        let extra = self
            .plan
            .outcome
            .additional_references
            .first()
            .and_then(|reference| {
                tool_field(&reference.tool, &reference.key)
                    .map(|value| (reference.label.clone(), value))
            });

        let detail = self
            .plan
            .outcome
            .detail_tool
            .as_deref()
            .map(|tool| {
                self.plan
                    .outcome
                    .detail_keys
                    .iter()
                    .filter_map(|key| tool_field(tool, key))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|detail| !detail.is_empty())
            .unwrap_or_else(|| "To be confirmed".to_string());

        let visit_date = tool_field("book_visit", "date")
            .and_then(|date| NaiveDate::parse_from_str(&date, "%d %B %Y").ok())
            .or(extracted.promised_at);
        let follow_up = if self.plan.outcome.follow_up.trim().is_empty() {
            visit_date
                .and_then(|date| date.checked_add_days(Days::new(1)))
                .map(|date| format!("{}, 11 am", date_label(date)))
                .unwrap_or_default()
        } else {
            self.plan.outcome.follow_up.clone()
        };

        OutcomeView {
            label: self.plan.outcome.label.clone(),
            reference,
            extra_label: extra
                .as_ref()
                .map(|(label, _)| label.clone())
                .unwrap_or_default(),
            extra_reference: extra.map(|(_, value)| value).unwrap_or_default(),
            detail,
            follow_up,
            verified: self.verified_checks.clone(),
        }
    }

    fn detector_frames_between(&self, start_ms: u64, end_ms: u64) -> Vec<(u64, f32)> {
        self.detector.frames_between(start_ms, end_ms)
    }

    fn speech_segments(&self, frames: &[(u64, f32)]) -> Vec<audio::SpeechSegment> {
        audio::speech_segments(
            frames,
            env_f32("LINE_VAD_THRESHOLD", 0.5),
            env_u64("LINE_MIN_SPEECH_MS", 120),
            env_u64("LINE_MIN_SILENCE_MS", 200),
        )
    }
}

/// The front office's only job is the handoff. It may hand off as soon as the
/// caller has stated the issue; the next technical leg is not the credit leg.
fn non_credit_transfer_due(
    plan: &CallPlan,
    leg_index: usize,
    to: &str,
    caller_spoke: bool,
) -> bool {
    if !caller_spoke {
        return false;
    }
    let Some(next) = plan.legs.iter().position(|leg| {
        leg.department.eq_ignore_ascii_case(to) || leg.key.eq_ignore_ascii_case(to)
    }) else {
        return false;
    };
    next > leg_index
        && !plan.legs[next]
            .tools
            .iter()
            .any(|tool| tool.name == "issue_credit")
}

/// A leg has finished when every outcome tool it owns has returned. A
/// diagnostic or lookup tool is not an outcome tool: a 4B that skipped the
/// account lookup must not block the credit transfer.
fn outcome_tools_done(plan: &CallPlan, leg_index: usize, care_tools: &[ToolData]) -> bool {
    let Some(leg) = plan.legs.get(leg_index) else {
        return false;
    };
    leg.tools
        .iter()
        .filter(|tool| tool.name != "transfer")
        .filter(|tool| {
            plan.outcome
                .required_tools
                .iter()
                .any(|name| name == &tool.name)
        })
        .all(|tool| care_tools.iter().any(|trace| trace.name == tool.name))
}

/// The caller's closing line after the outcome is confirmed. The line closes
/// the call on a natural sign-off instead of requiring one fixed sentence.
fn caller_confirms(text: &str, reference: &str) -> bool {
    !text.contains('?') && text.to_uppercase().contains(&reference.to_uppercase())
}

/// A closing line may end the call only after every reference check the brief
/// asks for has been verified. The caller must not close on the visit while the
/// complaint reference is still unspoken or unverified.
fn checks_verified(checks: &[ReferenceCheck], verified: &[String]) -> bool {
    checks
        .iter()
        .all(|check| verified.iter().any(|kind| kind == &check.kind))
}

fn caller_closes(text: &str) -> bool {
    let text = text.to_lowercase();
    if text.contains('?') {
        return false;
    }
    [
        "everything",
        "all set",
        "confirmed",
        "have a good day",
        "thank you",
        "thanks",
        "take care",
        "goodbye",
        "bye",
        "that's all",
        "that's everything",
        "all done",
    ]
    .iter()
    .any(|phrase| text.contains(phrase))
}

fn take_wrapped(samples: &[f32], offset: usize, len: usize, silent: bool) -> Vec<f32> {
    if silent {
        return vec![0.0; len];
    }
    let mut out = Vec::with_capacity(len);
    for index in 0..len {
        out.push(samples[(offset + index) % samples.len()]);
    }
    out
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

fn env_f32(key: &str, default: f32) -> f32 {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

fn date_label(date: NaiveDate) -> String {
    date.format("%-d %b").to_string()
}

async fn sleep_until(deadline: Instant) {
    let now = Instant::now();
    if deadline > now {
        sleep(deadline - now).await;
    }
}

#[cfg(test)]
mod close_tests {
    use super::{caller_closes, caller_confirms, checks_verified};
    use seedha_line_protocol::ReferenceCheck;

    fn check(kind: &str) -> ReferenceCheck {
        ReferenceCheck {
            kind: kind.into(),
            hash: 0,
            pair_hash: None,
        }
    }

    #[test]
    fn a_closing_line_waits_for_every_reference_check() {
        let checks = vec![check("complaint"), check("credit")];
        assert!(!checks_verified(&checks, &[]));
        assert!(!checks_verified(&checks, &["complaint".into()]));
        assert!(checks_verified(
            &checks,
            &["complaint".into(), "credit".into()]
        ));
        assert!(checks_verified(&[], &[]));
    }

    #[test]
    fn a_natural_sign_off_closes_after_the_credit() {
        assert!(caller_closes("Thank you, Suresh. I'll take care of it."));
        assert!(caller_closes("Have a good day."));
        assert!(caller_closes("Everything is confirmed."));
        assert!(caller_closes("Thanks, all set."));
    }

    #[test]
    fn a_question_or_a_bare_thanks_does_not_close() {
        assert!(!caller_closes("Thank you. What about the visit?"));
        assert!(!caller_closes("I'll hold."));
    }

    #[test]
    fn repeating_the_outcome_reference_confirms_the_call() {
        assert!(caller_confirms(
            "Order ID: ORDER-5521. Installation date: 2 December 2026.",
            "ORDER-5521"
        ));
        assert!(!caller_confirms(
            "Is the order ID ORDER-5521?",
            "ORDER-5521"
        ));
        assert!(!caller_confirms("The order is confirmed.", "ORDER-5521"));
    }
}

#[cfg(test)]
mod outcome_tests {
    use super::{non_credit_transfer_due, outcome_tools_done, ToolData};
    use serde_json::json;

    fn tool(name: &str) -> ToolData {
        ToolData {
            name: name.into(),
            data: json!({}),
        }
    }

    #[test]
    fn the_front_office_hands_off_after_the_caller_speaks() {
        let plan = seedha_core::route(
            "My Airtel broadband has been down for three days and I need a credit note.",
        );
        assert_eq!(plan.legs[0].key, "front-office");
        assert!(non_credit_transfer_due(
            &plan,
            0,
            "Airtel broadband technical",
            true
        ));
        assert!(!non_credit_transfer_due(
            &plan,
            0,
            "Airtel broadband technical",
            false
        ));
        assert!(!non_credit_transfer_due(
            &plan,
            1,
            "Airtel billing and retention",
            true
        ));
    }

    #[test]
    fn a_missing_lookup_does_not_block_the_credit_transfer() {
        let plan = seedha_core::route(
            "My Airtel broadband has been down for three days and I need a credit note.",
        );
        assert_eq!(plan.legs[1].key, "technical");
        let done = vec![tool("create_complaint"), tool("book_visit")];
        assert!(outcome_tools_done(&plan, 1, &done));
    }

    #[test]
    fn a_missing_complaint_or_visit_blocks_the_credit_transfer() {
        let plan = seedha_core::route(
            "My Airtel broadband has been down for three days and I need a credit note.",
        );
        assert!(!outcome_tools_done(&plan, 1, &[tool("book_visit")]));
        assert!(!outcome_tools_done(&plan, 1, &[tool("create_complaint")]));
        let done = vec![
            tool("lookup_account"),
            tool("create_complaint"),
            tool("book_visit"),
        ];
        assert!(outcome_tools_done(&plan, 1, &done));
    }
}
