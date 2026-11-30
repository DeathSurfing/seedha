use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, FixedOffset, Timelike, Utc};
use seedha_adapters::store::{NewRequest, Request};
use seedha_core::{ConsentError, ConsentRecord, IssueKind, Outcome, RoutePlan};
use seedha_worker::supervisor::LegSpec;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::ApiError;
use crate::state::{
    run_request, AppState, LegView, RequestRuntime, RequestStatus, MAX_RUNNING_LEGS,
};

const IST_OFFSET_SECONDS: i32 = 5 * 3600 + 30 * 60;

#[derive(Debug, Deserialize)]
pub struct CreateRequest {
    pub user_phone: String,
    pub company: String,
    pub issue_kind: IssueKind,
    pub account_ref: Option<String>,
    pub ask: String,
    #[serde(default)]
    pub consent: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct CreateResponse {
    pub request_id: Uuid,
    pub plan: RoutePlan,
    pub legs: Vec<LegView>,
}

#[derive(Debug, Serialize)]
pub struct RequestView {
    pub request: Request,
    pub plan: RoutePlan,
    pub legs: Vec<LegView>,
    pub brief: Option<String>,
    pub outcome: Option<Outcome>,
}

#[derive(Debug, Serialize)]
pub struct CancelResponse {
    pub request_id: Uuid,
    pub status: &'static str,
}

pub async fn create(
    State(state): State<AppState>,
    Json(body): Json<CreateRequest>,
) -> Result<(StatusCode, Json<CreateResponse>), ApiError> {
    let user_phone = body.user_phone.trim();
    let company = body.company.trim();
    let ask = body.ask.trim();

    if user_phone.is_empty() || company.is_empty() || ask.is_empty() {
        return Err(ApiError::bad_request(
            "user_phone, company, and ask are required",
        ));
    }

    let consent = consent_record(body.consent)?;

    let account_ref = body
        .account_ref
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let request = state
        .store
        .create_request(NewRequest {
            user_phone: user_phone.to_string(),
            company: company.to_string(),
            issue_kind: body.issue_kind,
            account_ref,
            ask: ask.to_string(),
            consent,
        })
        .await?;

    let plan = state
        .store
        .plan(
            &request.company,
            request.issue_kind.clone(),
            request.stage,
            ist_hour(Utc::now()),
        )
        .await?;

    let specs: Vec<LegSpec> = plan
        .iter()
        .take(MAX_RUNNING_LEGS)
        .map(|entry| LegSpec::new(Uuid::new_v4(), entry.clone()))
        .collect();

    let status = if specs.is_empty() {
        RequestStatus::NoPlan
    } else {
        RequestStatus::Running
    };

    state
        .store
        .set_request_status(request.id, status.as_str())
        .await?;

    let runtime = Arc::new(RequestRuntime::new(request.id, plan.clone(), &specs));
    runtime.set_status(status);
    state.runtimes.insert(runtime.clone());
    state.bus.open(request.id);

    let legs = runtime.legs();

    if specs.is_empty() {
        state.bus.close(request.id);
    } else {
        let task_state = state.clone();
        let task_runtime = runtime.clone();
        let user_phone = request.user_phone.clone();
        let consent = request.consent.clone();
        tokio::spawn(async move {
            run_request(task_state, task_runtime, specs, user_phone, consent).await;
        });
    }

    Ok((
        StatusCode::CREATED,
        Json(CreateResponse {
            request_id: request.id,
            plan: RoutePlan {
                request_id: request.id,
                entries: plan,
            },
            legs,
        }),
    ))
}

pub async fn get_one(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<RequestView>, ApiError> {
    let Some(request) = state.store.get_request(id).await? else {
        return Err(ApiError::not_found(format!("request {id}")));
    };

    let outcome = state.store.get_outcome(id).await?;

    let runtime = state.runtimes.get(id);
    let outcome = outcome.or_else(|| runtime.as_ref().and_then(|runtime| runtime.outcome()));
    let brief = runtime.as_ref().and_then(|runtime| runtime.brief());

    let (plan, legs) = match runtime {
        Some(runtime) => (
            RoutePlan {
                request_id: id,
                entries: runtime.plan.clone(),
            },
            runtime.legs(),
        ),
        None => {
            let entries = state
                .store
                .plan(
                    &request.company,
                    request.issue_kind.clone(),
                    request.stage,
                    ist_hour(Utc::now()),
                )
                .await?;

            (
                RoutePlan {
                    request_id: id,
                    entries,
                },
                state
                    .store
                    .list_legs(id)
                    .await?
                    .iter()
                    .map(LegView::from)
                    .collect(),
            )
        }
    };

    Ok(Json(RequestView {
        request,
        plan,
        legs,
        brief,
        outcome,
    }))
}

pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<CancelResponse>, ApiError> {
    let Some(runtime) = state.runtimes.get(id) else {
        return match state.store.get_request(id).await? {
            Some(_) => Ok(Json(CancelResponse {
                request_id: id,
                status: "not_running",
            })),
            None => Err(ApiError::not_found(format!("request {id}"))),
        };
    };

    let status = runtime.status();
    if status.is_terminal() {
        return Ok(Json(CancelResponse {
            request_id: id,
            status: status.as_str(),
        }));
    }

    runtime.cancel.cancel();

    Ok(Json(CancelResponse {
        request_id: id,
        status: "cancelling",
    }))
}

fn consent_record(consent: Option<bool>) -> Result<ConsentRecord, ConsentError> {
    match consent {
        Some(true) => Ok(ConsentRecord::granted(Utc::now(), false)),
        Some(false) => Err(ConsentError::Declined),
        None => Err(ConsentError::Missing),
    }
}

fn ist_hour(now: DateTime<Utc>) -> u8 {
    let offset = FixedOffset::east_opt(IST_OFFSET_SECONDS).expect("IST is a valid fixed offset");
    u8::try_from(now.with_timezone(&offset).hour()).unwrap_or(0)
}
