//! Per-run evidence: the detector timeline, every state transition, and the
//! closed-schema line log.

use std::{
    fs,
    path::{Path, PathBuf},
};

use seedha_core::conversation::StateRecord;
use seedha_line_protocol::{LineState, Speaker, TurnContext};
use serde::Serialize;

use crate::{
    detector::{Frame, MusicWindow},
    events::UiEvent,
};

#[derive(Debug, Clone, Serialize)]
pub struct SpeechRecord {
    pub speaker: String,
    pub far_end: bool,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub interrupted_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferRecord {
    pub at_ms: u64,
    pub from: String,
    pub to: String,
    pub department: String,
    pub wait_s: u32,
    pub hold_start_ms: u64,
    pub hold_end_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HoldRecord {
    pub declared_s: u32,
    pub source_start_ms: u64,
    pub source_end_ms: u64,
    pub confirmed_at_ms: u64,
    pub since_ms: u64,
    pub hold_state_ms: u64,
    pub first_music_ms: Option<u64>,
    pub last_music_ms: Option<u64>,
    pub music_windows: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TurnRecord {
    pub role: String,
    pub at_ms: u64,
    pub reason: String,
    pub context: TurnContext,
}

#[derive(Debug, Clone, Serialize)]
pub struct InterruptRecord {
    pub at_ms: u64,
    pub reason: String,
    pub remaining_ms: u64,
    pub speaker: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EndRecord {
    pub at_ms: u64,
    pub reason: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectorRecord {
    pub enabled: bool,
    pub bypassed: bool,
    pub bypass_reason: Option<String>,
    pub url: String,
    pub model: String,
    pub license: String,
    pub size_mb: f64,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LineLog {
    Audio {
        at_ms: u64,
        role: String,
        ms: u64,
        bytes: usize,
    },
    Transcript {
        at_ms: u64,
        speaker: Speaker,
        text: String,
    },
    Dtmf {
        at_ms: u64,
        digit: String,
        menu: String,
    },
    State {
        at_ms: u64,
        since_ms: u64,
        state: LineState,
        detail: String,
    },
    Connect {
        at_ms: u64,
        role: String,
        department: String,
    },
    Turn {
        at_ms: u64,
        role: String,
        context: TurnContext,
    },
    Interrupt {
        at_ms: u64,
        reason: String,
        remaining_ms: u64,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    pub run: String,
    pub call_id: String,
    pub started_ms: u64,
    pub detector: DetectorRecord,
    pub frames: Vec<Frame>,
    pub windows: Vec<MusicWindow>,
    pub states: Vec<StateRecord>,
    pub speech: Vec<SpeechRecord>,
    pub transfers: Vec<TransferRecord>,
    pub holds: Vec<HoldRecord>,
    pub turns: Vec<TurnRecord>,
    pub interrupts: Vec<InterruptRecord>,
    pub line_log: Vec<LineLog>,
    pub ui_events: Vec<UiEvent>,
    pub end: Option<EndRecord>,
}

#[derive(Debug, Clone)]
pub struct EvidenceRecorder {
    evidence: Evidence,
}

impl EvidenceRecorder {
    pub fn new(
        run: impl Into<String>,
        call_id: impl Into<String>,
        detector: DetectorRecord,
    ) -> Self {
        Self {
            evidence: Evidence {
                run: run.into(),
                call_id: call_id.into(),
                started_ms: 0,
                detector,
                frames: Vec::new(),
                windows: Vec::new(),
                states: Vec::new(),
                speech: Vec::new(),
                transfers: Vec::new(),
                holds: Vec::new(),
                turns: Vec::new(),
                interrupts: Vec::new(),
                line_log: Vec::new(),
                ui_events: Vec::new(),
                end: None,
            },
        }
    }

    pub fn set_started(&mut self, started_ms: u64) {
        self.evidence.started_ms = started_ms;
    }

    pub fn frame(&mut self, frame: Frame) {
        self.evidence.frames.push(frame);
    }

    pub fn window(&mut self, window: MusicWindow) {
        self.evidence.windows.push(window);
    }

    pub fn state(&mut self, state: StateRecord) {
        self.evidence.states.push(state);
    }

    pub fn speech(&mut self, speech: SpeechRecord) {
        self.evidence.speech.push(speech);
    }

    pub fn transfer(&mut self, transfer: TransferRecord) {
        self.evidence.transfers.push(transfer);
    }

    pub fn hold(&mut self, hold: HoldRecord) {
        self.evidence.holds.push(hold);
    }

    pub fn turn(&mut self, turn: TurnRecord) {
        self.evidence.turns.push(turn);
    }

    pub fn interrupt(&mut self, interrupt: InterruptRecord) {
        self.evidence.interrupts.push(interrupt);
    }

    pub fn line(&mut self, record: LineLog) {
        self.evidence.line_log.push(record);
    }

    pub fn ui(&mut self, event: UiEvent) {
        self.evidence.ui_events.push(event);
    }

    pub fn end(&mut self, end: EndRecord) {
        self.evidence.end = Some(end);
    }

    pub fn evidence(&self) -> &Evidence {
        &self.evidence
    }

    pub fn write(&self, dir: &Path) -> Result<PathBuf, String> {
        fs::create_dir_all(dir)
            .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
        let timeline = dir.join(format!("{}.timeline.json", self.evidence.call_id));
        let json = serde_json::to_string_pretty(&self.evidence)
            .map_err(|error| format!("cannot serialize evidence: {error}"))?;
        fs::write(&timeline, json).map_err(|error| format!("cannot write evidence: {error}"))?;

        let log_path = dir.join(format!("{}.line.jsonl", self.evidence.call_id));
        let mut log = String::new();
        for record in &self.evidence.line_log {
            log.push_str(
                &serde_json::to_string(record)
                    .map_err(|error| format!("cannot serialize line log: {error}"))?,
            );
            log.push('\n');
        }
        fs::write(&log_path, log).map_err(|error| format!("cannot write line log: {error}"))?;

        let ui_path = dir.join(format!("{}.ui.json", self.evidence.call_id));
        let ui = serde_json::to_string_pretty(&self.evidence.ui_events)
            .map_err(|error| format!("cannot serialize ui events: {error}"))?;
        fs::write(&ui_path, ui).map_err(|error| format!("cannot write ui events: {error}"))?;

        Ok(timeline)
    }
}
