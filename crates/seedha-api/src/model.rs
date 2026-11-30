use async_trait::async_trait;
use seedha_adapters::model::{ModelClient, ModelError};
use seedha_core::{CallBelief, Decision, Menu};

pub struct ScriptedModel;

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn decide(
        &self,
        belief: &CallBelief,
        menu: Option<&Menu>,
    ) -> Result<Decision, ModelError> {
        let menu = menu.ok_or_else(|| ModelError::Message("scripted model needs a menu".into()))?;
        let choice = menu
            .items
            .iter()
            .find(|item| matches_goal(&belief.goal.target_department, &item.label))
            .or_else(|| menu.items.first())
            .ok_or_else(|| ModelError::Message("scripted model needs a non-empty menu".into()))?;

        Ok(Decision::Press {
            digit: choice.digit,
            confidence: 0.9,
            reason: format!("scripted: {}", choice.label),
        })
    }
}

fn matches_goal(target: &str, label: &str) -> bool {
    let label = label.to_lowercase();

    target
        .to_lowercase()
        .split_whitespace()
        .filter(|word| word.len() >= 4)
        .any(|word| label.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use seedha_core::{Goal, IssueKind, MenuItem};

    fn menu(items: Vec<(char, &str)>) -> Menu {
        Menu {
            prompt: "For billing press 1. For broadband plans press 2.".into(),
            items: items
                .into_iter()
                .map(|(digit, label)| MenuItem {
                    digit,
                    label: label.into(),
                })
                .collect(),
        }
    }

    fn belief(target_department: &str) -> CallBelief {
        CallBelief::new(Goal {
            company: "Airtel".into(),
            issue: IssueKind::BroadbandOutage,
            target_department: target_department.into(),
            desired_outcome: "a line test".into(),
        })
    }

    #[tokio::test]
    async fn chooses_the_branch_that_matches_the_target_department() {
        let menu = menu(vec![('1', "billing"), ('2', "broadband plans")]);

        let decision = ScriptedModel
            .decide(&belief("broadband technical"), Some(&menu))
            .await
            .expect("a decision");

        assert_eq!(
            decision,
            Decision::Press {
                digit: '2',
                confidence: 0.9,
                reason: "scripted: broadband plans".into(),
            }
        );
    }

    #[tokio::test]
    async fn only_returns_a_digit_from_the_menu() {
        for items in [
            vec![('1', "billing"), ('2', "broadband plans")],
            vec![('3', "sales"), ('7', "account changes")],
        ] {
            let menu = menu(items);
            let decision = ScriptedModel
                .decide(&belief("broadband technical"), Some(&menu))
                .await
                .expect("a decision");

            let Decision::Press { digit, .. } = decision else {
                panic!("the scripted model only presses");
            };
            assert!(menu.digits().contains(&digit));
        }
    }
}
