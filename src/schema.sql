-- Report tables (unchanged in schema version 3). Times are Unix milliseconds; report_day is UTC.
-- Keep the ledger indefinitely even when its raw payload expires.
CREATE TABLE reports (
    id INTEGER PRIMARY KEY,
    request_id TEXT NOT NULL UNIQUE
        CHECK(length(request_id) BETWEEN 1 AND 128 AND request_id NOT GLOB '*[^A-Za-z0-9_.:-]*'),
    server_id TEXT
        CHECK(server_id IS NULL OR (length(server_id) BETWEEN 1 AND 128 AND server_id NOT GLOB '*[^A-Za-z0-9_.:-]*')),
    report_day TEXT NOT NULL
        CHECK(length(report_day)=10 AND date(report_day,'+0 days') IS NOT NULL AND date(report_day,'+0 days')=report_day),
    timestamp INTEGER NOT NULL CHECK(timestamp >= 0),
    received_at INTEGER NOT NULL CHECK(received_at >= 0),
    fingerprint_version INTEGER NOT NULL CHECK(fingerprint_version IN (1,2)),
    fingerprint BLOB NOT NULL CHECK(length(fingerprint)=32),
    CHECK(date(timestamp / 1000,'unixepoch') IS NOT NULL AND report_day=date(timestamp / 1000,'unixepoch'))
) STRICT;
CREATE INDEX reports_day ON reports(report_day);

-- Original accepted JSON, including unrecognized fields. No HTTP read endpoint.
CREATE TABLE raw_reports (
    report_id INTEGER PRIMARY KEY REFERENCES reports(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL CHECK(expires_at >= 0),
    payload TEXT NOT NULL CHECK(json_valid(payload) AND json_type(payload)='object')
) STRICT;
CREATE INDEX raw_reports_expiration ON raw_reports(expires_at);
