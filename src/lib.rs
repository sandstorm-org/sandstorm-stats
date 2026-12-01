pub mod db;
mod fingerprint;
mod marketplace;
pub mod model;

use axum::{
    extract::{DefaultBodyLimit, FromRequest, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, get_service, post},
    Json, Router,
};
use chrono::{Duration, NaiveDate, Utc};
use db::{Database, Error, IngestResult};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration as StdDuration};
use tokio::sync::{Mutex, Semaphore};
use tower_http::services::{ServeDir, ServeFile};

type Store = Arc<Mutex<Database>>;

const MAX_REQUESTS_PER_CLASS: usize = 16;
const UPLOAD_TIMEOUT: StdDuration = StdDuration::from_secs(10);
const RETENTION_INTERVAL: StdDuration = StdDuration::from_secs(3600);

struct AdmissionLimits {
    uploads: Semaphore,
    reads: Semaphore,
}

type Result<T> = std::result::Result<T, ApiError>;

#[derive(Debug)]
pub struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        match e {
            Error::Invalid(message) => Self(StatusCode::BAD_REQUEST, message),
            Error::Conflict => Self(
                StatusCode::CONFLICT,
                "requestId already belongs to a different report".into(),
            ),
            Error::Sql(e) => {
                eprintln!("database error: {e}");
                Self(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database operation failed".into(),
                )
            }
        }
    }
}

fn allowed(headers: &HeaderMap, permission: &str) -> bool {
    headers
        .get("X-Sandstorm-Permissions")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|p| p.split(',').any(|s| s.trim() == permission))
}

fn require(headers: &HeaderMap, permission: &str) -> Result<()> {
    if allowed(headers, permission) {
        Ok(())
    } else {
        Err(ApiError(
            StatusCode::FORBIDDEN,
            format!("{permission} permission required"),
        ))
    }
}

async fn with_db<T: Send + 'static>(
    store: Store,
    f: impl FnOnce(&mut Database) -> std::result::Result<T, Error> + Send + 'static,
) -> Result<T> {
    // Acquire asynchronously before spawning: no blocking threads wait for the database.
    let mut db = store.lock_owned().await;
    tokio::task::spawn_blocking(move || f(&mut db).map_err(ApiError::from))
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "database worker failed".into(),
            )
        })?
}

pub fn app(db: Database, web_root: impl AsRef<std::path::Path>) -> Router {
    let store = Arc::new(Mutex::new(db));
    start_retention(&store);
    let marketplace = marketplace::Marketplace::new(store.clone());
    let limits = Arc::new(AdmissionLimits {
        uploads: Semaphore::new(MAX_REQUESTS_PER_CLASS),
        reads: Semaphore::new(MAX_REQUESTS_PER_CLASS),
    });

    let web_root = web_root.as_ref();
    Router::new()
        .route(
            "/",
            get_service(ServeFile::new(web_root.join("index.html")))
                .layer(axum::middleware::from_fn(dashboard_access)),
        )
        .fallback_service(ServeDir::new(web_root.join("assets")))
        .route("/api/access", get(access))
        .route("/data", post(ingest))
        .route("/api/v1/aggregate", get(aggregate))
        .route("/api/v1/apps", get(apps))
        .route("/api/v1/versions", get(versions))
        .route(
            "/api/marketplace",
            get(marketplace::status)
                .post(marketplace::connect)
                .delete(marketplace::disconnect),
        )
        .layer(axum::Extension(marketplace))
        .layer(DefaultBodyLimit::max(model::MAX_REPORT_BYTES))
        // Axum runs the last-added layer first. Authorization and admission must
        // happen before body extraction; the upload deadline lives in ingest().
        .layer(axum::middleware::from_fn(move |request, next| {
            admit(request, next, limits.clone())
        }))
        // Include early authorization and admission failures as well.
        .layer(axum::middleware::map_response(response_headers))
        .with_state(store)
}

fn start_retention(store: &Store) {
    let weak = Arc::downgrade(store);
    tokio::spawn(async move {
        loop {
            let now = Utc::now();
            loop {
                let Some(store) = weak.upgrade() else {
                    return;
                };
                match with_db(store, move |db| db.prune_raw_batch(now)).await {
                    Ok(deleted) if deleted == db::PRUNE_BATCH => tokio::task::yield_now().await,
                    Ok(_) => break,
                    Err(_) => {
                        eprintln!("raw retention cleanup failed; will retry next hour");
                        break;
                    }
                }
            }
            tokio::time::sleep(RETENTION_INTERVAL).await;
        }
    });
}

