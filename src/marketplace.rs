use crate::{
    allowed,
    db::{Database, Error},
    require, with_db, ApiError, Result, Store,
};
use axum::{
    extract::{Extension, FromRequest, Request},
    http::{HeaderMap, StatusCode},
    Json,
};
use chrono::Utc;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::Mutex;

const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;
const REFRESH_SECONDS: i64 = 24 * 60 * 60;
type Names = BTreeMap<String, String>;

impl Database {
    fn marketplace_connection(&self) -> std::result::Result<Option<(String, i64)>, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT cap,updated_at FROM marketplace WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }
    pub(crate) fn marketplace_names(&self) -> std::result::Result<Names, Error> {
        let names: Option<String> = self
            .conn
            .query_row("SELECT names FROM marketplace WHERE id=1", [], |r| r.get(0))
            .optional()?;
        names
            .map(|s| {
                serde_json::from_str(&s)
                    .map_err(|_| Error::Invalid("invalid marketplace cache".into()))
            })
            .unwrap_or_else(|| Ok(Names::new()))
    }
}

pub(crate) struct Marketplace {
    store: Store,
    // All requests must use the bridge proxy. No direct-network fallback or redirects.
    client: Option<reqwest::Client>,
    operation: Mutex<()>,
}
impl Marketplace {
    pub fn new(store: Store) -> Arc<Self> {
        let client = std::env::var("http_proxy").ok().and_then(|proxy| {
            reqwest::Client::builder()
                .no_proxy()
                .proxy(reqwest::Proxy::http(proxy).ok()?)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(20))
                .build()
                .ok()
        });
        let service = Arc::new(Self {
            store,
            client,
            operation: Mutex::new(()),
        });
        let weak = Arc::downgrade(&service);
        tokio::spawn(async move {
            loop {
                let Some(service) = weak.upgrade() else {
                    return;
                };
                if service.refresh().await.is_err() {
                    // Never log capabilities, URLs containing credentials, or response bodies.
                    eprintln!("marketplace refresh failed; keeping cached app names");
                }
                drop(service);
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        });
        service
    }
    fn client(&self) -> Result<&reqwest::Client> {
        self.client
            .as_ref()
            .ok_or_else(|| failure("Sandstorm capability proxy unavailable"))
    }
    async fn refresh(&self) -> Result<()> {
        let _operation = self.operation.lock().await;
        let connection = with_db(self.store.clone(), |db| db.marketplace_connection()).await?;
        if let Some((cap, updated)) = connection {
            if Utc::now().timestamp() - updated >= REFRESH_SECONDS {
                self.fetch_names(&cap).await?;
            }
        }
        Ok(())
    }
    async fn fetch_names(&self, cap: &str) -> Result<()> {
        // The hostname is a placeholder: the capability selects the destination.
        // The granted base is /apps; index.json is relative to that capability.
        let response = self
            .client()?
            .get("http://marketplace/index.json")
            .bearer_auth(cap)
            .send()
            .await
            .map_err(|_| failure("Could not reach marketplace"))?;
        let bytes = bounded_body(response, MAX_INDEX_BYTES).await?;
        let names = parse_names(&bytes)?;
        let names = serde_json::to_string(&names).expect("string map is serializable");
        with_db(self.store.clone(), move |db| {
            db.conn.execute(
                "UPDATE marketplace SET names=?1,updated_at=?2 WHERE id=1",
                rusqlite::params![names, Utc::now().timestamp()],
            )?;
            Ok(())
        })
        .await
    }
}
fn failure(message: &str) -> ApiError {
    ApiError(StatusCode::BAD_GATEWAY, message.into())
}

