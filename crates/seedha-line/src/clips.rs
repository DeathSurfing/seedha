use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::Deserialize;

const CLIPS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/audio/clips.json"
));

#[derive(Debug, Clone, Deserialize)]
pub struct Clip {
    pub id: String,
    pub file: String,
    pub text: String,
    pub ms: u64,
}

#[derive(Debug, Deserialize)]
struct ClipBook {
    clips: Vec<Clip>,
}

#[derive(Debug, Clone)]
pub struct Clips {
    by_id: BTreeMap<String, Clip>,
    dir: PathBuf,
}

impl Clips {
    pub fn load() -> Self {
        let book: ClipBook = serde_json::from_str(CLIPS_JSON).expect("clips.json parses");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio");
        Self {
            by_id: book
                .clips
                .into_iter()
                .map(|clip| (clip.id.clone(), clip))
                .collect(),
            dir,
        }
    }

    pub fn get(&self, id: &str) -> &Clip {
        self.by_id
            .get(id)
            .unwrap_or_else(|| panic!("clips.json has no clip '{id}'"))
    }

    pub fn bytes(&self, id: &str) -> Result<Vec<u8>, String> {
        let clip = self.get(id);
        std::fs::read(self.dir.join(&clip.file))
            .map_err(|error| format!("cannot read clip {}: {error}", clip.file))
    }

    pub fn audio_url(&self, id: &str) -> String {
        format!("/audio/{}", self.get(id).file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixed_clip_exists_and_is_readable() {
        let clips = Clips::load();
        for id in [
            "agent-disclosure",
            "ivr-root",
            "ivr-technical",
            "ivr-retention",
            "ivr-sales",
            "ivr-billing",
            "ivr-complaint",
            "hold",
            "barge-priya",
            "barge-caller",
        ] {
            let bytes = clips.bytes(id).expect("clip bytes");
            assert!(bytes.len() > 1_000, "{id} is too small");
            assert_eq!(&bytes[0..4], b"RIFF");
        }
    }

    #[test]
    fn the_hold_file_is_the_expected_clip() {
        let clips = Clips::load();
        assert_eq!(clips.get("hold").file, "hold.wav");
        assert!(clips.get("hold").ms > 10_000);
    }
}
