use std::path::PathBuf;

use seedha_core::parse_menu;
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    id: String,
    language: String,
    transcript: String,
    options: Vec<(String, String)>,
    expected: String,
}

fn load() -> Vec<Fixture> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/menus.jsonl");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));

    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("fixture json"))
        .collect()
}

#[test]
fn every_fixture_parses_the_expected_digit() {
    let fixtures = load();
    assert_eq!(fixtures.len(), 50);

    for fixture in &fixtures {
        let menu = parse_menu(&fixture.transcript);
        let digits = menu.digits();
        let expected = fixture.expected.chars().next().expect("expected digit");

        assert!(
            digits.contains(&expected),
            "{} parsed {:?}, expected {}",
            fixture.id,
            digits,
            fixture.expected
        );

        for digit in digits {
            assert!(
                fixture
                    .options
                    .iter()
                    .any(|(option, _)| option.starts_with(digit)),
                "{} parsed digit {digit}, which is not in the options",
                fixture.id
            );
        }
    }
}

#[test]
fn the_fixture_set_is_half_english_and_half_code_mixed_hindi() {
    let fixtures = load();
    let english = fixtures
        .iter()
        .filter(|fixture| fixture.language == "en")
        .count();
    let hindi = fixtures
        .iter()
        .filter(|fixture| fixture.language == "hi")
        .count();

    assert_eq!(english, 25);
    assert_eq!(hindi, 25);
}
