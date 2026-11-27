use axum::{
    extract::{Path, Query, State},
    Json,
};
use seedha_adapters::store::EntryPointUpdate;
use seedha_core::EntryPoint;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct GraphQuery {
    pub company: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GraphView {
    pub entry_points: Vec<EntryPoint>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateEntryPoint {
    pub department: String,
    pub expected_wait_s: u32,
    pub active: bool,
    pub ask_template: String,
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<GraphQuery>,
) -> Result<Json<GraphView>, ApiError> {
    let company = query
        .company
        .as_deref()
        .map(str::trim)
        .filter(|company| !company.is_empty());

    let entry_points = state.store.list_entry_points(company).await?;

    Ok(Json(GraphView { entry_points }))
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateEntryPoint>,
) -> Result<Json<EntryPoint>, ApiError> {
    let department = body.department.trim();
    if department.is_empty() {
        return Err(ApiError::bad_request("department is required"));
    }

    let update = EntryPointUpdate {
        department: department.to_string(),
        expected_wait_s: body.expected_wait_s,
        active: body.active,
        ask_template: body.ask_template.trim().to_string(),
    };

    let entry = state.store.update_entry_point(id, &update).await?;

    Ok(Json(entry))
}
