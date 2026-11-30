use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DISCLOSURE: &str = "This call is assisted by Seedha. The assistant is not a human.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentRecord {
    Granted { at: DateTime<Utc>, recording: bool },
    Declined { at: DateTime<Utc> },
}

impl ConsentRecord {
    pub fn granted(at: DateTime<Utc>, recording: bool) -> Self {
        Self::Granted { at, recording }
    }

    pub fn declined(at: DateTime<Utc>) -> Self {
        Self::Declined { at }
    }

    pub fn at(&self) -> DateTime<Utc> {
        match self {
            Self::Granted { at, .. } | Self::Declined { at } => *at,
        }
    }

    pub fn recording_allowed(&self) -> bool {
        matches!(
            self,
            Self::Granted {
                recording: true,
                ..
            }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ConsentError {
    #[error("no consent record")]
    Missing,
    #[error("the user declined consent")]
    Declined,
}

pub fn gate(consent: Option<&ConsentRecord>) -> Result<(), ConsentError> {
    match consent {
        Some(ConsentRecord::Granted { .. }) => Ok(()),
        Some(ConsentRecord::Declined { .. }) => Err(ConsentError::Declined),
        None => Err(ConsentError::Missing),
    }
}

pub fn may_record(consent: Option<&ConsentRecord>) -> bool {
    matches!(
        consent,
        Some(ConsentRecord::Granted {
            recording: true,
            ..
        })
    )
}

pub fn disclosure() -> &'static str {
    DISCLOSURE
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 27, 18, 0, 0)
            .single()
            .expect("fixed timestamp")
    }

    #[test]
    fn no_record_refuses_to_dial() {
        assert_eq!(gate(None), Err(ConsentError::Missing));
    }

    #[test]
    fn a_declined_record_refuses_to_dial() {
        let consent = ConsentRecord::declined(at());

        assert_eq!(gate(Some(&consent)), Err(ConsentError::Declined));
    }

    #[test]
    fn a_granted_record_allows_dialing() {
        let consent = ConsentRecord::granted(at(), false);

        assert_eq!(gate(Some(&consent)), Ok(()));
    }

    #[test]
    fn recording_requires_its_own_consent() {
        assert!(!may_record(None));
        assert!(!may_record(Some(&ConsentRecord::declined(at()))));
        assert!(!may_record(Some(&ConsentRecord::granted(at(), false))));
        assert!(may_record(Some(&ConsentRecord::granted(at(), true))));
    }

    #[test]
    fn the_disclosure_says_the_assistant_is_not_a_human() {
        assert_eq!(
            disclosure(),
            "This call is assisted by Seedha. The assistant is not a human."
        );
    }

    #[test]
    fn a_consent_record_round_trips_through_json() {
        let consent = ConsentRecord::granted(at(), true);

        let json = serde_json::to_string(&consent).expect("serialize");
        let decoded: ConsentRecord = serde_json::from_str(&json).expect("deserialize");

        assert_eq!(decoded, consent);
        assert!(decoded.recording_allowed());
        assert_eq!(decoded.at(), at());
    }
}
