use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::agent::decision::Field;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserQuestion {
    pub field: Field,
    pub prompt: String,
    pub input_type: InputType,
    pub timeout_s: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputType {
    Digits,
    Text,
    Choice(Vec<String>),
    Otp,
}

#[derive(Debug, Clone)]
pub struct AskRegistry {
    timeout_s: u32,
    asked: BTreeSet<Field>,
    answers: BTreeMap<Field, String>,
}

impl Default for AskRegistry {
    fn default() -> Self {
        Self::new(60)
    }
}

impl AskRegistry {
    pub fn new(timeout_s: u32) -> Self {
        Self {
            timeout_s,
            asked: BTreeSet::new(),
            answers: BTreeMap::new(),
        }
    }

    pub fn timeout_s(&self) -> u32 {
        self.timeout_s
    }

    pub fn asked(&self, field: &Field) -> bool {
        self.asked.contains(field)
    }

    pub fn answer(&self, field: &Field) -> Option<&str> {
        self.answers.get(field).map(String::as_str)
    }

    pub fn ask(
        &mut self,
        field: Field,
        prompt: impl Into<String>,
        input_type: InputType,
    ) -> Option<UserQuestion> {
        if self.asked.contains(&field) {
            return None;
        }

        self.asked.insert(field.clone());

        Some(UserQuestion {
            field,
            prompt: prompt.into(),
            input_type,
            timeout_s: self.timeout_s,
        })
    }

    pub fn record(&mut self, field: Field, value: impl Into<String>) -> bool {
        if matches!(field, Field::Otp) || !self.asked.contains(&field) {
            return false;
        }

        self.answers.insert(field, value.into());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_per_field() {
        let mut registry = AskRegistry::new(45);

        let question = registry
            .ask(
                Field::AccountLast4,
                "What are the last four digits of your account number?",
                InputType::Digits,
            )
            .expect("first question");

        assert_eq!(
            question,
            UserQuestion {
                field: Field::AccountLast4,
                prompt: "What are the last four digits of your account number?".into(),
                input_type: InputType::Digits,
                timeout_s: 45,
            }
        );
        assert_eq!(
            registry.ask(Field::AccountLast4, "Again?", InputType::Digits),
            None
        );
    }

    #[test]
    fn different_fields_get_their_own_question() {
        let mut registry = AskRegistry::new(30);

        assert!(registry
            .ask(Field::Pincode, "What is your pincode?", InputType::Digits)
            .is_some());
        assert!(registry
            .ask(Field::Dob, "What is your date of birth?", InputType::Digits)
            .is_some());
        assert!(registry.asked(&Field::Pincode));
        assert!(registry.asked(&Field::Dob));
    }

    #[test]
    fn records_an_answer_to_an_asked_field() {
        let mut registry = AskRegistry::new(30);
        registry.ask(
            Field::AccountLast4,
            "What are the last four digits?",
            InputType::Digits,
        );

        assert!(registry.record(Field::AccountLast4, "4821"));
        assert_eq!(registry.answer(&Field::AccountLast4), Some("4821"));
    }

    #[test]
    fn never_stores_an_otp() {
        let mut registry = AskRegistry::new(30);
        registry.ask(Field::Otp, "Enter the OTP from your phone.", InputType::Otp);

        assert!(!registry.record(Field::Otp, "482913"));
        assert_eq!(registry.answer(&Field::Otp), None);
    }

    #[test]
    fn refuses_an_answer_to_an_unasked_field() {
        let mut registry = AskRegistry::new(30);

        assert!(!registry.record(Field::Pincode, "560001"));
        assert_eq!(registry.answer(&Field::Pincode), None);
    }

    #[test]
    fn choice_questions_carry_their_options() {
        let mut registry = AskRegistry::new(30);

        let question = registry
            .ask(
                Field::Other("plan".into()),
                "Which plan do you want?",
                InputType::Choice(vec!["prepaid".into(), "postpaid".into()]),
            )
            .expect("question");

        assert_eq!(
            question.input_type,
            InputType::Choice(vec!["prepaid".into(), "postpaid".into()])
        );
        assert_eq!(question.timeout_s, 30);
    }
}
