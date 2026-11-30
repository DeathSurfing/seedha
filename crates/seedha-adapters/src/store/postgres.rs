use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use seedha_core::{ConsentRecord, EntryPoint, EscalationLevel, IssueKind, LegState, Outcome};
use sqlx::migrate::Migrator;
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    CallLeg, EntryPointUpdate, NewCallEvent, NewRequest, Observation, Request, Store, StoreError,
};

static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

#[derive(Clone)]
pub struct PostgresStore {
    pool: PgPool,
}

impl PostgresStore {
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        let pool = PgPool::connect(url).await?;
        Ok(Self { pool })
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn migrate(&self) -> Result<u64, StoreError> {
        let before = applied_migrations(&self.pool).await?;
        MIGRATOR
            .run(&self.pool)
            .await
            .map_err(|err| StoreError::Message(err.to_string()))?;
        let after = applied_migrations(&self.pool).await?;
        u64::try_from(after - before).map_err(|err| StoreError::Message(err.to_string()))
    }
}

async fn applied_migrations(pool: &PgPool) -> Result<i64, StoreError> {
    let table: Option<String> = sqlx::query_scalar("select to_regclass('_sqlx_migrations')::text")
        .fetch_one(pool)
        .await?;

    if table.is_none() {
        return Ok(0);
    }

    let count: i64 = sqlx::query_scalar("select count(*) from _sqlx_migrations where success")
        .fetch_one(pool)
        .await?;
    Ok(count)
}

impl From<sqlx::Error> for StoreError {
    fn from(err: sqlx::Error) -> Self {
        Self::Message(err.to_string())
    }
}

#[async_trait]
impl Store for PostgresStore {
    async fn create_request(&self, req: NewRequest) -> Result<Request, StoreError> {
        let (consent_granted, consent_recording, consent_at) = consent_parts(&req.consent);

        let row = sqlx::query_as::<_, RequestRow>(
            r#"
            insert into requests
              (user_phone, company, issue_kind, account_ref, ask,
               consent_granted, consent_recording, consent_at)
            values ($1, $2, $3, $4, $5, $6, $7, $8)
            returning id, user_phone, company, issue_kind, account_ref, ask, stage, status,
                      consent_granted, consent_recording, consent_at, created_at
            "#,
        )
        .bind(&req.user_phone)
        .bind(&req.company)
        .bind(req.issue_kind.as_str())
        .bind(&req.account_ref)
        .bind(&req.ask)
        .bind(consent_granted)
        .bind(consent_recording)
        .bind(consent_at)
        .fetch_one(&self.pool)
        .await?;

        row.try_into()
    }

    async fn plan(
        &self,
        company: &str,
        issue: IssueKind,
        stage: EscalationLevel,
        hour_ist: u8,
    ) -> Result<Vec<EntryPoint>, StoreError> {
        let rows = sqlx::query_as::<_, EntryPointRow>(
            r#"
            select e.id,
                   c.name as company,
                   e.issue_kind,
                   e.channel,
                   e.department,
                   e.level,
                   round(coalesce(
                     (select percentile_cont(0.5) within group (order by o.wait_s)
                      from observations o
                      where o.entry_point_id = e.id
                        and o.observed_at > now() - interval '30 days'
                        and o.reached_human),
                     e.expected_wait_s
                   ))::bigint as p50_wait,
                   e.opens_at,
                   e.closes_at,
                   e.ask_template,
                   e.active
            from entry_points e
            join companies c on c.id = e.company_id
            where c.name = $1
              and e.issue_kind = $2
              and e.level <= $3
              and e.active
              and $4 between e.opens_at and e.closes_at
            order by p50_wait asc
            limit 5
            "#,
        )
        .bind(company)
        .bind(issue.as_str())
        .bind(i16::from(stage.as_u8()))
        .bind(i16::from(hour_ist))
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(EntryPoint::try_from).collect()
    }

