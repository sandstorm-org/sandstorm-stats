use crate::{
    fingerprint,
    model::{Report, MAX_REPORT_BYTES, WINDOWS},
};
use chrono::{DateTime, Duration, Months, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

pub struct Database {
    pub(crate) conn: Connection,
}

#[derive(Debug)]
pub enum Error {
    Invalid(String),
    Conflict,
    Sql(rusqlite::Error),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::Conflict => f.write_str("requestId already belongs to a different report"),
            Self::Sql(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sql(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestResult {
    pub request_id: String,
    pub duplicate: bool,
    pub generated_request_id: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct ReconcileResult {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub matches: bool,
    pub rebuilt: bool,
    pub differences: std::collections::BTreeMap<String, i64>,
}

pub const PRUNE_BATCH: usize = 256;

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}

fn parse_report(payload: &str) -> Result<(Value, Report), Error> {
    let value: Value = serde_json::from_str(payload)
        .map_err(|e| Error::Invalid(format!("invalid report: {e}")))?;
    let report: Report = serde_json::from_value(value.clone())
        .map_err(|e| Error::Invalid(format!("invalid report: {e}")))?;
    Ok((value, report))
}

// Prefixes are internal constants: "" for live tables or "temp.rebuild_" for staging.
// Never pass request data as a SQL identifier.
fn create_rollups(conn: &Connection, prefix: &str) -> Result<(), Error> {
    conn.execute_batch(&include_str!("rollups.sql").replace("$prefix", prefix))?;
    Ok(())
}

fn store_report(
    conn: &Connection,
    original: &Value,
    report: &Report,
    payload: &str,
    received_at: DateTime<Utc>,
) -> Result<(), Error> {
    let expires_at = received_at
        .checked_add_months(Months::new(6))
        .ok_or_else(|| Error::Invalid("receipt time out of range".into()))?;
    conn.execute(
        "INSERT INTO reports
        (request_id,report_day,timestamp,received_at,fingerprint_version,fingerprint,sandstorm_build,update_channel)
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            report.request_id,
            report.timestamp.date_naive().to_string(),
            report.timestamp.timestamp_millis(),
            received_at.timestamp_millis(),
            fingerprint::VERSION,
            fingerprint::fingerprint(original, report),
            report.sandstorm_build,
            report.update_channel,
        ],
    )?;
    conn.execute(
        "INSERT INTO raw_reports(report_id,expires_at,payload) VALUES (?1,?2,?3)",
        params![
            conn.last_insert_rowid(),
            expires_at.timestamp_millis(),
            payload
        ],
    )?;
    add_rollups(conn, report, "")
}

fn add_rollups(conn: &Connection, report: &Report, prefix: &str) -> Result<(), Error> {
    let day = report.timestamp.date_naive().to_string();
    let mut app_statement = conn.prepare_cached(&format!(
        "INSERT INTO {prefix}apps
            (day, window, app_id, reports, grains, owners, shared, demos, deleted, demoed)
        VALUES (?1,?2,?3,1,?4,?5,?6,?7,?8,?9)
                    ON CONFLICT(day,window,app_id) DO UPDATE SET reports=reports+1,
                    grains=grains+excluded.grains, owners=owners+excluded.owners,
                    shared=shared+excluded.shared, demos=demos+excluded.demos,
                    deleted=deleted+excluded.deleted, demoed=demoed+excluded.demoed"
    ))?;
    let mut total_statement = conn.prepare_cached(&format!(
        "INSERT INTO {prefix}totals
            (day, window, reports, users, grains, demos, app_demos)
        VALUES (?1,?2,1,?3,?4,?5,?6)
                ON CONFLICT(day,window) DO UPDATE SET reports=reports+1,
                users=users+excluded.users, grains=grains+excluded.grains,
                demos=demos+excluded.demos, app_demos=app_demos+excluded.app_demos"
    ))?;
    for (window, s) in WINDOWS.iter().zip(report.snapshots()) {
        total_statement.execute(params![
            day,
            window,
            s.active_users as i64,
            s.active_grains as i64,
            s.demo_users as i64,
            s.app_demo_users as i64
        ])?;
        for (app_id, a) in &s.apps {
            app_statement.execute(params![
                day,
                window,
                app_id,
                a.grains as i64,
                a.owners as i64,
                a.shared_users as i64,
                a.app_demo_users as i64,
                a.deleted as i64,
                a.demoed as i64
            ])?;
        }
    }
    Ok(())
}

fn upgrade_reports(tx: &Connection, version: i64) -> Result<(), Error> {
    tx.execute_batch(
        &include_str!("reports.sql").replace("CREATE TABLE reports", "CREATE TABLE new_reports"),
    )?;
    let columns = "id,request_id,report_day,timestamp,received_at,fingerprint_version,fingerprint";
    let version_columns = if version == 4 {
        ",sandstorm_build,update_channel"
    } else {
        ""
    };
    tx.execute_batch(&format!(
        "INSERT INTO new_reports ({columns}{version_columns})
         SELECT {columns}{version_columns} FROM reports;"
    ))?;
    // Refresh hashes where the original payload is still available. Expired
    // rows retain their request IDs and reject reuse of those IDs.
    {
        let mut payloads = tx.prepare(
            "SELECT r.id,r.request_id,p.payload FROM reports r
             JOIN raw_reports p ON p.report_id=r.id",
        )?;
        let mut update =
            tx.prepare("UPDATE new_reports SET fingerprint_version=?1,fingerprint=?2 WHERE id=?3")?;
        let mut rows = payloads.query([])?;
        while let Some(row) = rows.next()? {
            let (original, mut report) = parse_report(&row.get::<_, String>(2)?)?;
            report.request_id = Some(row.get(1)?);
            update.execute(params![
                fingerprint::VERSION,
                fingerprint::fingerprint(&original, &report),
                row.get::<_, i64>(0)?
            ])?;
        }
    }
    tx.execute_batch(
        "DROP TABLE reports;
         ALTER TABLE new_reports RENAME TO reports;
         DROP TABLE reporting_servers;",
    )?;
    Ok(())
}

impl Database {
    pub fn open(path: &str) -> Result<Self, Error> {
        let mut conn = Connection::open(path)?;
        const SCHEMA_VERSION: i64 = 5;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", false)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            3 | 4 => upgrade_reports(&tx, version)?,
            SCHEMA_VERSION => {}
            0 => {
                let empty: bool =
                    tx.query_row("SELECT NOT EXISTS (SELECT 1 FROM sqlite_schema)", [], |r| {
                        r.get(0)
                    })?;
                if !empty {
                    return Err(Error::Invalid(
                        "cannot initialize a nonempty unversioned database".into(),
                    ));
                }
                tx.execute_batch(include_str!("reports.sql"))?;
                tx.execute_batch(include_str!("schema.sql"))?;
                create_rollups(&tx, "")?;
                tx.execute_batch(include_str!("marketplace.sql"))?;
            }
            _ => {
                return Err(Error::Invalid(format!(
                    "unsupported database schema {version}; expected {SCHEMA_VERSION}"
                )))
            }
        }
        if version < SCHEMA_VERSION {
            tx.execute_batch("CREATE INDEX reports_day ON reports(report_day)")?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;
                            PRAGMA secure_delete=ON;",
        )?;
        Ok(Self { conn })
    }

    pub fn ingest(&mut self, report: Report) -> Result<IngestResult, Error> {
        self.ingest_json(&serde_json::to_string(&report).expect("report serialization"))
    }

    pub fn ingest_json(&mut self, payload: &str) -> Result<IngestResult, Error> {
        self.ingest_at(payload, Utc::now())
    }

    pub fn ingest_at(
        &mut self,
        payload: &str,
        received_at: DateTime<Utc>,
    ) -> Result<IngestResult, Error> {
        if payload.len() > MAX_REPORT_BYTES {
            return Err(Error::Invalid("report exceeds 1 MiB".into()));
        }
        let (original, mut report) = parse_report(payload)?;
        report.validate().map_err(Error::Invalid)?;
        let generated = report.request_id.is_none();
        let id = report
            .request_id
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous: Option<(i64, Vec<u8>)> = tx
            .query_row(
                "SELECT fingerprint_version,fingerprint FROM reports WHERE request_id=?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((version, hash)) = previous {
            if version != fingerprint::VERSION
                || hash != fingerprint::fingerprint(&original, &report)
            {
                return Err(Error::Conflict);
            }
            return Ok(IngestResult {
                request_id: id,
                duplicate: true,
                generated_request_id: false,
            });
        }
        store_report(&tx, &original, &report, payload, received_at)?;
        tx.commit()?;
        Ok(IngestResult {
            request_id: id,
            duplicate: false,
            generated_request_id: generated,
        })
    }

    /// Delete one bounded batch. The server releases its mutex between calls.
    pub fn prune_raw_batch(&mut self, now: DateTime<Utc>) -> Result<usize, Error> {
        Ok(self.conn.execute(
            "DELETE FROM raw_reports WHERE report_id IN
            (SELECT report_id FROM raw_reports WHERE expires_at<=?1 ORDER BY expires_at LIMIT ?2)",
            params![now.timestamp_millis(), PRUNE_BATCH as i64],
        )?)
    }

    /// Complete cleanup for an explicit administrative invocation.
    pub fn prune_raw(&mut self, now: DateTime<Utc>) -> Result<usize, Error> {
        let mut total = 0;
        loop {
            let deleted = self.prune_raw_batch(now)?;
            total += deleted;
            if deleted < PRUNE_BATCH {
                return Ok(total);
            }
        }
    }

    /// Check or replace derived rows, but never replace history from incomplete raw data.
    pub fn reconcile(
        &mut self,
        from: NaiveDate,
        to: NaiveDate,
        apply: bool,
    ) -> Result<ReconcileResult, Error> {
        validate_range("daily", from, to)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let bounds = [from.to_string(), to.to_string()];
        let missing: i64 = tx.query_row(
            "SELECT COUNT(*) FROM reports r LEFT JOIN raw_reports p ON p.report_id=r.id
            WHERE r.report_day BETWEEN ?1 AND ?2 AND p.report_id IS NULL",
            params![bounds[0], bounds[1]],
            |r| r.get(0),
        )?;
        if missing > 0 {
            return Err(Error::Invalid(format!("cannot rebuild or reconcile: {missing} raw payloads are unavailable in this date range")));
        }
        // Stage complete replacement rows first. Live history is untouched until
        // every payload passes the ledger checks below.
        create_rollups(&tx, "temp.rebuild_")?;
        {
            let mut stmt = tx.prepare(
                "SELECT r.request_id,r.fingerprint_version,r.fingerprint,p.payload,r.report_day,r.timestamp
                FROM reports r JOIN raw_reports p ON p.report_id=r.id
                WHERE r.report_day BETWEEN ?1 AND ?2 ORDER BY r.id",
            )?;
            let mut rows = stmt.query(params![bounds[0], bounds[1]])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let version: i64 = row.get(1)?;
                let hash: Vec<u8> = row.get(2)?;
                let payload: String = row.get(3)?;
                let (original, mut report) = parse_report(&payload)?;
                if report
                    .request_id
                    .as_ref()
                    .is_some_and(|raw_id| raw_id != &id)
                {
                    return Err(Error::Invalid(
                        "stored payload request ID disagrees with ledger".into(),
                    ));
                }
                report.request_id = Some(id);
                report.validate().map_err(Error::Invalid)?;
                if report.timestamp.date_naive().to_string() != row.get::<_, String>(4)?
                    || report.timestamp.timestamp_millis() != row.get::<_, i64>(5)?
                {
                    return Err(Error::Invalid(
                        "stored payload metadata disagrees with ledger".into(),
                    ));
                }
                if version != fingerprint::VERSION
                    || fingerprint::fingerprint(&original, &report) != hash
                {
                    return Err(Error::Invalid(
                        "stored payload does not match its ledger fingerprint".into(),
                    ));
                }
                add_rollups(&tx, &report, "temp.rebuild_")?;
            }
        }
        let mut differences = std::collections::BTreeMap::new();
        for table in ["totals", "apps"] {
            let current = format!("SELECT * FROM main.{table} WHERE day BETWEEN ?1 AND ?2");
            let rebuilt = format!("SELECT * FROM temp.rebuild_{table}");
            // Count rows present on either side but not the other. A changed row
            // contributes two differences (old and rebuilt), not one changed field.
            let count: i64 = tx.query_row(
                &format!(
                    "SELECT
                (SELECT COUNT(*) FROM ({current} EXCEPT {rebuilt})) +
                (SELECT COUNT(*) FROM ({rebuilt} EXCEPT {current}))"
                ),
                params![bounds[0], bounds[1]],
                |r| r.get(0),
            )?;
            differences.insert(table.into(), count);
            if apply {
                tx.execute(
                    &format!("DELETE FROM main.{table} WHERE day BETWEEN ?1 AND ?2"),
                    params![bounds[0], bounds[1]],
                )?;
                tx.execute(
                    &format!("INSERT INTO main.{table} SELECT * FROM temp.rebuild_{table}"),
                    [],
                )?;
            }
            tx.execute_batch(&format!("DROP TABLE temp.rebuild_{table}"))?;
        }
        let matches = differences.values().all(|&n| n == 0);
        tx.commit()?;
        Ok(ReconcileResult {
            from,
            to,
            matches,
            rebuilt: apply,
            differences,
        })
    }

    pub fn aggregate(&self, window: &str, from: NaiveDate, to: NaiveDate) -> Result<Value, Error> {
        validate_range(window, from, to)?;
        let mut stmt = self.conn.prepare(
            "SELECT day,reports,users,grains,demos,app_demos FROM totals
             WHERE day BETWEEN ?1 AND ?2 AND window=?3 ORDER BY day",
        )?;
        let rows = stmt
            .query_map(params![from.to_string(), to.to_string(), window], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    json!({
                        "reports": r.get::<_, i64>(1)?,
                        "activeUsers": r.get::<_, i64>(2)?,
                        "activeGrains": r.get::<_, i64>(3)?,
                        "demoUsers": r.get::<_, i64>(4)?,
                        "appDemoUsers": r.get::<_, i64>(5)?,
                    }),
                ))
            })?
            .collect::<Result<std::collections::BTreeMap<_, _>, _>>()?;
        let mut series = Vec::new();
        let mut day = from;
        while day <= to {
            // No report is missing data, not measured zero activity.
            series.push(json!({"date":day.to_string(), "stats":rows.get(&day.to_string())}));
            day += Duration::days(1);
        }
        Ok(json!({"version":1,"window":window,"from":from,"to":to,"series":series}))
    }

    pub fn versions(&self, date: NaiveDate) -> Result<Value, Error> {
        validate_range("daily", date, date)?;
        let mut stmt = self.conn.prepare(
            "SELECT sandstorm_build, update_channel, COUNT(*) AS reports
             FROM reports WHERE report_day=?1 GROUP BY sandstorm_build, update_channel
             ORDER BY reports DESC, sandstorm_build, update_channel",
        )?;
        let groups = stmt
            .query_map([date.to_string()], |r| {
                Ok(json!({
                    "sandstormBuild": r.get::<_, Option<u32>>(0)?,
                    "updateChannel": r.get::<_, Option<String>>(1)?,
                    "reports": r.get::<_, i64>(2)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"date": date, "versions": groups}))
    }

    pub fn apps(&self, window: &str, date: NaiveDate) -> Result<Value, Error> {
        validate_range(window, date, date)?;
        let mut stmt = self.conn.prepare(
            "SELECT app_id,reports,grains,owners,shared,demos,deleted,demoed
            FROM apps WHERE day=?1 AND window=?2 ORDER BY grains DESC,app_id LIMIT 1001",
        )?;
        let mut apps = stmt
            .query_map(params![date.to_string(), window], |r| {
                Ok(json!({
                    "appId": r.get::<_, String>(0)?,
                    "reports": r.get::<_, i64>(1)?,
                    "grains": r.get::<_, i64>(2)?,
                    "owners": r.get::<_, i64>(3)?,
                    "sharedUsers": r.get::<_, i64>(4)?,
                    "appDemoUsers": r.get::<_, i64>(5)?,
                    "deleted": r.get::<_, i64>(6)?,
                    "demoed": r.get::<_, i64>(7)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let truncated = apps.len() > 1000;
        apps.truncate(1000);
        let names = self.marketplace_names()?;
        for app in &mut apps {
            if let Some(name) = app["appId"].as_str().and_then(|id| names.get(id)) {
                app["name"] = json!(name);
            }
        }
        Ok(
            json!({"version":1,"window":window,"date":date,"apps":apps,"truncated":truncated,"namesResolved":!names.is_empty()}),
        )
    }
}

pub fn validate_range(window: &str, from: NaiveDate, to: NaiveDate) -> Result<(), Error> {
    if !WINDOWS.contains(&window) {
        return Err(Error::Invalid(
            "window must be daily, weekly, monthly, or forever".into(),
        ));
    }
    if from > to || (to - from).num_days() > 365 {
        return Err(Error::Invalid(
            "date range must be ordered and at most 366 days inclusive".into(),
        ));
    }
    if from < NaiveDate::from_ymd_opt(1970, 1, 1).unwrap() || to > Utc::now().date_naive() {
        return Err(Error::Invalid(
            "dates must be between 1970 and today (UTC)".into(),
        ));
    }
    Ok(())
}
