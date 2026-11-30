use std::sync::Arc;

use futures::future::join_all;
use seedha_adapters::speech::mock::MockSpeech;
use seedha_adapters::speech::Speech;
use seedha_adapters::telephony::mock::MockTelephony;
use seedha_adapters::telephony::trace::{Trace, TraceEvent};
use seedha_adapters::telephony::{Telephony, TelephonyEvent};
use seedha_core::{EntryPoint, EscalationLevel, IssueKind, LegEvent, LegState, LegStateMachine};
use tokio::sync::broadcast;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayReport {
    pub trace: String,
    pub legs: usize,
    pub reached_human: usize,
    pub first_human_s: Option<u32>,
    pub first_human_department: Option<String>,
    pub transfers: usize,
    pub wrong_department: usize,
    pub false_transfers: usize,
}

impl ReplayReport {
    pub fn format(&self) -> String {
        let first_human = match (self.first_human_s, self.first_human_department.as_deref()) {
            (Some(seconds), Some(department)) => format!("{seconds}s ({department})"),
            (Some(seconds), None) => format!("{seconds}s"),
            (None, _) => "none".into(),
        };

        format!(
            "trace: {}\nlegs: {}\nreached human: {}/{}\nfirst human: {}\ntransfers: {}\nwrong department: {}\nfalse transfers: {}",
            self.trace,
            self.legs,
            self.reached_human,
            self.legs,
            first_human,
            self.transfers,
            self.wrong_department,
            self.false_transfers,
        )
    }
}

pub async fn replay(trace: Trace, speed: f64) -> ReplayReport {
    let name = trace.name().to_string();
    let legs = trace.legs();
    let metrics = trace_metrics(&trace);
    let telephony = Arc::new(MockTelephony::with_speed(trace.clone(), speed));
    let speech = Arc::new(MockSpeech::new());

    let runs = trace.leg_names().into_iter().map(|leg| {
        let entry = entry_for(&trace, leg);
        let telephony = telephony.clone();
        let speech = speech.clone();
        let leg = leg.to_string();

        async move { run_leg(telephony, speech, entry, leg).await }
    });

    let outcomes = join_all(runs).await;

    let reached_human = outcomes
        .iter()
        .filter(|outcome| outcome.human_s.is_some())
        .count();

    let first = outcomes
        .iter()
        .filter_map(|outcome| {
            outcome
                .human_s
                .map(|seconds| (seconds, outcome.leg.as_str()))
        })
        .min_by_key(|(seconds, _)| *seconds);

    let (first_human_s, first_human_department) = match first {
        Some((seconds, leg)) => (
            Some(seconds),
            trace
                .department(leg)
                .map(str::to_string)
                .or_else(|| Some(entry_for(&trace, leg).department)),
        ),
        None => (None, None),
    };

    ReplayReport {
        trace: name,
        legs,
        reached_human,
        first_human_s,
        first_human_department,
        transfers: metrics.transfers,
        wrong_department: metrics.wrong_department,
        false_transfers: metrics.false_transfers,
    }
}

struct LegRun {
    leg: String,
    human_s: Option<u32>,
}

struct TraceMetrics {
    transfers: usize,
    wrong_department: usize,
    false_transfers: usize,
}

fn trace_metrics(trace: &Trace) -> TraceMetrics {
    let mut metrics = TraceMetrics {
        transfers: 0,
        wrong_department: 0,
        false_transfers: 0,
    };

    for leg in trace.leg_names() {
        let mut department_ok = None;

        for line in trace.lines(leg) {
            match &line.event {
                TraceEvent::Transfer { .. } => {
                    metrics.transfers += 1;
                    if department_ok == Some(true) {
                        metrics.false_transfers += 1;
                    }
                }
                TraceEvent::Department { ok, .. } => {
                    if !ok {
                        metrics.wrong_department += 1;
                    }
                    department_ok = Some(*ok);
                }
                _ => {}
            }
        }
    }

    metrics
}

fn entry_for(trace: &Trace, leg: &str) -> EntryPoint {
    EntryPoint {
        id: Uuid::new_v4(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        channel: leg.to_string(),
        department: trace
            .department(leg)
            .map(str::to_string)
            .unwrap_or_else(|| "unknown".into()),
        level: EscalationLevel::FrontLine,
        expected_wait_s: 420,
        opens_at: 0,
        closes_at: 24,
        ask_template: "a line test and a credit note".into(),
        active: true,
    }
}

async fn run_leg(
    telephony: Arc<MockTelephony>,
    speech: Arc<MockSpeech>,
    entry: EntryPoint,
    leg: String,
) -> LegRun {
    let mut events = telephony.subscribe();

    let handle = match telephony.dial(Uuid::new_v4(), &entry).await {
        Ok(handle) => handle,
        Err(_) => {
            return LegRun { leg, human_s: None };
        }
    };

    let mut machine = LegStateMachine::new().with_department(entry.department);
    let mut human_s = None;

    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        };

        if event.leg() != handle {
            continue;
        }

        match event {
            TelephonyEvent::Answered { at, .. } => {
                machine.on_event(LegEvent::Answered { at });
            }
            TelephonyEvent::Prompt { text, options, .. } => {
                machine.on_event(LegEvent::Prompt { text, options });
            }
            TelephonyEvent::HoldStarted { .. } => {
                machine.on_event(LegEvent::HoldStarted);
            }
            TelephonyEvent::Media { chunk, .. } => {
                // Text replay carries no PCM, so the denoiser would pass it
                // through unchanged and the fixture levels would stay intact.
                let transcript = speech
                    .transcribe(chunk.clone())
                    .await
                    .map(|transcript| transcript.text)
                    .unwrap_or_default();

                machine.on_event(LegEvent::AudioWindow {
                    speech: chunk.speech,
                    music: chunk.music,
                    transcript,
                });

                if human_s.is_none() && reached_human(&machine) {
                    human_s = Some(u32::try_from(chunk.at_ms / 1_000).unwrap_or(u32::MAX));
                }
            }
            TelephonyEvent::Ended { reason, .. } => {
                machine.on_event(LegEvent::Ended { reason });
                break;
            }
        }
    }

    LegRun { leg, human_s }
}

fn reached_human(machine: &LegStateMachine) -> bool {
    matches!(
        machine.state(),
        LegState::HumanDetected
            | LegState::VerifyingDepartment
            | LegState::Bridging
            | LegState::Bridged
    )
}