    async fn create_leg(&self, leg: &CallLeg) -> Result<(), StoreError> {
        sqlx::query(
            r#"
            insert into call_legs
              (id, request_id, entry_point_id, state, started_at, human_at, ended_at, end_reason)
            values ($1, $2, $3, $4, $5, $6, $7, $8)
            on conflict (id) do nothing
            "#,
        )
        .bind(leg.id)
        .bind(leg.request_id)
        .bind(leg.entry_point_id)
        .bind(leg_state_text(leg.state))
        .bind(leg.started_at)
        .bind(leg.human_at)
        .bind(leg.ended_at)
        .bind(&leg.end_reason)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn update_leg(&self, leg: &CallLeg) -> Result<(), StoreError> {
        let result = sqlx::query(
            r#"
            update call_legs
            set state = $2,
                human_at = $3,
                ended_at = $4,
                end_reason = $5
            where id = $1
            "#,
        )
        .bind(leg.id)
        .bind(leg_state_text(leg.state))
        .bind(leg.human_at)
        .bind(leg.ended_at)
        .bind(&leg.end_reason)
        .execute(&self.pool)
        .await?;

        if result.rows_affected() == 0 {
            return Err(StoreError::Message(format!(
                "call leg {} does not exist",
                leg.id
            )));
        }

        Ok(())
    }

    async fn append_event(&self, event: &NewCallEvent) -> Result<(), StoreError> {
        sqlx::query("insert into call_events (leg_id, at, kind, payload) values ($1, $2, $3, $4)")
            .bind(event.leg_id)
            .bind(event.at)
            .bind(&event.kind)
            .bind(&event.payload)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    async fn save_outcome(&self, request_id: Uuid, outcome: &Outcome) -> Result<(), StoreError> {
        sqlx::query(
            r#"
            insert into outcomes (request_id, complaint_id, promised_at, resolution, follow_up_at)
            values ($1, $2, $3, $4, $5)
            on conflict (request_id) do update
            set complaint_id = excluded.complaint_id,
                promised_at = excluded.promised_at,
                resolution = excluded.resolution,
                follow_up_at = excluded.follow_up_at
            "#,
        )
        .bind(request_id)
        .bind(&outcome.complaint_id)
        .bind(outcome.promised_at.and_then(midnight))
        .bind(&outcome.resolution)
        .bind(outcome.follow_up_at.and_then(midnight))
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn record_observation(&self, obs: &Observation) -> Result<(), StoreError> {
        let wait_s = i32::try_from(obs.wait_s)
            .map_err(|err| StoreError::Message(format!("invalid wait: {err}")))?;

        sqlx::query(
            r#"
            insert into observations
              (entry_point_id, observed_at, wait_s, reached_human, right_department, resolved)
            values ($1, $2, $3, $4, $5, $6)
            "#,
        )
        .bind(obs.entry_point_id)
        .bind(obs.observed_at)
        .bind(wait_s)
        .bind(obs.reached_human)
        .bind(obs.right_department)
        .bind(obs.resolved)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn get_request(&self, id: Uuid) -> Result<Option<Request>, StoreError> {
        let row = sqlx::query_as::<_, RequestRow>(
            r#"
            select id, user_phone, company, issue_kind, account_ref, ask, stage, status,
                   consent_granted, consent_recording, consent_at, created_at
            from requests
            where id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(Request::try_from).transpose()
    }

    async fn list_legs(&self, request_id: Uuid) -> Result<Vec<CallLeg>, StoreError> {
        let rows = sqlx::query_as::<_, LegRow>(
            r#"
            select id, request_id, entry_point_id, state, started_at, human_at, ended_at, end_reason
            from call_legs
            where request_id = $1
            order by started_at asc, id asc
            "#,
        )
        .bind(request_id)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(CallLeg::try_from).collect()
    }

    async fn get_outcome(&self, request_id: Uuid) -> Result<Option<Outcome>, StoreError> {
        let row = sqlx::query_as::<_, OutcomeRow>(
            r#"
            select complaint_id, promised_at, resolution, follow_up_at
            from outcomes
            where request_id = $1
            "#,
        )
        .bind(request_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(Outcome::from))
    }

    async fn list_entry_points(
        &self,
        company: Option<&str>,
    ) -> Result<Vec<EntryPoint>, StoreError> {
        let rows = sqlx::query_as::<_, EntryPointRow>(
            r#"
            select e.id,
                   c.name as company,
                   e.issue_kind,
                   e.channel,
                   e.department,
                   e.level,
                   e.expected_wait_s::bigint as p50_wait,
                   e.opens_at,
                   e.closes_at,
                   e.ask_template,
                   e.active
            from entry_points e
            join companies c on c.id = e.company_id
            where $1::text is null or c.name = $1
            order by c.name asc, e.expected_wait_s asc, e.channel asc
            "#,
        )
        .bind(company)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(EntryPoint::try_from).collect()
    }

    async fn update_entry_point(
        &self,
        id: Uuid,
        update: &EntryPointUpdate,
    ) -> Result<EntryPoint, StoreError> {
        let expected_wait_s = i32::try_from(update.expected_wait_s)
            .map_err(|err| StoreError::Message(format!("invalid wait: {err}")))?;

        let row = sqlx::query_as::<_, EntryPointRow>(
            r#"
            update entry_points e
            set department = $2,
                expected_wait_s = $3,
                active = $4,
                ask_template = $5,
                updated_at = now()
            from companies c
            where e.id = $1 and c.id = e.company_id
            returning e.id,
                      c.name as company,
                      e.issue_kind,
                      e.channel,
                      e.department,
                      e.level,
                      e.expected_wait_s::bigint as p50_wait,
                      e.opens_at,
                      e.closes_at,
                      e.ask_template,
                      e.active
            "#,
        )
        .bind(id)
        .bind(&update.department)
        .bind(expected_wait_s)
        .bind(update.active)
        .bind(&update.ask_template)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| StoreError::NotFound(format!("entry point {id}")))?;

        EntryPoint::try_from(row)
    }

    async fn set_request_status(&self, id: Uuid, status: &str) -> Result<(), StoreError> {
        let result = sqlx::query("update requests set status = $2 where id = $1")
            .bind(id)
            .bind(status)
            .execute(&self.pool)
            .await?;

        if result.rows_affected() == 0 {
            return Err(StoreError::NotFound(format!("request {id}")));
        }

        Ok(())
    }
}

fn midnight(date: NaiveDate) -> Option<DateTime<Utc>> {
    date.and_hms_opt(0, 0, 0).map(|naive| naive.and_utc())
}

fn consent_parts(consent: &ConsentRecord) -> (bool, bool, DateTime<Utc>) {
    match consent {
        ConsentRecord::Granted { at, recording } => (true, *recording, *at),
        ConsentRecord::Declined { at } => (false, false, *at),
    }
}

fn consent_from_row(
    granted: bool,
    recording: bool,
    at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
) -> ConsentRecord {
    let at = at.unwrap_or(created_at);

    if granted {
        ConsentRecord::granted(at, recording)
    } else {
        ConsentRecord::declined(at)
    }
}

fn escalation_from_i16(value: i16) -> Result<EscalationLevel, StoreError> {
    match value {
        1 => Ok(EscalationLevel::FrontLine),
        2 => Ok(EscalationLevel::Nodal),
        3 => Ok(EscalationLevel::Appellate),
        other => Err(StoreError::Message(format!(
            "unknown escalation level: {other}"
        ))),
    }
}

fn issue_kind_from_str(value: &str) -> Result<IssueKind, StoreError> {
    match value {
        "broadband_outage" => Ok(IssueKind::BroadbandOutage),
        "mobile_billing" => Ok(IssueKind::MobileBilling),
        "sim_swap" => Ok(IssueKind::SimSwap),
        "dth_signal" => Ok(IssueKind::DthSignal),
        other => Err(StoreError::Message(format!("unknown issue kind: {other}"))),
    }
}

fn leg_state_text(state: LegState) -> &'static str {
    match state {
        LegState::Queued => "queued",
        LegState::Dialing => "dialing",
        LegState::Listening => "listening",
        LegState::Pressing => "pressing",
        LegState::AwaitingUser => "awaiting_user",
        LegState::Holding => "holding",
        LegState::HumanDetected => "human_detected",
        LegState::VerifyingDepartment => "verifying_department",
        LegState::Bridging => "bridging",
        LegState::Bridged => "bridged",
        LegState::Ended => "ended",
        LegState::Failed => "failed",
    }
}

fn leg_state_from_str(value: &str) -> Result<LegState, StoreError> {
    match value {
        "queued" => Ok(LegState::Queued),
        "dialing" => Ok(LegState::Dialing),
        "listening" => Ok(LegState::Listening),
        "pressing" => Ok(LegState::Pressing),
        "awaiting_user" => Ok(LegState::AwaitingUser),
        "holding" => Ok(LegState::Holding),
        "human_detected" => Ok(LegState::HumanDetected),
        "verifying_department" => Ok(LegState::VerifyingDepartment),
        "bridging" => Ok(LegState::Bridging),
        "bridged" => Ok(LegState::Bridged),
        "ended" => Ok(LegState::Ended),
        "failed" => Ok(LegState::Failed),
        other => Err(StoreError::Message(format!("unknown leg state: {other}"))),
    }
}

#[derive(sqlx::FromRow)]
struct LegRow {
    id: Uuid,
    request_id: Uuid,
    entry_point_id: Uuid,
    state: String,
    started_at: DateTime<Utc>,
    human_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    end_reason: Option<String>,
}

impl TryFrom<LegRow> for CallLeg {
    type Error = StoreError;

    fn try_from(row: LegRow) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id,
            request_id: row.request_id,
            entry_point_id: row.entry_point_id,
            state: leg_state_from_str(&row.state)?,
            started_at: row.started_at,
            human_at: row.human_at,
            ended_at: row.ended_at,
            end_reason: row.end_reason,
        })
    }
}

