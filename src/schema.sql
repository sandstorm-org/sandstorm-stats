-- Original accepted JSON, including unrecognized fields. No HTTP read endpoint.
CREATE TABLE raw_reports (
    report_id INTEGER PRIMARY KEY REFERENCES reports(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL CHECK(expires_at >= 0),
    payload TEXT NOT NULL CHECK(json_valid(payload) AND json_type(payload)='object')
) STRICT;
CREATE INDEX raw_reports_expiration ON raw_reports(expires_at);
