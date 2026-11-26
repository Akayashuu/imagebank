use std::fmt::Display;
use std::io::{self, SeekFrom};
use std::path::Path as FsPath;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::multipart::MultipartRejection;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, FromRef, Multipart, Path, Query, Request, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_NONE_MATCH,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use futures_util::stream::{self, Stream};
use imagebank_core::{
    Actor, Annotation, AnnotationChange, Bank, BankError, CollectionSummary, Entry, EntryId, FileAction,
    ImageFormat, ImageHash, JournalRow, ProjectSummary, SearchPage, Slug,
};
use serde::{Deserialize, Serialize};
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task;
use tokio::time::timeout;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use crate::error::ApiError;
use crate::guard::{Guard, enforce};
use crate::progress::{Activity, BodyBudget, paced};
use crate::range::{Delivery, delivery};
use crate::search::search_query;
use crate::upload::read_upload;

/// The largest request body, a little over the largest image to leave room for the form.
pub const MAX_BODY_BYTES: usize = 40 * 1024 * 1024;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const ENTRIES_PATH: &str = "/v1/entries";
/// Writes that may hold a body at once; the rest wait without reading their body.
const MAX_WRITES: usize = 4;
/// How long a write waits for one of the `MAX_WRITES` slots before it answers 503 busy.
const WRITE_ADMISSION_WAIT: Duration = Duration::from_secs(10);
/// Images streamed at once; the rest answer busy, which leaves connection slots for other requests.
const MAX_IMAGE_STREAMS: usize = 128;
const STREAM_CHUNK: usize = 64 * 1024;
const ACTOR_HEADER: &str = "x-imagebank-actor";
const DEFAULT_ACTOR: &str = "api";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const BYTES_UNIT: &str = "bytes";

type Shared = State<Arc<Bank>>;

#[derive(Clone)]
struct AppState {
    bank: Arc<Bank>,
    writes: Arc<Semaphore>,
    streams: Arc<Semaphore>,
    bodies: BodyBudget,
}

#[derive(Clone)]
struct Limits {
    limit: Duration,
    bodies: BodyBudget,
}

impl FromRef<AppState> for Arc<Bank> {
    fn from_ref(input: &AppState) -> Self {
        Arc::clone(&input.bank)
    }
}

/// The whole API, over a shared bank, answering only to the `localhost` name.
pub fn router(bank: Arc<Bank>) -> Router {
    router_with_timeout(bank, REQUEST_TIMEOUT)
}

/// The same API, with every request and every upload read given `timeout` instead of 60 seconds.
pub fn router_with_timeout(bank: Arc<Bank>, timeout: Duration) -> Router {
    let bodies = BodyBudget::new();
    let state = AppState {
        bank,
        writes: Arc::new(Semaphore::new(MAX_WRITES)),
        streams: Arc::new(Semaphore::new(MAX_IMAGE_STREAMS)),
        bodies: bodies.clone(),
    };
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/projects", get(list_projects).post(create_project))
        .route("/v1/projects/{project}/collections", get(list_collections))
        .route(ENTRIES_PATH, get(search).post(add))
        .route("/v1/entries/{id}", get(entry))
        .route("/v1/entries/{id}/annotation", patch(annotate))
        .route("/v1/entries/{id}/history", get(history))
        .route("/v1/images/{hash}", get(image))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            Limits {
                limit: timeout,
                bodies,
            },
            deadline,
        ))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(
            Arc::new(Guard::localhost()),
            enforce,
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .with_state(state)
}

pub(crate) fn reserved_router() -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .fallback(refuse_reserved)
        .method_not_allowed_fallback(refuse_reserved)
        .layer(middleware::from_fn_with_state(
            Arc::new(Guard::localhost()),
            enforce,
        ))
}

