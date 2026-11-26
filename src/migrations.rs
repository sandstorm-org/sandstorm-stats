use crate::db::{create_rollups, parse_report, store_report, Error};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, TransactionBehavior};

pub const VERSION: i64 = 3;

pub fn migrate(conn: &mut Connection, version: i64) -> Result<(), Error> {
    if version == VERSION {
        return Ok(());
    }
    if version == 1 || version == 2 {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "DROP INDEX IF EXISTS reports_received_at; DROP INDEX IF EXISTS reports_server_day;",
        )?;
        tx.execute_batch(include_str!("marketplace.sql"))?;
        tx.pragma_update(None, "user_version", VERSION)?;
        tx.commit()?;
        return Ok(());
    }
    if version != 0 {
        return Err(Error::Invalid("unsupported database schema".into()));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let legacy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='reports')",
        [],
        |r| r.get(0),
    )?;
    if legacy {
        tx.execute_batch(
            "ALTER TABLE reports RENAME TO legacy_reports;
            DROP TABLE IF EXISTS totals; DROP TABLE IF EXISTS apps;
            DROP TABLE IF EXISTS reporting_servers;",
        )?;
    }
    tx.execute_batch(include_str!("schema.sql"))?;
    tx.execute_batch(include_str!("marketplace.sql"))?;
    create_rollups(&tx, "")?;
    if legacy {
        {
            let mut stmt =
                tx.prepare("SELECT request_id,received_at,payload FROM legacy_reports")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let received: String = row.get(1)?;
                let payload: String = row.get(2)?;
                let (original, mut report) = parse_report(&payload)?;
                if report
                    .request_id
                    .as_ref()
                    .is_some_and(|stored| stored != &id)
                {
                    return Err(Error::Invalid(
                        "legacy report ID disagrees with its payload".into(),
                    ));
                }
                report.request_id = Some(id);
                report.validate_stored().map_err(Error::Invalid)?;
                let received_at: DateTime<Utc> = DateTime::parse_from_rfc3339(&received)
                    .map_err(|_| Error::Invalid("invalid legacy receipt timestamp".into()))?
                    .into();
                // Legacy payloads had already discarded unknown fields. Preserve that retry rule.
                store_report(&tx, &original, &report, &payload, received_at, 1)?;
            }
        }
        tx.execute_batch("DROP TABLE legacy_reports;")?;
    }
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()?;
    Ok(())
}
