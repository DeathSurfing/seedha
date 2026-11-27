use std::sync::Arc;

use seedha_adapters::model::ModelClient;
use seedha_adapters::speech::Speech;
use seedha_adapters::telephony::Telephony;
use seedha_core::EntryPoint;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::leg_runner::{LegOutcome, LegRunner};

const MAX_LEGS: usize = 3;

#[derive(Debug)]
pub struct SupervisorResult {
    pub winner: Option<LegOutcome>,
    pub outcomes: Vec<LegOutcome>,
    pub cancelled: usize,
}

impl SupervisorResult {
    pub fn reached_human(&self) -> bool {
        self.winner.is_some()
    }
}

pub async fn supervise(
    request_id: Uuid,
    entries: Vec<EntryPoint>,
    telephony: Arc<dyn Telephony>,
    speech: Arc<dyn Speech>,
    model: Arc<dyn ModelClient>,
    cancel: CancellationToken,
) -> SupervisorResult {
    let mut legs = JoinSet::new();

    for entry in entries.into_iter().take(MAX_LEGS) {
        let telephony = telephony.clone();
        let speech = speech.clone();
        let model = model.clone();
        let leg_cancel = cancel.child_token();

        legs.spawn(async move {
            LegRunner::new(request_id, entry, telephony, speech, model, leg_cancel)
                .run()
                .await
        });
    }

    let mut winner = None;
    let mut outcomes = Vec::new();

    while let Some(joined) = legs.join_next().await {
        match joined {
            Ok(outcome) => {
                if outcome.is_human() && winner.is_none() {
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
