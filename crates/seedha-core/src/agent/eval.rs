use crate::agent::decision::Decision;
use crate::agent::guard::guard_decision;
use crate::menu::Menu;

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionCase {
    pub expected: char,
    pub decision: Decision,
    pub menu: Menu,
    pub fast_path: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvalReport {
    pub total: usize,
    pub correct: usize,
    pub accuracy: f32,
    pub guard_rejections: usize,
    pub fast_path: usize,
    pub fast_path_rate: f32,
}

pub fn evaluate(cases: &[DecisionCase]) -> EvalReport {
    let total = cases.len();
    let mut correct = 0;
    let mut guard_rejections = 0;
    let mut fast_path = 0;

    for case in cases {
        let guarded = guard_decision(Some(&case.menu), case.decision.clone(), false);

        if matches!(guarded, Decision::Press { digit, .. } if digit == case.expected) {
            correct += 1;
        }

        if matches!(case.decision, Decision::Press { .. })
            && !matches!(guarded, Decision::Press { .. })
        {
            guard_rejections += 1;
        }

        if case.fast_path {
            fast_path += 1;
        }
    }

    EvalReport {
        total,
        correct,
        accuracy: ratio(correct, total),
        guard_rejections,
        fast_path,
        fast_path_rate: ratio(fast_path, total),
    }
}

fn ratio(part: usize, total: usize) -> f32 {
    if total == 0 {
        0.0
    } else {
        part as f32 / total as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::parse;

    fn case(expected: char, digit: char, confidence: f32, fast_path: bool) -> DecisionCase {
        DecisionCase {
            expected,
            decision: Decision::Press {
                digit,
                confidence,
                reason: "test".into(),
            },
            menu: parse("Press 1 for billing. Press 2 for technical support."),
            fast_path,
        }
    }

    #[test]
    fn reports_accuracy_guard_rejections_and_fast_path_rate() {
        let cases = vec![
            case('2', '2', 0.9, true),
            case('3', '3', 0.9, false),
            case('1', '1', 0.4, false),
            case('1', '0', 0.9, false),
        ];

        let report = evaluate(&cases);

        assert_eq!(report.total, 4);
        assert_eq!(report.correct, 1);
        assert_eq!(report.accuracy, 0.25);
        assert_eq!(report.guard_rejections, 3);
        assert_eq!(report.fast_path, 1);
        assert_eq!(report.fast_path_rate, 0.25);
    }

    #[test]
    fn a_wrong_but_allowed_press_is_not_a_guard_rejection() {
        let cases = vec![case('1', '2', 0.9, false)];

        let report = evaluate(&cases);

        assert_eq!(report.correct, 0);
        assert_eq!(report.guard_rejections, 0);
        assert_eq!(report.accuracy, 0.0);
    }

    #[derive(serde::Deserialize)]
    struct Fixture {
        goal: String,
        transcript: String,
        expected: String,
    }

    #[test]
    fn the_fast_path_never_fires_on_the_wrong_fixture_digit() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/menus.jsonl");
        let text = std::fs::read_to_string(&path).expect("fixture file");
        let fixtures: Vec<Fixture> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("fixture json"))
            .collect();
        let seen = std::collections::BTreeSet::new();
        let mut fired = 0;
        let mut wrong = 0;

        for fixture in &fixtures {
            let menu = crate::menu::parse(&fixture.transcript);
            if let Some(decision) = crate::agent::fast_path::fast_path(&fixture.goal, &menu, &seen)
            {
                fired += 1;
                let expected = fixture.expected.chars().next().expect("expected digit");
                if !matches!(
                    guard_decision(Some(&menu), decision, false),
                    Decision::Press { digit, .. } if digit == expected
                ) {
                    wrong += 1;
                }
            }
        }

        println!(
            "fast path fired on {fired}/{} fixtures, wrong {wrong}",
            fixtures.len()
        );
        assert_eq!(wrong, 0);
        assert!(
            fired >= 20,
            "fast path fired only {fired} times, below the 40% target"
        );
    }

    #[test]
    fn an_empty_slice_reports_zeroes() {
        let report = evaluate(&[]);

        assert_eq!(
            report,
            EvalReport {
                total: 0,
                correct: 0,
                accuracy: 0.0,
                guard_rejections: 0,
                fast_path: 0,
                fast_path_rate: 0.0,
            }
        );
    }
}
