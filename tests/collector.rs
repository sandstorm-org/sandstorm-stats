use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use chrono::NaiveDate;
use sandstorm_stats::{
    app,
    db::{Database, Error},
    model::Report,
};
use serde_json::{json, Value};
use tower::ServiceExt;

fn report(id: Option<&str>) -> Report {
    let snapshot = json!({"activeUsers":3,"activeGrains":7,"demoUsers":1,"appDemoUsers":2,
        "apps":{"app-a":{"grains":7,"owners":3},"undefined":{"deleted":2}}});
    serde_json::from_value(json!({"requestId":id,"timestamp":"2026-01-02T10:00:00Z",
        "daily":snapshot,"weekly":snapshot,"monthly":snapshot,"forever":snapshot,
        "plans":{"paid":1},"totalCharges":{"usd":500},"serverAge":100,"computeTime":20}))
    .unwrap()
}
fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()
}
fn totals(db: &Database) -> Value {
    db.aggregate("daily", date(), date()).unwrap()["series"][0]["stats"].clone()
}

#[test]
fn retries_are_idempotent_and_conflicts_do_not_mutate_totals() {
    let mut db = Database::open(":memory:").unwrap();
    assert!(!db.ingest(report(Some("r1"))).unwrap().duplicate);
    assert!(db.ingest(report(Some("r1"))).unwrap().duplicate);
    let mut changed = report(Some("r1"));
    changed.daily.active_users = 100;
    assert!(matches!(db.ingest(changed), Err(Error::Conflict)));
    assert_eq!(totals(&db)["activeUsers"], 3);
    assert_eq!(totals(&db)["reports"], 1);
    assert_eq!(db.apps("daily", date()).unwrap()["apps"][0]["grains"], 7);
}
#[test]
fn absent_ids_are_unique_and_all_windows_roll_up_independently() {
    let mut db = Database::open(":memory:").unwrap();
    let a = db.ingest(report(None)).unwrap();
    let b = db.ingest(report(None)).unwrap();
    assert_ne!(a.request_id, b.request_id);
    assert!(a.generated_request_id);
    let mut third = report(Some("r3"));
    third.monthly.active_users = 30;
    db.ingest(third).unwrap();
    assert_eq!(totals(&db)["activeUsers"], 9);
    assert_eq!(
        db.aggregate("monthly", date(), date()).unwrap()["series"][0]["stats"]["activeUsers"],
        36
    );
    assert_eq!(db.apps("daily", date()).unwrap()["apps"][0]["owners"], 9);
}
#[test]
fn server_ids_count_distinct_servers_per_day_without_changing_deduplication() {
    let mut db = Database::open(":memory:").unwrap();
    let mut first = report(Some("first"));
    first.server_id = Some("server-one".into());
    db.ingest(first.clone()).unwrap();
    assert!(db.ingest(first.clone()).unwrap().duplicate);
    let mut second = first.clone();
    second.request_id = Some("second".into());
    db.ingest(second).unwrap();
    db.ingest(report(Some("anonymous"))).unwrap();
    assert_eq!(totals(&db)["reports"], 3);
    assert_eq!(totals(&db)["reportingServers"], 1);
    assert_eq!(totals(&db)["reportsWithoutServerId"], 1);
    assert_eq!(totals(&db)["activeUsers"], 9);
    let mut other = first.clone();
    other.request_id = Some("other".into());
    other.server_id = Some("server-two".into());
    db.ingest(other).unwrap();
    assert_eq!(totals(&db)["reportingServers"], 2);
    let mut next_day = first.clone();
    next_day.request_id = Some("next-day".into());
    next_day.timestamp += chrono::Duration::days(1);
    db.ingest(next_day).unwrap();
    let series = db
        .aggregate("monthly", date(), date().succ_opt().unwrap())
        .unwrap();
    assert_eq!(series["series"][0]["stats"]["reportingServers"], 2);
    assert_eq!(series["series"][1]["stats"]["reportingServers"], 1);
    assert!(!series.to_string().contains("server-one"));
    assert!(!db
        .apps("daily", date())
        .unwrap()
        .to_string()
        .contains("server-one"));
    first.server_id = Some("changed".into());
    assert!(matches!(db.ingest(first), Err(Error::Conflict)));
    assert_eq!(totals(&db)["reportingServers"], 2);
}