#[derive(sqlx::FromRow)]
struct OutcomeRow {
    complaint_id: Option<String>,
    promised_at: Option<DateTime<Utc>>,
    resolution: Option<String>,
    follow_up_at: Option<DateTime<Utc>>,
}

impl From<OutcomeRow> for Outcome {
    fn from(row: OutcomeRow) -> Self {
        Self {
            complaint_id: row.complaint_id,
            promised_at: row.promised_at.map(|at| at.date_naive()),
            resolution: row.resolution,
            follow_up_at: row.follow_up_at.map(|at| at.date_naive()),
        }
    }
}

#[derive(sqlx::FromRow)]
struct EntryPointRow {
    id: Uuid,
    company: String,
    issue_kind: String,
    channel: String,
    department: String,
    level: i16,
    p50_wait: i64,
    opens_at: i16,
    closes_at: i16,
    ask_template: String,
    active: bool,
}

impl TryFrom<EntryPointRow> for EntryPoint {
    type Error = StoreError;

    fn try_from(row: EntryPointRow) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id,
            company: row.company,
            issue_kind: issue_kind_from_str(&row.issue_kind)?,
            channel: row.channel,
            department: row.department,
            level: escalation_from_i16(row.level)?,
            expected_wait_s: u32::try_from(row.p50_wait)
                .map_err(|err| StoreError::Message(format!("invalid p50 wait: {err}")))?,
            opens_at: u8::try_from(row.opens_at)
                .map_err(|err| StoreError::Message(format!("invalid opens_at: {err}")))?,
            closes_at: u8::try_from(row.closes_at)
                .map_err(|err| StoreError::Message(format!("invalid closes_at: {err}")))?,
            ask_template: row.ask_template,
            active: row.active,
        })
    }
}

#[derive(sqlx::FromRow)]
struct RequestRow {
    id: Uuid,
    user_phone: String,
    company: String,
    issue_kind: String,
    account_ref: Option<String>,
    ask: String,
    stage: i16,
    status: String,
    consent_granted: bool,
    consent_recording: bool,
    consent_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl TryFrom<RequestRow> for Request {
    type Error = StoreError;

    fn try_from(row: RequestRow) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id,
            user_phone: row.user_phone,
            company: row.company,
            issue_kind: issue_kind_from_str(&row.issue_kind)?,
            account_ref: row.account_ref,
            ask: row.ask,
            consent: consent_from_row(
                row.consent_granted,
                row.consent_recording,
                row.consent_at,
                row.created_at,
            ),
            stage: escalation_from_i16(row.stage)?,
            status: row.status,
            created_at: row.created_at,
        })
    }
}