async fn refuse_reserved() -> ApiError {
    ApiError::Saturated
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

async fn deadline(State(limits): State<Limits>, request: Request, next: Next) -> Response {
    let _working = request.extensions().get::<Activity>().map(Activity::work);
    let activity = request.extensions().get::<Activity>().cloned();
    let request = request.map(|body| paced(body, limits.limit, limits.bodies.clone(), activity));
    match timeout(limits.limit, next.run(request)).await {
        Ok(response) => response,
        Err(_elapsed) => StatusCode::REQUEST_TIMEOUT.into_response(),
    }
}

async fn admit(writes: &Arc<Semaphore>) -> Result<OwnedSemaphorePermit, ApiError> {
    match timeout(WRITE_ADMISSION_WAIT, Arc::clone(writes).acquire_owned()).await {
        Ok(Ok(permit)) => Ok(permit),
        _waited_too_long_or_closed => Err(ApiError::Saturated),
    }
}

async fn add(
    State(state): State<AppState>,
    headers: HeaderMap,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Response, ApiError> {
    let actor = actor(&headers)?;
    let multipart = multipart?;
    let upload = read_upload(multipart).await?;
    let held = state
        .bodies
        .charge(upload.bytes.len())
        .map_err(|_over_budget| ApiError::Saturated)?;
    let permit = admit(&state.writes).await?;
    let bank = state.bank;
    let added = task::spawn_blocking(move || {
        let _permit = permit;
        let _held = held;
        bank.add_reporting(upload.bytes, &upload.entry, &actor)
    })
    .await??;
    Ok((StatusCode::CREATED, Json(added)).into_response())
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

fn etag_of(hash: &ImageHash) -> String {
    format!("\"{hash}\"")
}

fn not_modified(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .map(|candidate| candidate.strip_prefix("W/").unwrap_or(candidate))
        .any(|candidate| candidate == etag || candidate == "*")
}

fn file_chunks<R: AsyncRead + Unpin>(
    reader: R,
    permit: OwnedSemaphorePermit,
) -> impl Stream<Item = io::Result<Bytes>> {
    stream::unfold((reader, permit), |(mut reader, permit)| async move {
        let mut chunk = vec![0; STREAM_CHUNK];
        match reader.read(&mut chunk).await {
            Ok(0) => None,
            Ok(read) => {
                chunk.truncate(read);
                Some((Ok(Bytes::from(chunk)), (reader, permit)))
            }
            Err(error) => Some((Err(error), (reader, permit))),
        }
    })
}

fn stream_slot(streams: &Arc<Semaphore>) -> Result<OwnedSemaphorePermit, ApiError> {
    Arc::clone(streams)
        .try_acquire_owned()
        .map_err(|_no_slot_left| ApiError::Saturated)
}

fn unreadable(path: &FsPath) -> impl FnOnce(io::Error) -> ApiError + '_ {
    move |source| {
        BankError::Io {
            action: FileAction::Read,
            path: path.to_path_buf(),
            source,
        }
        .into()
    }
}

async fn image(
    State(state): State<AppState>,
    headers: HeaderMap,
    hash: Result<Path<String>, PathRejection>,
) -> Result<Response, ApiError> {
    let hash: ImageHash = parsed_path(&hash?.0)?;
    let etag = etag_of(&hash);
    let (format, path) = blocking(Arc::clone(&state.bank), move |bank| bank.image_file(&hash)).await?;
    if not_modified(&headers, &etag) {
        return Ok((
            StatusCode::NOT_MODIFIED,
            [(ETAG, etag), (CACHE_CONTROL, IMMUTABLE.to_owned())],
        )
            .into_response());
    }
    let mut file = File::open(&path).await.map_err(unreadable(&path))?;
    let length = file.metadata().await.map_err(unreadable(&path))?.len();
    match delivery(&headers, length) {
        Delivery::Whole => {
            let permit = stream_slot(&state.streams)?;
            Ok(image_response(
                format,
                etag,
                ImageBody {
                    status: StatusCode::OK,
                    length,
                    content_range: None,
                },
                file_chunks(file, permit),
            ))
        }
        Delivery::Part { start, end } => {
            file.seek(SeekFrom::Start(start))
                .await
                .map_err(unreadable(&path))?;
            let part_length = end.saturating_sub(start).saturating_add(1);
            let permit = stream_slot(&state.streams)?;
            Ok(image_response(
                format,
                etag,
                ImageBody {
                    status: StatusCode::PARTIAL_CONTENT,
                    length: part_length,
                    content_range: Some(format!("bytes {start}-{end}/{length}")),
                },
                file_chunks(file.take(part_length), permit),
            ))
        }
        Delivery::Unsatisfiable => Ok((
            StatusCode::RANGE_NOT_SATISFIABLE,
            [
                (ACCEPT_RANGES, BYTES_UNIT.to_owned()),
                (CONTENT_RANGE, format!("bytes */{length}")),
            ],
        )
            .into_response()),
    }
}

struct ImageBody {
    status: StatusCode,
    length: u64,
    content_range: Option<String>,
}

fn image_response(
    format: ImageFormat,
    etag: String,
    body: ImageBody,
    chunks: impl Stream<Item = io::Result<Bytes>> + Send + 'static,
) -> Response {
    let parts = [
        (CONTENT_TYPE, format.media_type().to_owned()),
        (CONTENT_LENGTH, body.length.to_string()),
        (ETAG, etag),
        (CACHE_CONTROL, IMMUTABLE.to_owned()),
        (ACCEPT_RANGES, BYTES_UNIT.to_owned()),
    ];
    let mut response = (body.status, parts, Body::from_stream(chunks)).into_response();
    if let Some(value) = body
        .content_range
        .and_then(|range| HeaderValue::try_from(range).ok())
    {
        response.headers_mut().insert(CONTENT_RANGE, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::{HeaderValue, StatusCode, header::RETRY_AFTER};
    use axum::response::IntoResponse;
    use tokio::sync::Semaphore;

    use super::{MAX_WRITES, admit};

    #[tokio::test]
    async fn a_write_past_the_four_slots_is_refused_503_with_retry_after() {
        let writes = Arc::new(Semaphore::new(MAX_WRITES));
        let mut slow_writes = Vec::new();
        for _ in 0..MAX_WRITES {
            slow_writes.push(Arc::clone(&writes).acquire_owned().await.unwrap());
        }
        let Err(refused) = admit(&writes).await else {
            panic!("a write past the four held slots must not be admitted");
        };
        let response = refused.into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response.headers().get(RETRY_AFTER),
            Some(&HeaderValue::from_static("10"))
        );
        assert_eq!(slow_writes.len(), MAX_WRITES);
    }
}
