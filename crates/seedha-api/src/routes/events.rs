use std::convert::Infallible;
use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::Stream;
use serde::Deserialize;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::error::ApiError;
use crate::events::LiveEvent;
use crate::state::AppState;

const TERMINAL_POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    pub after: Option<u64>,
}

pub async fn stream(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Query(query): Query<EventsQuery>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let after = last_event_id(&headers).or(query.after).unwrap_or(0);
    let subscription = state
        .bus
        .subscribe(id, after)
        .ok_or_else(|| ApiError::not_found(format!("request {id}")))?;

    let bus = state.bus.clone();
    let runtime = state.runtimes.get(id);

    let stream = async_stream::stream! {
        let mut last = after;

        for event in subscription.history {
            if event.seq <= last {
                continue;
            }
            last = event.seq;
            yield Ok(sse_event(&event));
        }

        let mut receiver = subscription.receiver;
        let mut ticker = tokio::time::interval(TERMINAL_POLL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            let mut batch: Vec<LiveEvent> = Vec::new();
            let mut finished = false;

            tokio::select! {
                received = receiver.recv() => match received {
                    Ok(event) => {
                        if event.seq > last {
                            batch.push(event);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        batch.extend(bus.history_after(id, last));
                    }
                    Err(broadcast::error::RecvError::Closed) => finished = true,
                },
                _ = ticker.tick() => {
                    if runtime
                        .as_ref()
                        .is_some_and(|runtime| runtime.is_terminal())
                    {
                        batch.extend(bus.history_after(id, last));
                        finished = true;
                    }
                }
            }

            for event in batch {
                if event.seq <= last {
                    continue;
                }
                last = event.seq;
                yield Ok(sse_event(&event));
            }

            if finished {
                break;
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

fn sse_event(event: &LiveEvent) -> Event {
    Event::default()
        .id(event.seq.to_string())
        .json_data(event)
        .expect("a live event is serializable")
}

fn last_event_id(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("last-event-id")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}
