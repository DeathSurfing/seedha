use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use seedha_adapters::store::{
    CallLeg, EntryPointUpdate, NewCallEvent, NewRequest, Observation, PostgresStore, Store,
    StoreError,
};
use seedha_core::{ConsentRecord, EscalationLevel, IssueKind, LegState, Outcome};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

fn store(pool: PgPool) -> PostgresStore {
    PostgresStore::from_pool(pool)
}

fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 27, hour, minute, 0)
        .single()
        .expect("valid timestamp")
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).expect("valid date")
}

fn new_request() -> NewRequest {
    NewRequest {
        user_phone: "+919812345678".into(),
        company: "Airtel".into(),
        issue_kind: IssueKind::BroadbandOutage,
        account_ref: Some("AIR-778812".into()),
        ask: "a line test and a credit note for the outage days".into(),
        consent: ConsentRecord::granted(at(10, 0), false),
    }
}

async fn add_company(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar("insert into companies (name) values ($1) returning id")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("insert company")
}

async fn add_entry(
    pool: &PgPool,
    company_id: Uuid,
    channel: &str,
    level: i16,
    expected_wait_s: i32,
) -> Uuid {
    sqlx::query_scalar(
        r#"
        insert into entry_points (company_id, issue_kind, channel, department, level, expected_wait_s)
        values ($1, 'broadband_outage', $2, $2, $3, $4)
        returning id
        "#,
    )
    .bind(company_id)
    .bind(channel)
    .bind(level)
    .bind(expected_wait_s)
    .fetch_one(pool)
    .await
    .expect("insert entry point")
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires a Postgres database"]
async fn request_round_trips(pool: PgPool) {
    let store = store(pool.clone());

    let created = store
        .create_request(new_request())
        .await
        .expect("create request");

    assert_eq!(created.user_phone, "+919812345678");
    assert_eq!(created.company, "Airtel");
    assert_eq!(created.issue_kind, IssueKind::BroadbandOutage);
    assert_eq!(created.account_ref.as_deref(), Some("AIR-778812"));
    assert_eq!(created.stage, EscalationLevel::FrontLine);
    assert_eq!(created.status, "created");

    let stored: (String, String, String, Option<String>, String, i16, String) = sqlx::query_as(
        "select user_phone, company, issue_kind, account_ref, ask, stage, status \
         from requests where id = $1",
    )
    .bind(created.id)
    .fetch_one(&pool)
    .await
    .expect("read request");

    assert_eq!(
        stored,
        (
            "+919812345678".to_string(),
            "Airtel".to_string(),
            "broadband_outage".to_string(),
            Some("AIR-778812".to_string()),
            "a line test and a credit note for the outage days".to_string(),
            1,
            "created".to_string(),
        )
    );
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires a Postgres database"]
async fn consent_round_trips(pool: PgPool) {
    let store = store(pool.clone());
    let consent = ConsentRecord::granted(at(11, 30), true);

    let created = store
        .create_request(NewRequest {
            consent: consent.clone(),
            ..new_request()
        })
        .await
        .expect("create request");

    assert_eq!(created.consent, consent);

    let loaded = store
        .get_request(created.id)
        .await
        .expect("get request")
        .expect("the request exists");
    assert_eq!(loaded.consent, consent);

    let stored: (bool, bool, Option<DateTime<Utc>>) = sqlx::query_as(
        "select consent_granted, consent_recording, consent_at from requests where id = $1",
    )
    .bind(created.id)
    .fetch_one(&pool)
    .await
    .expect("read consent");

    assert_eq!(stored, (true, true, Some(at(11, 30))));
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires a Postgres database"]
async fn observations_override_the_expected_wait(pool: PgPool) {
    let store = store(pool.clone());
    let company_id = add_company(&pool, "Test Telecom").await;
    let observed_slow = add_entry(&pool, company_id, "observed-slow", 1, 60).await;
    add_entry(&pool, company_id, "prior-fast", 1, 300).await;

    for (wait_s, observed_at, reached_human) in [
        (480, at(10, 0), true),
        (500, at(10, 5), true),
        (520, at(10, 10), true),
        (1, at(10, 15), false),
        (
            1,
            Utc.with_ymd_and_hms(2026, 10, 1, 10, 0, 0)
                .single()
                .unwrap(),
            true,
        ),
    ] {
        store
            .record_observation(&Observation {
                entry_point_id: observed_slow,
                observed_at,
                wait_s,
                reached_human,
                right_department: true,
                resolved: false,
            })
            .await
            .expect("record observation");
    }

    let plan = store
        .plan(
            "Test Telecom",
            IssueKind::BroadbandOutage,
            EscalationLevel::FrontLine,
            10,
        )
        .await
        .expect("plan");

    let channels: Vec<&str> = plan.iter().map(|entry| entry.channel.as_str()).collect();
    assert_eq!(channels, vec!["prior-fast", "observed-slow"]);
    assert_eq!(plan[0].expected_wait_s, 300);
    assert_eq!(plan[1].expected_wait_s, 500);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires a Postgres database"]
async fn create_leg_is_idempotent(pool: PgPool) {
    let store = store(pool.clone());
    let company_id = add_company(&pool, "Test Telecom").await;
    let entry_id = add_entry(&pool, company_id, "bb-tech", 1, 420).await;
    let request = store
        .create_request(new_request())
        .await
        .expect("create request");

    let leg = CallLeg {
        id: Uuid::new_v4(),
        request_id: request.id,
        entry_point_id: entry_id,
        state: LegState::Dialing,
        started_at: at(10, 0),
        human_at: None,
        ended_at: None,
        end_reason: None,
    };

    store.create_leg(&leg).await.expect("create leg");
    store.create_leg(&leg).await.expect("create leg again");

    let count: i64 = sqlx::query_scalar("select count(*) from call_legs where id = $1")
        .bind(leg.id)
        .fetch_one(&pool)
        .await
        .expect("count legs");
    assert_eq!(count, 1);

    let ended = CallLeg {
        state: LegState::Ended,
        ..leg.clone()
    };
    store.create_leg(&ended).await.expect("create ended leg");
    let state: String = sqlx::query_scalar("select state from call_legs where id = $1")
        .bind(leg.id)
        .fetch_one(&pool)
        .await
        .expect("read leg state");
    assert_eq!(state, "dialing");

    let holding = CallLeg {
        state: LegState::Holding,
        human_at: Some(at(10, 4)),
        ..leg
    };
    store.update_leg(&holding).await.expect("update leg");

    let stored: (String, Option<DateTime<Utc>>, Option<String>) =
        sqlx::query_as("select state, human_at, end_reason from call_legs where id = $1")
            .bind(holding.id)
            .fetch_one(&pool)
            .await
            .expect("read updated leg");
    assert_eq!(stored, ("holding".to_string(), Some(at(10, 4)), None));
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires a Postgres database"]
async fn event_and_outcome_persist(pool: PgPool) {
    let store = store(pool.clone());
    let company_id = add_company(&pool, "Test Telecom").await;
    let entry_id = add_entry(&pool, company_id, "bb-tech", 1, 420).await;
    let request = store
        .create_request(new_request())
        .await
        .expect("create request");

    let leg = CallLeg {
        id: Uuid::new_v4(),
        request_id: request.id,
        entry_point_id: entry_id,
        state: LegState::Listening,
        started_at: at(10, 0),
        human_at: None,
        ended_at: None,
        end_reason: None,
    };
    store.create_leg(&leg).await.expect("create leg");

    store
        .append_event(&NewCallEvent {
            leg_id: leg.id,
            at: at(10, 1),
            kind: "prompt".into(),
            payload: json!({"prompt": "press 1 for broadband", "digits": ["1", "2"]}),
        })
        .await
        .expect("append event");

    let event: (String, DateTime<Utc>, serde_json::Value) =
        sqlx::query_as("select kind, at, payload from call_events where leg_id = $1")
            .bind(leg.id)
            .fetch_one(&pool)
            .await
            .expect("read event");
    assert_eq!(
        event,
        (
            "prompt".to_string(),
            at(10, 1),
            json!({"prompt": "press 1 for broadband", "digits": ["1", "2"]}),
        )
    );

    store
        .save_outcome(
            request.id,
            &Outcome {
                complaint_id: Some("AIRTEL-4821".into()),
                promised_at: Some(date(5)),
                resolution: Some("credit note".into()),
                follow_up_at: Some(date(7)),
            },
        )
        .await
        .expect("save outcome");

    store
        .save_outcome(
            request.id,
            &Outcome {
                complaint_id: Some("AIRTEL-9999".into()),
                promised_at: Some(date(6)),
                resolution: None,
                follow_up_at: None,
            },
        )
        .await
        .expect("update outcome");

    let count: i64 = sqlx::query_scalar("select count(*) from outcomes where request_id = $1")
        .bind(request.id)
        .fetch_one(&pool)
        .await
        .expect("count outcomes");
    assert_eq!(count, 1);

    let outcome: StoredOutcome = sqlx::query_as(
        "select complaint_id, promised_at, resolution, follow_up_at \
             from outcomes where request_id = $1",
    )
    .bind(request.id)
    .fetch_one(&pool)
    .await
    .expect("read outcome");
    assert_eq!(
        outcome,
        ("AIRTEL-9999".to_string(), Some(at_midnight(6)), None, None,)
    );
}

fn at_midnight(day: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, 0, 0, 0)
        .single()
        .expect("valid midnight")
}

type StoredOutcome = (
    String,
    Option<DateTime<Utc>>,
    Option<String>,
    Option<DateTime<Utc>>,
);

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires a Postgres database"]
async fn api_read_methods_round_trip(pool: PgPool) {
    let store = store(pool.clone());
    let created = store
        .create_request(new_request())
        .await
        .expect("create request");

    store
        .set_request_status(created.id, "running")
        .await
        .expect("set status");

    let loaded = store
        .get_request(created.id)
        .await
        .expect("get request")
        .expect("the request exists");
    assert_eq!(loaded.id, created.id);
    assert_eq!(loaded.status, "running");
    assert_eq!(
        store
            .get_request(Uuid::new_v4())
            .await
            .expect("get missing request"),
        None
    );

    let plan = store
        .plan(
            "Airtel",
            IssueKind::BroadbandOutage,
            EscalationLevel::FrontLine,
            10,
        )
        .await
        .expect("plan");
    let entry = plan.first().expect("a front line entry").clone();

    let leg = CallLeg {
        id: Uuid::new_v4(),
        request_id: created.id,
        entry_point_id: entry.id,
        state: LegState::Listening,
        started_at: at(10, 0),
        human_at: Some(at(10, 6)),
        ended_at: None,
        end_reason: None,
    };
    store.create_leg(&leg).await.expect("create leg");

    let legs = store.list_legs(created.id).await.expect("list legs");
    assert_eq!(legs, vec![leg]);

    store
        .save_outcome(
            created.id,
            &Outcome {
                complaint_id: Some("AIRTEL-4821".into()),
                promised_at: Some(date(5)),
                resolution: Some("credit note".into()),
                follow_up_at: Some(date(7)),
            },
        )
        .await
        .expect("save outcome");

    let outcome = store
        .get_outcome(created.id)
        .await
        .expect("get outcome")
        .expect("the outcome exists");
    assert_eq!(outcome.complaint_id.as_deref(), Some("AIRTEL-4821"));
    assert_eq!(outcome.promised_at, Some(date(5)));
    assert_eq!(outcome.follow_up_at, Some(date(7)));
    assert_eq!(
        store
            .get_outcome(Uuid::new_v4())
            .await
            .expect("get missing outcome"),
        None
    );

    assert_eq!(
        store
            .list_entry_points(Some("Airtel"))
            .await
            .expect("list airtel")
            .len(),
        5
    );
    assert!(store
        .list_entry_points(Some("Unknown"))
        .await
        .expect("list unknown")
        .is_empty());

    let update = EntryPointUpdate {
        department: "broadband escalations".into(),
        expected_wait_s: 15,
        active: true,
        ask_template: "a written resolution date".into(),
    };
    let updated = store
        .update_entry_point(entry.id, &update)
        .await
        .expect("update entry point");
    assert_eq!(updated.id, entry.id);
    assert_eq!(updated.department, "broadband escalations");
    assert_eq!(updated.expected_wait_s, 15);
    assert_eq!(updated.ask_template, "a written resolution date");

    let listed = store
        .list_entry_points(Some("Airtel"))
        .await
        .expect("list airtel again");
    assert_eq!(listed[0].id, entry.id);
    assert_eq!(listed[0].expected_wait_s, 15);

    let missing = store
        .update_entry_point(Uuid::new_v4(), &update)
        .await
        .expect_err("unknown entry point");
    assert!(matches!(missing, StoreError::NotFound(_)));

    let missing = store
        .set_request_status(Uuid::new_v4(), "ended")
        .await
        .expect_err("unknown request");
    assert!(matches!(missing, StoreError::NotFound(_)));
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires a Postgres database"]
async fn seed_graph_returns_five_airtel_entries(pool: PgPool) {
    let store = store(pool);

    let plan = store
        .plan(
            "Airtel",
            IssueKind::BroadbandOutage,
            EscalationLevel::Appellate,
            10,
        )
        .await
        .expect("plan");

    let channels: Vec<&str> = plan.iter().map(|entry| entry.channel.as_str()).collect();
    assert_eq!(
        channels,
        vec![
            "airtel:appellate-bb",
            "airtel:retention",
            "airtel:nodal-bb",
            "airtel:bb-tech",
            "airtel:care",
        ]
    );
    assert_eq!(plan[0].expected_wait_s, 120);
    assert_eq!(plan[4].expected_wait_s, 900);
    assert_eq!(plan[4].department, "general care");
}