#[test]
fn optional_server_ids_preserve_legacy_retries_and_validate_input() {
    let mut db = Database::open(":memory:").unwrap();
    let legacy = report(Some("legacy"));
    let json = serde_json::to_value(&legacy).unwrap();
    assert!(json.get("serverId").is_none());
    db.ingest(legacy).unwrap();
    let mut explicit_null = json;
    explicit_null["serverId"] = Value::Null;
    assert!(
        db.ingest(serde_json::from_value(explicit_null).unwrap())
            .unwrap()
            .duplicate
    );
    assert_eq!(totals(&db)["reportingServers"], 0);
    assert_eq!(totals(&db)["reportsWithoutServerId"], 1);
    for invalid in [
        "".to_string(),
        "a".repeat(129),
        "with space".into(),
        "☃".into(),
    ] {
        let mut r = report(Some("invalid"));
        r.server_id = Some(invalid);
        assert!(matches!(db.ingest(r), Err(Error::Invalid(_))));
    }
    assert_eq!(totals(&db)["reports"], 1);
}

#[test]
fn bad_reports_leave_no_partial_writes_and_gaps_stay_null() {
    let mut db = Database::open(":memory:").unwrap();
    let mut invalid = report(Some("invalid"));
    invalid.monthly.active_users = 1_000_000_001;
    assert!(matches!(db.ingest(invalid), Err(Error::Invalid(_))));
    assert!(totals(&db).is_null());
    db.ingest(report(Some("good"))).unwrap();
    let days = db
        .aggregate("daily", date().pred_opt().unwrap(), date())
        .unwrap();
    assert!(days["series"][0]["stats"].is_null());
    assert_eq!(days["series"][1]["stats"]["reports"], 1);
    assert!(db.aggregate("bad", date(), date()).is_err());
    assert!(db
        .aggregate("daily", date(), date().pred_opt().unwrap())
        .is_err());
    assert!(db
        .aggregate("daily", date(), date() + chrono::Duration::days(366))
        .is_err());
    let text = days.to_string();
    assert!(!text.contains("paid"));
    assert!(!text.contains("usd"));
    assert!(!text.contains("good"));
}
#[test]
fn survives_reopen_and_utc_dates_are_normalized() {
    let path = std::env::temp_dir().join(format!("stats-{}.sqlite3", uuid::Uuid::new_v4()));
    {
        let mut db = Database::open(path.to_str().unwrap()).unwrap();
        let mut r = report(Some("persist"));
        r.server_id = Some("persistent-server".into());
        r.timestamp = chrono::DateTime::parse_from_rfc3339("2026-01-01T23:00:00-11:00")
            .unwrap()
            .into();
        db.ingest(r).unwrap();
    }
    {
        let db = Database::open(path.to_str().unwrap()).unwrap();
        assert_eq!(totals(&db)["reports"], 1);
        assert_eq!(totals(&db)["reportingServers"], 1);
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let payload: String = conn
            .query_row(
                "SELECT payload FROM reports JOIN raw_reports ON report_id=reports.id WHERE request_id='persist'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&payload).unwrap()["serverId"],
            "persistent-server"
        );
    }
    std::fs::remove_file(path).unwrap();
}
async fn request(
    router: axum::Router,
    method: &str,
    path: &str,
    permissions: &str,
    body: String,
) -> (StatusCode, Value) {
    let response = router
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("X-Sandstorm-Permissions", permissions)
                .header("Content-Type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}
#[tokio::test]
async fn ingestion_rejects_browser_simple_content_types() {
    let router = app(Database::open(":memory:").unwrap(), "web");
    for content_type in [
        None,
        Some("text/plain"),
        Some("application/x-www-form-urlencoded"),
        Some("multipart/form-data; boundary=x"),
        Some("application/jsonp"),
    ] {
        let mut request = Request::builder()
            .method("POST")
            .uri("/data")
            .header("X-Sandstorm-Permissions", "submit");
        if let Some(value) = content_type {
            request = request.header("Content-Type", value);
        }
        let response = router
            .clone()
            .oneshot(
                request
                    .body(Body::from(
                        serde_json::to_string(&report(Some("csrf"))).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    }
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/data")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/data")
                .header("X-Sandstorm-Permissions", "submit")
                .header("Content-Type", "application/json; charset=utf-8")
                .body(Body::from(
                    serde_json::to_string(&report(Some("csrf"))).unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn permissions_are_enforced_on_both_read_and_write_paths() {
    let router = app(Database::open(":memory:").unwrap(), "web");
    let body = serde_json::to_string(&report(Some("http"))).unwrap();
    for permission in ["", "read", "submitter", "not-submit"] {
        assert_eq!(
            request(router.clone(), "POST", "/data", permission, body.clone())
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        request(router.clone(), "POST", "/data", "submit", body.clone())
            .await
            .0,
        StatusCode::CREATED
    );
    assert_eq!(
        request(router.clone(), "POST", "/data", "submit", body)
            .await
            .0,
        StatusCode::OK
    );
    for path in ["/api/v1/aggregate", "/api/v1/apps"] {
        assert_eq!(
            request(router.clone(), "GET", path, "submit", String::new())
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request(router.clone(), "GET", path, "read", String::new())
                .await
                .0,
            StatusCode::OK
        );
    }
    assert_eq!(
        request(router.clone(), "POST", "/data", "submit", "{}".into())
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(
            router.clone(),
            "POST",
            "/data",
            "submit",
            "x".repeat(1024 * 1024 + 1)
        )
        .await
        .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        request(
            router,
            "GET",
            "/api/v1/aggregate?window=invalid",
            "read",
            String::new()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[test]
#[ignore = "manual scale check: 5,000 reports/day for 30 days"]
fn scale_check() {
    let path = std::env::temp_dir().join(format!("stats-scale-{}.sqlite3", uuid::Uuid::new_v4()));
    let start = std::time::Instant::now();
    let mut db = Database::open(path.to_str().unwrap()).unwrap();
    for day in 0..30 {
        for i in 0..5000 {
            let mut r = report(Some(&format!("{day}-{i}")));
            r.timestamp += chrono::Duration::days(day);
            db.ingest(r).unwrap();
        }
    }
    let ingestion = start.elapsed();
    let start = std::time::Instant::now();
    let result = db
        .aggregate("daily", date(), date() + chrono::Duration::days(29))
        .unwrap();
    assert_eq!(result["series"].as_array().unwrap().len(), 30);
    assert_eq!(result["series"][29]["stats"]["reports"], 5000);
    eprintln!(
        "150,000 reports: ingest {ingestion:?}, aggregate {:?}",
        start.elapsed()
    );
    drop(db);
    eprintln!(
        "database size: {} bytes",
        std::fs::metadata(&path).unwrap().len()
    );
    std::fs::remove_file(path).unwrap();
}

fn instant(s: &str) -> chrono::DateTime<chrono::Utc> {
    s.parse().unwrap()
}

#[test]
fn retention_preserves_ledger_and_history_and_guards_rebuild() {
    let mut db = Database::open(":memory:").unwrap();
    let payload = serde_json::to_string(&report(Some("retained"))).unwrap();
    db.ingest_at(&payload, instant("2025-08-31T12:00:00Z"))
        .unwrap();
    assert_eq!(db.prune_raw(instant("2026-02-28T11:59:59Z")).unwrap(), 0);
    assert!(db.reconcile(date(), date(), false).unwrap().matches);
    assert_eq!(db.prune_raw(instant("2026-02-28T12:00:00Z")).unwrap(), 1);
    assert!(db.ingest_json(&payload).unwrap().duplicate);
    let mut changed = report(Some("retained"));
    changed.daily.active_users = 9;
    assert!(matches!(db.ingest(changed), Err(Error::Conflict)));
    assert!(db.reconcile(date(), date(), true).is_err());
    assert_eq!(totals(&db)["activeUsers"], 3);
}

#[test]
fn raw_fields_are_preserved_and_rebuild_repairs_only_complete_history() {
    let path = std::env::temp_dir().join(format!("stats-rebuild-{}.sqlite3", uuid::Uuid::new_v4()));
    let mut db = Database::open(path.to_str().unwrap()).unwrap();
    let mut payload = serde_json::to_value(report(None)).unwrap();
    payload["futureField"] = json!({"nested":12});
    payload["daily"]["futureCounter"] = json!(7);
    let original = serde_json::to_string_pretty(&payload).unwrap();
    let id = db.ingest_json(&original).unwrap().request_id.clone();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let stored: String = conn
        .query_row("SELECT payload FROM raw_reports", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, original);
    payload["requestId"] = json!(id);
    assert!(db.ingest_json(&payload.to_string()).unwrap().duplicate);
    payload["daily"]["futureCounter"] = json!(8);
    assert!(matches!(
        db.ingest_json(&payload.to_string()),
        Err(Error::Conflict)
    ));
    conn.execute("UPDATE totals SET users=99", []).unwrap();
    assert!(!db.reconcile(date(), date(), false).unwrap().matches);
    db.reconcile(date(), date(), true).unwrap();
    assert_eq!(totals(&db)["activeUsers"], 3);
    assert!(db.reconcile(date(), date(), false).unwrap().matches);
    assert!(conn.execute("UPDATE totals SET users=-1", []).is_err());
    assert!(conn.execute("UPDATE totals SET users='bad'", []).is_err());
    conn.execute("UPDATE raw_reports SET payload='{}'", [])
        .unwrap();
    assert!(db.reconcile(date(), date(), true).is_err());
    assert_eq!(totals(&db)["activeUsers"], 3);
    drop(conn);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn legacy_migration_rebuilds_before_pruning_and_preserves_retry_rules() {
    let path = std::env::temp_dir().join(format!("stats-migrate-{}.sqlite3", uuid::Uuid::new_v4()));
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE reports(request_id TEXT PRIMARY KEY,received_at TEXT,payload TEXT);",
    )
    .unwrap();
    let payload = serde_json::to_string(&report(Some("legacy"))).unwrap();
    conn.execute(
        "INSERT INTO reports VALUES('legacy','2026-01-02T12:00:00Z',?1)",
        [&payload],
    )
    .unwrap();
    let mut db = Database::open(path.to_str().unwrap()).unwrap();
    db.prune_raw(instant("2026-11-01T00:00:00Z")).unwrap();
    assert_eq!(totals(&db)["activeUsers"], 3);
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM raw_reports", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
    let mut retry: Value = serde_json::from_str(&payload).unwrap();
    retry["unknown"] = json!(true);
    assert!(db.ingest_json(&retry.to_string()).unwrap().duplicate);
    drop(db);
    conn.pragma_update(None, "user_version", 999).unwrap();
    assert!(Database::open(path.to_str().unwrap()).is_err());
    drop(conn);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn invalid_legacy_payload_rolls_back_entire_migration() {
    let path = std::env::temp_dir().join(format!("stats-invalid-{}.sqlite3", uuid::Uuid::new_v4()));
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE reports(request_id TEXT PRIMARY KEY,received_at TEXT,payload TEXT);
        INSERT INTO reports VALUES('broken','2026-01-02T12:00:00Z','{}');",
    )
    .unwrap();
    assert!(Database::open(path.to_str().unwrap()).is_err());
    let payload: String = conn
        .query_row("SELECT payload FROM reports", [], |r| r.get(0))
        .unwrap();
    assert_eq!(payload, "{}");
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 0);
    drop(conn);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn overload_is_rejected_before_unbounded_database_work() {
    let path = std::env::temp_dir().join(format!("stats-busy-{}.sqlite3", uuid::Uuid::new_v4()));
    let router = app(Database::open(path.to_str().unwrap()).unwrap(), "web");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut workers = Vec::new();
    for n in 0..16 {
        let router = router.clone();
        workers.push(tokio::spawn(async move {
            request(
                router,
                "POST",
                "/data",
                "submit",
                serde_json::to_string(&report(Some(&format!("busy-{n}")))).unwrap(),
            )
            .await
            .0
        }));
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(
        request(router.clone(), "POST", "/data", "submit", "{}".into())
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        request(router.clone(), "GET", "/api/access", "", String::new())
            .await
            .0,
        StatusCode::OK
    );
    conn.execute_batch("ROLLBACK").unwrap();
    for worker in workers {
        assert_eq!(worker.await.unwrap(), StatusCode::CREATED);
    }
    assert_eq!(
        request(router.clone(), "GET", "/api/access", "", String::new())
            .await
            .0,
        StatusCode::OK
    );
    drop(conn);
    drop(router);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn cleanup_is_explicit_and_bounded_and_migration_removes_unused_indexes() {
    let path = std::env::temp_dir().join(format!("stats-batches-{}.sqlite3", uuid::Uuid::new_v4()));
    let mut db = Database::open(path.to_str().unwrap()).unwrap();
    for n in 0..513 {
        db.ingest_at(
            &serde_json::to_string(&report(Some(&format!("batch-{n}")))).unwrap(),
            instant("2025-01-01T00:00:00Z"),
        )
        .unwrap();
    }
    drop(db);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE INDEX reports_received_at ON reports(received_at);
        CREATE INDEX reports_server_day ON reports(server_id,report_day); DROP TABLE marketplace; PRAGMA user_version=1;",
    )
    .unwrap();
    let mut db = Database::open(path.to_str().unwrap()).unwrap();
    let count = || {
        conn.query_row("SELECT COUNT(*) FROM raw_reports", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(count(), 513); // Opening/migrating doesn't prune.
    let indexes:i64=conn.query_row("SELECT COUNT(*) FROM sqlite_schema WHERE name IN ('reports_received_at','reports_server_day')",[],|r|r.get(0)).unwrap();
    assert_eq!(indexes, 0);
    assert_eq!(
        db.prune_raw_batch(instant("2026-11-01T00:00:00Z")).unwrap(),
        256
    );
    assert_eq!(count(), 257);
    assert_eq!(totals(&db)["reports"], 513);
    assert_eq!(db.prune_raw(instant("2026-11-01T00:00:00Z")).unwrap(), 257);
    assert_eq!(count(), 0);
    drop(db);
    drop(conn);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn control_characters_in_app_ids_are_validation_errors() {
    let mut db = Database::open(":memory:").unwrap();
    for id in ["\0app", "app\n", "app\u{0085}"] {
        let mut r = report(Some("bad-app"));
        r.daily.apps.insert(id.into(), Default::default());
        assert!(matches!(db.ingest(r), Err(Error::Invalid(_))));
    }
    assert!(totals(&db).is_null());
}

#[test]
fn stricter_new_app_ids_do_not_break_previously_accepted_reports() {
    let path = std::env::temp_dir().join(format!("stats-old-ids-{}.sqlite3", uuid::Uuid::new_v4()));
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE reports(request_id TEXT PRIMARY KEY,received_at TEXT,payload TEXT)",
    )
    .unwrap();
    let mut r = report(Some("old-control"));
    r.daily.apps.insert("app\t".into(), Default::default());
    let payload = serde_json::to_string(&r).unwrap();
    conn.execute(
        "INSERT INTO reports VALUES('old-control','2026-01-02T12:00:00Z',?1)",
        [&payload],
    )
    .unwrap();
    let mut db = Database::open(path.to_str().unwrap()).unwrap();
    assert!(db.ingest_json(&payload).unwrap().duplicate);
    assert!(db.reconcile(date(), date(), false).unwrap().matches);
    r.request_id = Some("new-control".into());
    assert!(matches!(db.ingest(r), Err(Error::Invalid(_))));
    drop(db);
    drop(conn);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn marketplace_migration_and_names_preserve_report_identity() {
    let path = std::env::temp_dir().join(format!(
        "stats-marketplace-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let mut db = Database::open(path.to_str().unwrap()).unwrap();
    db.ingest(report(Some("marketplace-migration"))).unwrap();
    let original = db.apps("daily", date()).unwrap();
    drop(db);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE marketplace; PRAGMA user_version=2;")
        .unwrap();
    let db = Database::open(path.to_str().unwrap()).unwrap();
    assert_eq!(db.apps("daily", date()).unwrap(), original);
    conn.execute(
        "INSERT INTO marketplace(id,cap,names) VALUES(1,'secret',?1)",
        [json!({"app-a":"Example App"}).to_string()],
    )
    .unwrap();
    let named = db.apps("daily", date()).unwrap();
    assert_eq!(named["apps"][0]["appId"], "app-a");
    assert_eq!(named["apps"][0]["name"], "Example App");
    assert_eq!(named["apps"][0]["grains"], 7);
    assert!(named["apps"][1].get("name").is_none());
    drop(db);
    let db = Database::open(path.to_str().unwrap()).unwrap();
    assert_eq!(db.apps("daily", date()).unwrap(), named);
    conn.execute("DELETE FROM marketplace", []).unwrap();
    assert_eq!(db.apps("daily", date()).unwrap(), original);
    drop(db);
    drop(conn);
    std::fs::remove_file(path).unwrap();
}
