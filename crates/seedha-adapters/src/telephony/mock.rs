use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use seedha_core::leg::EndReason;
use seedha_core::EntryPoint;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::trace::{Trace, TraceError};
use super::{AudioClip, LegHandle, Telephony, TelephonyError, TelephonyEvent};

const CHANNEL_CAPACITY: usize = 256;

pub struct MockTelephony {
    trace: Trace,
    speed: f64,
    sender: broadcast::Sender<TelephonyEvent>,
    state: Mutex<MockState>,
}

#[derive(Default)]
struct MockState {
    allocated: BTreeSet<String>,
    agents: Vec<LegHandle>,
    users: Vec<(LegHandle, String)>,
    legs: HashMap<LegHandle, LegRun>,
    presses: HashMap<LegHandle, Vec<char>>,
    clips: HashMap<LegHandle, Vec<AudioClip>>,
    bridges: Vec<(LegHandle, LegHandle)>,
}

struct LegRun {
    task: JoinHandle<()>,
    ended: bool,
}

impl MockTelephony {
    pub fn new(trace: Trace) -> Self {
        Self::with_speed(trace, 1.0)
    }

    pub fn with_speed(trace: Trace, speed: f64) -> Self {
        assert!(speed.is_finite() && speed > 0.0, "speed must be positive");

        let (sender, _) = broadcast::channel(CHANNEL_CAPACITY);

        Self {
            trace,
            speed,
            sender,
            state: Mutex::new(MockState::default()),
        }
    }

    pub fn from_jsonl(name: &str, jsonl: &str, speed: f64) -> Result<Self, TraceError> {
        Ok(Self::with_speed(Trace::parse(name, jsonl)?, speed))
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn pressed_digits(&self, handle: &LegHandle) -> Vec<char> {
        self.state
            .lock()
            .expect("mock telephony state")
            .presses
            .get(handle)
            .cloned()
            .unwrap_or_default()
    }

    pub fn spoken_clips(&self, handle: &LegHandle) -> Vec<AudioClip> {
        self.state
            .lock()
            .expect("mock telephony state")
            .clips
            .get(handle)
            .cloned()
            .unwrap_or_default()
    }

    pub fn agent_legs(&self) -> Vec<LegHandle> {
        self.state
            .lock()
            .expect("mock telephony state")
            .agents
            .clone()
    }

    pub fn user_legs(&self) -> Vec<(LegHandle, String)> {
        self.state
            .lock()
            .expect("mock telephony state")
            .users
            .clone()
    }

    pub fn bridges(&self) -> Vec<(LegHandle, LegHandle)> {
        self.state
            .lock()
            .expect("mock telephony state")
            .bridges
            .clone()
    }
}

#[async_trait::async_trait]
impl Telephony for MockTelephony {
    async fn dial(
        &self,
        _request_id: Uuid,
        entry: &EntryPoint,
    ) -> Result<LegHandle, TelephonyError> {
        let (leg_name, handle) = {
            let mut state = self.state.lock().expect("mock telephony state");

            let leg_name = if self.trace.has_leg(&entry.channel)
                && !state.allocated.contains(&entry.channel)
            {
                Some(entry.channel.clone())
            } else {
                self.trace
                    .leg_names()
                    .into_iter()
                    .find(|name| !state.allocated.contains(*name))
                    .map(str::to_string)
            }
            .ok_or(TelephonyError::NoTraceLeft)?;

            state.allocated.insert(leg_name.clone());
            let handle = LegHandle::new(Uuid::new_v4());
            state.presses.insert(handle, Vec::new());
            state.clips.insert(handle, Vec::new());
            (leg_name, handle)
        };

        let events = self.trace.telephony_events(&leg_name, handle);
        let sender = self.sender.clone();
        let speed = self.speed;

        let task = tokio::spawn(async move {
            let started = tokio::time::Instant::now();

            for (at_ms, event) in events {
                let target = Duration::from_secs_f64((at_ms as f64 / 1_000.0) / speed);
                let elapsed = started.elapsed();
                if target > elapsed {
                    tokio::time::sleep(target - elapsed).await;
                }

                if sender.send(event).is_err() {
                    break;
                }
            }
        });

        self.state
            .lock()
            .expect("mock telephony state")
            .legs
            .insert(handle, LegRun { task, ended: false });

        self.state
            .lock()
            .expect("mock telephony state")
            .agents
            .push(handle);

        Ok(handle)
    }

    async fn dial_user(&self, _request_id: Uuid, phone: &str) -> Result<LegHandle, TelephonyError> {
        if phone.trim().is_empty() {
            return Err(TelephonyError::Message("a user phone is required".into()));
        }

        let handle = LegHandle::new(Uuid::new_v4());
        // The user leg has no recorded trace. It stays open until the bridge
        // or the supervisor's hangup.
        let task = tokio::spawn(std::future::pending::<()>());

        let mut state = self.state.lock().expect("mock telephony state");
        state.legs.insert(handle, LegRun { task, ended: false });
        state.presses.insert(handle, Vec::new());
        state.clips.insert(handle, Vec::new());
        state.users.push((handle, phone.to_string()));

        Ok(handle)
    }

    async fn press(&self, handle: &LegHandle, digit: char) -> Result<(), TelephonyError> {
        if !(digit.is_ascii_digit() || digit == '*' || digit == '#') {
            return Err(TelephonyError::Message(format!("invalid digit {digit}")));
        }

        let mut state = self.state.lock().expect("mock telephony state");
        let run = state
            .legs
            .get(handle)
            .ok_or(TelephonyError::UnknownLeg(*handle))?;

        if run.ended {
            return Err(TelephonyError::Ended(*handle));
        }

        state
            .presses
            .get_mut(handle)
            .expect("press log exists for every dialed leg")
            .push(digit);

        Ok(())
    }

    async fn speak(&self, handle: &LegHandle, clip: AudioClip) -> Result<(), TelephonyError> {
        let mut state = self.state.lock().expect("mock telephony state");
        let run = state
            .legs
            .get(handle)
            .ok_or(TelephonyError::UnknownLeg(*handle))?;

        if run.ended {
            return Err(TelephonyError::Ended(*handle));
        }

        state
            .clips
            .get_mut(handle)
            .expect("clip log exists for every dialed leg")
            .push(clip);

        Ok(())
    }

    async fn bridge(&self, agent: &LegHandle, user: &LegHandle) -> Result<(), TelephonyError> {
        let mut state = self.state.lock().expect("mock telephony state");

        if !state.legs.contains_key(agent) {
            return Err(TelephonyError::UnknownLeg(*agent));
        }
        if !state.legs.contains_key(user) {
            return Err(TelephonyError::UnknownLeg(*user));
        }

        state.bridges.push((*agent, *user));
        Ok(())
    }

    async fn hangup(&self, handle: &LegHandle) -> Result<(), TelephonyError> {
        let ended = {
            let mut state = self.state.lock().expect("mock telephony state");
            let run = state
                .legs
                .get_mut(handle)
                .ok_or(TelephonyError::UnknownLeg(*handle))?;

            if run.ended {
                false
            } else {
                run.ended = true;
                run.task.abort();
                true
            }
        };

        if ended {
            let _ = self.sender.send(TelephonyEvent::Ended {
                leg: *handle,
                reason: EndReason::Cancelled,
            });
        }

        Ok(())
    }

    fn subscribe(&self) -> broadcast::Receiver<TelephonyEvent> {
        self.sender.subscribe()
    }
}