async fn admit(request: Request, next: Next, limits: Arc<AdmissionLimits>) -> Response {
    let is_upload = request.method() == axum::http::Method::POST && request.uri().path() == "/data";
    let marketplace_write = request.uri().path() == "/api/marketplace"
        && matches!(
            *request.method(),
            axum::http::Method::POST | axum::http::Method::DELETE
        );
    if is_upload || marketplace_write {
        if let Err(error) = require(
            request.headers(),
            if is_upload {
                "submit"
            } else {
                "manageMarketplace"
            },
        ) {
            return error.into_response();
        }
    }
    if is_upload || (marketplace_write && request.method() == axum::http::Method::POST) {
        // Reject browser "simple" request types before reading any body. The
        // bridge supplies this header from WebSession/ApiSession mimeType.
        let is_json = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            });
        if !is_json {
            return ApiError(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Content-Type must be application/json".into(),
            )
            .into_response();
        }
    }
    let admission = if is_upload {
        &limits.uploads
    } else {
        &limits.reads
    };
    let Ok(_permit) = admission.try_acquire() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "1")],
            Json(json!({"error": "collector busy; retry with the same requestId"})),
        )
            .into_response();
    };
    next.run(request).await
}

async fn response_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert(header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; frame-src https: http:; object-src 'none'; base-uri 'none'"
            .parse().unwrap());
    response
}

async fn dashboard_access(request: Request, next: Next) -> Response {
    let headers = request.headers();
    if !allowed(headers, "read") && !allowed(headers, "submit") {
        return ApiError(StatusCode::FORBIDDEN, "No stats permissions".into()).into_response();
    }
    next.run(request).await
}

async fn access(headers: HeaderMap) -> Json<Value> {
    Json(json!({"read":allowed(&headers,"read"),"submit":allowed(&headers,"submit")}))
}

async fn ingest(
    State(db): State<Store>,
    request: Request,
) -> Result<(StatusCode, Json<IngestResult>)> {
    require(request.headers(), "submit")?;
    let body = tokio::time::timeout(
        UPLOAD_TIMEOUT,
        axum::body::Bytes::from_request(request, &()),
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::REQUEST_TIMEOUT,
            "upload exceeded 10 seconds".into(),
        )
    })?
    .map_err(|error| ApiError(error.status(), error.body_text()))?;
    let report = String::from_utf8(body.to_vec())
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("invalid report: {e}")))?;
    let result = with_db(db, move |db| db.ingest_json(&report)).await?;
    let status = if result.duplicate {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(result)))
}

#[derive(Deserialize)]
struct Range {
    window: Option<String>,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

async fn aggregate(
    State(db): State<Store>,
    headers: HeaderMap,
    Query(q): Query<Range>,
) -> Result<Json<Value>> {
    require(&headers, "read")?;
    let to = q.to.unwrap_or_else(|| Utc::now().date_naive());
    let from = match q.from {
        Some(from) => from,
        None => to
            .checked_sub_signed(Duration::days(29))
            .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "invalid end date".into()))?,
    };
    Ok(Json(
        with_db(db, move |db| {
            db.aggregate(q.window.as_deref().unwrap_or("daily"), from, to)
        })
        .await?,
    ))
}

#[derive(Deserialize)]
struct AppQuery {
    window: Option<String>,
    date: Option<NaiveDate>,
}
async fn apps(
    State(db): State<Store>,
    headers: HeaderMap,
    Query(q): Query<AppQuery>,
) -> Result<Json<Value>> {
    require(&headers, "read")?;
    Ok(Json(
        with_db(db, move |db| {
            db.apps(
                q.window.as_deref().unwrap_or("daily"),
                q.date.unwrap_or_else(|| Utc::now().date_naive()),
            )
        })
        .await?,
    ))
}

async fn versions(
    State(db): State<Store>,
    headers: HeaderMap,
    Query(q): Query<AppQuery>,
) -> Result<Json<Value>> {
    require(&headers, "read")?;
    let date = q.date.unwrap_or_else(|| Utc::now().date_naive());
    Ok(Json(with_db(db, move |db| db.versions(date)).await?))
}
