use std::fmt::Display;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::multipart::MultipartRejection;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use imagebank_core::{
    Actor, Annotation, AnnotationChange, Bank, BankError, CollectionSummary, Entry, EntryId, ImageHash,
    JournalRow, ProjectSummary, SearchPage, Slug,
};
use serde::{Deserialize, Serialize};
use tokio::task;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::error::ApiError;
use crate::guard::{Guard, enforce};
use crate::search::search_query;
use crate::upload::read_upload;

/// The largest request body, a little over the largest image to leave room for the form.
pub const MAX_BODY_BYTES: usize = 40 * 1024 * 1024;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const ACTOR_HEADER: &str = "x-imagebank-actor";
const DEFAULT_ACTOR: &str = "api";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

type Shared = State<Arc<Bank>>;

/// The whole API, over a shared bank, answering only to the loopback addresses on `port`.
pub fn router(bank: Arc<Bank>, port: u16) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/projects", get(list_projects).post(create_project))
        .route("/v1/projects/{project}/collections", get(list_collections))
        .route("/v1/entries", get(search).post(add))
        .route("/v1/entries/{id}", get(entry))
        .route("/v1/entries/{id}/annotation", patch(annotate))
        .route("/v1/entries/{id}/history", get(history))
        .route("/v1/images/{hash}", get(image))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(
            Arc::new(Guard::loopback(port)),
            enforce,
        ))
        .with_state(bank)
}

async fn blocking<T>(
    bank: Arc<Bank>,
    work: impl FnOnce(&Bank) -> Result<T, BankError> + Send + 'static,
) -> Result<T, ApiError>
where
    T: Send + 'static,
{
    Ok(task::spawn_blocking(move || work(&bank)).await??)
}

fn actor(headers: &HeaderMap) -> Result<Actor, ApiError> {
    let text = match headers.get(ACTOR_HEADER) {
        Some(value) => value
            .to_str()
            .map_err(|_unreadable| ApiError::invalid("the actor header is not text"))?,
        None => DEFAULT_ACTOR,
    };
    text.parse()
        .map_err(|error| ApiError::Bank(BankError::Name(error)))
}

fn parsed_path<T: FromStr>(text: &str) -> Result<T, ApiError>
where
    T::Err: Display,
{
    text.parse().map_err(ApiError::invalid)
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn list_projects(State(bank): Shared) -> Result<Json<Vec<ProjectSummary>>, ApiError> {
    Ok(Json(blocking(bank, Bank::projects).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectForm {
    name: Slug,
    #[serde(default)]
    description: String,
}

async fn create_project(
    State(bank): Shared,
    body: Result<Json<ProjectForm>, JsonRejection>,
) -> Result<(StatusCode, Json<ProjectSummary>), ApiError> {
    let Json(form) = body?;
    let (summary, created) = blocking(bank, move |bank| {
        bank.create_project(&form.name, &form.description)
    })
    .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(summary)))
}

async fn list_collections(
    State(bank): Shared,
    project: Result<Path<String>, PathRejection>,
) -> Result<Json<Vec<CollectionSummary>>, ApiError> {
    let project: Slug = parsed_path(&project?.0)?;
    Ok(Json(
        blocking(bank, move |bank| bank.collections(&project)).await?,
    ))
}

async fn search(
    State(bank): Shared,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<SearchPage>, ApiError> {
    let query = search_query(query?.0)?;
    Ok(Json(blocking(bank, move |bank| bank.search(&query)).await?))
}

async fn add(
    State(bank): Shared,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Entry>), ApiError> {
    let actor = actor(&headers)?;
    let upload = read_upload(multipart?).await?;
    let entry = blocking(bank, move |bank| bank.add(&upload.bytes, &upload.entry, &actor)).await?;
    Ok((StatusCode::CREATED, Json(entry)))
}

async fn entry(
    State(bank): Shared,
    id: Result<Path<String>, PathRejection>,
) -> Result<Json<Entry>, ApiError> {
    let id: EntryId = parsed_path(&id?.0)?;
    Ok(Json(blocking(bank, move |bank| bank.get(id)).await?))
}

async fn annotate(
    State(bank): Shared,
    headers: HeaderMap,
    id: Result<Path<String>, PathRejection>,
    body: Result<Json<AnnotationChange>, JsonRejection>,
) -> Result<Json<Annotation>, ApiError> {
    let id: EntryId = parsed_path(&id?.0)?;
    let actor = actor(&headers)?;
    let Json(change) = body?;
    Ok(Json(
        blocking(bank, move |bank| bank.annotate(id, &change, &actor)).await?,
    ))
}

async fn history(
    State(bank): Shared,
    id: Result<Path<String>, PathRejection>,
) -> Result<Json<Vec<JournalRow>>, ApiError> {
    let id: EntryId = parsed_path(&id?.0)?;
    Ok(Json(blocking(bank, move |bank| bank.history(id)).await?))
}

async fn image(State(bank): Shared, hash: Result<Path<String>, PathRejection>) -> Result<Response, ApiError> {
    let hash: ImageHash = parsed_path(&hash?.0)?;
    let (format, bytes) = blocking(bank, move |bank| bank.image(&hash)).await?;
    Ok((
        [(CONTENT_TYPE, format.media_type()), (CACHE_CONTROL, IMMUTABLE)],
        bytes,
    )
        .into_response())
}
