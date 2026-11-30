use seedha_adapters::telephony::trace::Trace;
use seedha_worker::replay::replay;

const TRACE: &str = include_str!("../../../tests/traces/airtel-broadband-01.jsonl");

#[tokio::test]
async fn the_fixture_reports_two_humans_and_the_first_at_ninety_seconds() {
    let trace = Trace::parse("airtel-broadband-01", TRACE).expect("valid trace");

    let report = replay(trace, 1_000.0).await;

    assert_eq!(report.trace, "airtel-broadband-01");
    assert_eq!(report.legs, 3);
    assert_eq!(report.reached_human, 2);
    assert_eq!(report.first_human_s, Some(90));
    assert_eq!(
        report.first_human_department.as_deref(),
        Some("broadband technical")
    );
    assert_eq!(report.transfers, 1);
    assert_eq!(report.wrong_department, 0);
    assert_eq!(report.false_transfers, 0);
}

#[tokio::test]
async fn the_report_prints_the_hand_counted_trace_numbers() {
    let trace = Trace::parse("airtel-broadband-01", TRACE).expect("valid trace");

    let report = replay(trace, 1_000.0).await;

    assert_eq!(
        report.format(),
        "trace: airtel-broadband-01\n\
         legs: 3\n\
         reached human: 2/3\n\
         first human: 90s (broadband technical)\n\
         transfers: 1\n\
         wrong department: 0\n\
         false transfers: 0"
    );
}