async fn bounded_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    if !response.status().is_success() {
        return Err(failure("Marketplace request failed"));
    }
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(failure("Marketplace response too large"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| failure("Marketplace response interrupted"))?
    {
        if body.len() + chunk.len() > limit {
            return Err(failure("Marketplace response too large"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
#[derive(Deserialize)]
struct Index {
    apps: Vec<IndexApp>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexApp {
    app_id: String,
    name: String,
}
fn parse_names(bytes: &[u8]) -> Result<Names> {
    let index: Index =
        serde_json::from_slice(bytes).map_err(|_| failure("Invalid marketplace index"))?;
    if index.apps.len() > 10_000 {
        return Err(failure("Marketplace index has too many apps"));
    }
    let mut names = Names::new();
    for app in index.apps {
        if app.app_id.len() != 52
            || !app
                .app_id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            || app.name.trim().is_empty()
            || app.name.len() > 256
            || app.name.chars().any(char::is_control)
        {
            return Err(failure("Invalid marketplace app entry"));
        }
        if names.insert(app.app_id, app.name).is_some() {
            return Err(failure("Duplicate marketplace app ID"));
        }
    }
    Ok(names)
}

pub(crate) async fn status(
    Extension(service): Extension<Arc<Marketplace>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    if !allowed(&headers, "read") {
        require(&headers, "manageMarketplace")?;
    }
    let connection = with_db(service.store.clone(), |db| db.marketplace_connection()).await?;
    Ok(Json(
        json!({"connected":connection.is_some(),"canManage":allowed(&headers,"manageMarketplace")}),
    ))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Claim {
    request_token: String,
}

pub(crate) async fn connect(
    Extension(service): Extension<Arc<Marketplace>>,
    request: Request,
) -> Result<Json<Value>> {
    let headers = request.headers().clone();
    require(&headers, "manageMarketplace")?;
    let (mut parts, body) = request.into_parts();
    parts
        .extensions
        .insert(axum::extract::DefaultBodyLimit::max(8192));
    let Json(claim) = tokio::time::timeout(
        Duration::from_secs(10),
        Json::<Claim>::from_request(Request::from_parts(parts, body), &()),
    )
    .await
    .map_err(|_| ApiError(StatusCode::REQUEST_TIMEOUT, "Claim upload timed out".into()))?
    .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "Invalid claim request".into()))?;
    let session = headers
        .get("X-Sandstorm-Session-Id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
        .ok_or_else(|| {
            ApiError(
                StatusCode::BAD_REQUEST,
                "Sandstorm UI session required".into(),
            )
        })?;
    if claim.request_token.is_empty() || claim.request_token.len() > 4096 {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Invalid claim token".into(),
        ));
    }
    let _operation = service.operation.lock().await;
    if with_db(service.store.clone(), |db| db.marketplace_connection())
        .await?
        .is_some()
    {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Disconnect the current marketplace first".into(),
        ));
    }
    let response = service.client()?.post(format!("http://http-bridge/session/{session}/claim"))
        .json(&json!({"requestToken":claim.request_token,"requiredPermissions":["manageMarketplace"],"label":{"defaultText":"Marketplace app names"}}))
        .send().await.map_err(|_| failure("Could not claim marketplace connection"))?;
    #[derive(Deserialize)]
    struct Saved {
        cap: String,
    }
    let saved: Saved = serde_json::from_slice(&bounded_body(response, 16 * 1024).await?)
        .map_err(|_| failure("Invalid capability response"))?;
    if saved.cap.is_empty() || saved.cap.len() > 8192 {
        return Err(failure("Invalid capability response"));
    }
    let cap = saved.cap.clone();
    // Save even if the first fetch fails, allowing retry after temporary outages.
    with_db(service.store.clone(), move |db| {
        db.conn
            .execute("INSERT INTO marketplace(id,cap) VALUES(1,?1)", [cap])?;
        Ok(())
    })
    .await?;
    service.fetch_names(&saved.cap).await?;
    Ok(Json(json!({"connected":true})))
}

pub(crate) async fn disconnect(
    Extension(service): Extension<Arc<Marketplace>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    require(&headers, "manageMarketplace")?;
    let _operation = service.operation.lock().await;
    with_db(service.store.clone(), |db| {
        db.conn.execute("DELETE FROM marketplace", [])?;
        Ok(())
    })
    .await?;
    Ok(Json(json!({"connected":false})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;

    #[test]
    fn index_validation_and_cache_persistence() {
        let id = "a".repeat(52);
        let names = parse_names(
            serde_json::to_string(&json!({"apps":[{"appId":id,"name":"<Example>"}]}))
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(names[&id], "<Example>"); // Render as text, never markup.
        for data in [
            json!({}),
            json!({"apps":[{"appId":"invalid","name":"Example"}]}),
            json!({"apps":[{"appId":id,"name":"bad\nname"}]}),
            json!({"apps":[{"appId":id,"name":"one"},{"appId":id,"name":"two"}]}),
        ] {
            assert!(parse_names(data.to_string().as_bytes()).is_err());
        }
        let db = Database::open(":memory:").unwrap();
        assert!(db.marketplace_names().unwrap().is_empty());
        db.conn
            .execute(
                "INSERT INTO marketplace(id,cap,names) VALUES(1,'secret',?1)",
                [serde_json::to_string(&names).unwrap()],
            )
            .unwrap();
        assert_eq!(db.marketplace_names().unwrap(), names);
        db.conn.execute("DELETE FROM marketplace", []).unwrap();
        assert!(db.marketplace_names().unwrap().is_empty());
    }

    #[tokio::test]
    async fn only_managers_can_change_marketplace_and_secrets_are_not_returned() {
        let db = Database::open(":memory:").unwrap();
        db.conn
            .execute(
                "INSERT INTO marketplace(id,cap) VALUES(1,'private-capability')",
                [],
            )
            .unwrap();
        let app = crate::app(db, "web");
        for permissions in [
            "",
            "read",
            "submit",
            "read, submit",
            "not-manageMarketplace",
        ] {
            for method in ["POST", "DELETE"] {
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri("/api/marketplace")
                            .header("X-Sandstorm-Permissions", permissions)
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::FORBIDDEN);
            }
        }
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/marketplace")
                    .header("X-Sandstorm-Permissions", "read")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let data: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(data, json!({"connected":true,"canManage":false}));
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/marketplace")
                    .header("X-Sandstorm-Permissions", "manageMarketplace")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/marketplace")
                    .header("X-Sandstorm-Permissions", "manageMarketplace")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let data: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(data, json!({"connected":false,"canManage":true}));
    }
}
