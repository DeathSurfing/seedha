use std::sync::Arc;

use seedha_adapters::model::ModelClient;
use seedha_adapters::speech::{Speech, Voice};
use seedha_adapters::telephony::Telephony;
use seedha_core::{consent_gate, disclosure, ConsentRecord, EntryPoint, Outcome};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::leg_runner::{LegOutcome, LegRunner};
use crate::writer::CallEventRecord;

const MAX_LEGS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct LegSpec {
    pub leg_id: Uuid,
    pub entry: EntryPoint,
}

impl LegSpec {
    pub fn new(leg_id: Uuid, entry: EntryPoint) -> Self {
        Self { leg_id, entry }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallContext {
    pub request_id: Uuid,
    pub user_phone: String,
    pub consent: Option<ConsentRecord>,
}

#[derive(Debug)]
pub struct SupervisorResult {
    pub winner: Option<LegOutcome>,
    pub outcomes: Vec<LegOutcome>,
    pub cancelled: usize,
}

impl SupervisorResult {
    pub fn bridged(&self) -> bool {
        matches!(self.winner, Some(LegOutcome::Bridged { .. }))
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        match &self.winner {
            Some(LegOutcome::Bridged {
                outcome: Some(outcome),
                ..
            }) => Some(outcome),
            _ => None,
        }
    }
}

pub async fn supervise(
    call: CallContext,
    legs: Vec<LegSpec>,
    telephony: Arc<dyn Telephony>,
    speech: Arc<dyn Speech>,
    model: Arc<dyn ModelClient>,
    cancel: CancellationToken,
    events: Option<mpsc::UnboundedSender<CallEventRecord>>,
) -> SupervisorResult {
    let CallContext {
        request_id,
        user_phone,
        consent,
    } = call;

    if let Err(error) = consent_gate(consent.as_ref()) {
        return failed_before_dial(legs, format!("consent gate: {error}"));
    }

    let user_leg = match telephony.dial_user(request_id, &user_phone).await {
        Ok(handle) => handle,
        Err(error) => {
            return failed_before_dial(legs, format!("user dial failed: {error}"));
        }
    };

    if let Err(error) = speak_disclosure(&*telephony, &*speech, user_leg).await {
        telephony.hangup(&user_leg).await.ok();
        return failed_before_dial(legs, format!("disclosure failed: {error}"));
    }

    let mut tasks = JoinSet::new();

    for leg in legs.into_iter().take(MAX_LEGS) {
        let telephony = telephony.clone();
        let speech = speech.clone();
        let model = model.clone();
        let events = events.clone();
        let leg_cancel = cancel.child_token();
        let consent = consent.clone();
        let user_phone = user_phone.clone();

        tasks.spawn(async move {
            let mut runner = LegRunner::new(
                request_id, leg.leg_id, leg.entry, telephony, speech, model, leg_cancel,
            )
            .with_user_leg(user_leg)
            .with_consent(consent)
            .with_user_phone(user_phone);
            if let Some(events) = events {
                runner = runner.with_events(events);
            }

            runner.run().await
        });
    }

    let mut winner = None;
    let mut outcomes = Vec::new();

    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(outcome) => {
                if outcome.is_bridged() && winner.is_none() {
                    winner = Some(outcome.clone());
                    cancel.cancel();
                }
                outcomes.push(outcome);
            }
            Err(error) => {
                tracing::error!(error = %error, "a leg task failed to join");
            }
        }
    }

    if winner.is_none() {
        telephony.hangup(&user_leg).await.ok();
    }

    let cancelled = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, LegOutcome::Cancelled { .. }))
        .count();

    SupervisorResult {
        winner,
        outcomes,
        cancelled,
    }
}

fn failed_before_dial(legs: Vec<LegSpec>, error: String) -> SupervisorResult {
    let outcomes = legs
        .into_iter()
        .take(MAX_LEGS)
        .map(|leg| LegOutcome::Failed {
            leg: None,
            entry: leg.entry,
            error: error.clone(),
        })
        .collect();

    SupervisorResult {
        winner: None,
        outcomes,
        cancelled: 0,
    }
}

async fn speak_disclosure(
    telephony: &dyn Telephony,
    speech: &dyn Speech,
    user_leg: seedha_adapters::telephony::LegHandle,
) -> Result<(), String> {
    let clip = speech
        .synthesize(disclosure(), Voice::default())
        .await
        .map_err(|error| error.to_string())?;

    telephony
        .speak(&user_leg, clip)
        .await
        .map_err(|error| error.to_string())
}
