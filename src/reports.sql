-- Report tables. Times are Unix milliseconds; report_day is UTC.
-- Keep the ledger indefinitely even when its raw payload expires.
CREATE TABLE reports (
    id INTEGER PRIMARY KEY,
    request_id TEXT NOT NULL UNIQUE
        CHECK(length(request_id) BETWEEN 1 AND 128 AND request_id NOT GLOB '*[^A-Za-z0-9_.:-]*'),
    report_day TEXT NOT NULL
        CHECK(length(report_day)=10 AND date(report_day,'+0 days') IS NOT NULL AND date(report_day,'+0 days')=report_day),
    timestamp INTEGER NOT NULL CHECK(timestamp >= 0),
    received_at INTEGER NOT NULL CHECK(received_at >= 0),
    fingerprint_version INTEGER NOT NULL CHECK(fingerprint_version IN (2,3)),
    fingerprint BLOB NOT NULL CHECK(length(fingerprint)=32),
    sandstorm_build INTEGER CHECK(sandstorm_build BETWEEN 0 AND 4294967295),
    update_channel TEXT,
    CHECK(date(timestamp / 1000,'unixepoch') IS NOT NULL AND report_day=date(timestamp / 1000,'unixepoch'))
) STRICT;
