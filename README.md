# Sandstorm Stats

A Rust/SQLite collector for Sandstorm's daily activity reports. One grain holds the reports and dashboard. No JavaScript build step, external assets or database service.

## Build and run in Sandstorm

Requires `spktool` and Lima on the host. The guest setup installs current stable Rust; `Cargo.lock` fixes the dependency versions for reproducible builds.

The guest build uses one Cargo job and disables release link-time optimization to reduce peak compiler/linker memory. This does not change the VM's memory allocation.

```sh
spktool vm create        # first setup; use vm up for an existing VM
spktool vm provision     # after changing setup.sh
spktool init             # only when creating your own app identity; this checkout already has one
spktool dev
mkdir -p build
spktool pack build/sandstorm-stats.spk
spktool verify build/sandstorm-stats.spk
```

Open the development Sandstorm server at `http://local.sandstorm.io:6090` and create a Stats collector. Change `.sandstorm/box.toml` if that port is occupied. `spktool upgradevm` regenerates provider configuration after edits. Keep your signing key backed up; it is not in this repository.

The app listens on loopback port 8000 behind `sandstorm-http-bridge`. Do not expose the Rust listener directly: Sandstorm supplies the trusted permission headers. SQLite lives at `/var/stats.sqlite3` inside the grain. The binary bundles SQLite. The SPK includes the entire `web/` directory at `/opt/app/web`. Files under `web/assets/` are served at the corresponding URL path, and `web/index.html` is served at `/` after the dashboard permission check. Sandstorm grain backups include the database; for a live manual copy, use SQLite's backup API instead of copying only the main file while WAL is active.

## Sending reports

Open **Connect → Create reporter token**. The offer template gives the full `/data` endpoint and Bearer token. Use the token within five minutes to activate it; Sandstorm handles token expiration and revocation. Tokens are created with the **Reporter** role (`submit` only). Reader tokens cannot submit reports, and reporter tokens cannot read aggregates, including through a redeemed sharing link.

The existing sender in `shell/imports/server/stats-server.js` posts once daily around 10:00 UTC, after stats reporting is enabled by its administrator. Its endpoint and Bearer token are currently hardcoded. Replace those with the connection offered by this grain. The sender patch is provided here and has been applied to the local Sandstorm checkout; it does not enable reporting or change the destination.

`integration/request-id.patch` adds a random ID before the sender saves its report locally and a persistent `statsReportQueue` outbox. Opted-in reports are queued with their exact payload, including `serverAge`. Initial sends are jittered over one minute; a single worker checks every 30 seconds. Network errors, 408, 429, and server errors retry with exponential backoff/jitter (up to an hour), respecting Retry-After up to 24 hours. Restarts preserve pending reports. Disabling reporting pauses delivery. Other 4xx responses mark reports failed and retain them for diagnosis; after correcting the cause, an administrator can reset their `failed` flag and `nextAttempt` in Mongo. No historical reports are automatically backfilled. Keep that same report and ID for any retry; a freshly generated ID is a new report. Senders may also include a persistent, opaque `serverId`. The collector does not infer identity from IP addresses.

```sh
curl "$REPORT_ENDPOINT" \
  -H "Authorization: Bearer $REPORT_TOKEN" \
  -H 'Content-Type: application/json' \
  --data-binary @report.json
```

Accepted JSON follows the sender's shape:

```json
{
  "requestId": "unique-id-for-this-report",
  "serverId": "optional-stable-server-id",
  "timestamp": "2026-01-02T10:00:00.000Z",
  "daily": {"activeUsers": 3, "activeGrains": 7, "demoUsers": 0, "appDemoUsers": 0, "apps": {}},
  "weekly": {"activeUsers": 8, "activeGrains": 12, "demoUsers": 0, "appDemoUsers": 0, "apps": {}},
  "monthly": {"activeUsers": 10, "activeGrains": 14, "demoUsers": 0, "appDemoUsers": 0, "apps": {}},
  "forever": {"activeUsers": 15, "activeGrains": 20, "demoUsers": 0, "appDemoUsers": 0, "apps": {}},
  "serverAge": 100,
  "computeTime": 20,
  "plans": {}
}
```

Each `apps` object maps an app ID to optional `grains`, `owners`, `sharedUsers`, `appDemoUsers`, `deleted`, and `demoed` counters. Missing app counters mean zero. Unknown fields are retained in the original JSON, but do not affect aggregates. Optional `serverId`, `plans`, `computeTime`, `serverAge`, and optional `totalCharges` are retained locally but are not exported. Raw reports have no HTTP read endpoint.

- New reports return **201** with `requestId`, `duplicate: false`, and `generatedRequestId`.
- An identical report with the same ID returns **200**, `duplicate: true`; no totals change. Equality uses a versioned SHA-256 fingerprint of normalized known fields plus unknown fields; JSON whitespace and object-key order do not matter.
- Different data under an existing ID returns **409**; the original remains unchanged.
- Missing or null `serverId` remains absent; no server ID is generated. If supplied, it must be stable across reports from the same server and follow the same character/length rules as `requestId`. It identifies distinct reporting servers per UTC date; deduplication still uses `requestId`, and changing `serverId` on a retry returns **409**.
- Missing or null `requestId` generates a random UUID. Each such submission counts separately. The returned ID can be included in subsequent retries.
- Invalid reports return **400**; missing permission returns **403**; bodies over 1 MiB return **413**.
- Counts must be nonnegative integers at most one billion. Each window allows up to 1,000 app entries. Timestamps are RFC 3339, normalized to UTC, between 1970 and five minutes in the future. IDs are 1–128 ASCII letters, digits, or `_-.:`.

## Reading aggregates

**Reader** grants only `read`. The owner has both permissions. All data endpoints enforce permissions independently of URL prefixes.

| Endpoint | Parameters | Response |
| --- | --- | --- |
| `GET /api/v1/aggregate` | `window`, `from`, `to` | Ordered daily series of aggregate counters |
| `GET /api/v1/apps` | `window`, `date` | App totals for one report date, descending by grains |

Windows: `daily` (default), `weekly`, `monthly`, `forever`. Dates use `YYYY-MM-DD`, UTC. Aggregate range endpoints are inclusive; the default is the last 30 days through today. Ranges are limited to 366 days. Apps defaults to today and returns up to 1,000 rows, with `truncated: true` if more exist.

```json
{
  "version": 1,
  "window": "daily",
  "from": "2026-01-01",
  "to": "2026-01-02",
  "series": [
    {"date": "2026-01-01", "stats": null},
    {"date": "2026-01-02", "stats": {"reports": 1, "reportingServers": 1, "reportsWithoutServerId": 0, "activeUsers": 3, "activeGrains": 7, "demoUsers": 0, "appDemoUsers": 0}}
  ]
}
```

The date is the sender's report date, not receipt time. Late reports update their historical bucket. Windows are **snapshots**: never add overlapping daily/weekly/monthly/lifetime values together or interpret the sum across dates as distinct users. Missing days are `null`, not measured zero. The current day is partial. **Reporting servers** counts distinct supplied `serverId` values per report date. `reportsWithoutServerId` counts reports excluded from that distinct-server count. These coverage metrics describe the report date, independent of the activity window. Two different requests from the same server count as two reports and contribute activity twice, but count as one reporting server that day. Do not sum daily server counts to get distinct servers over a longer period. Missing-server tracking is not implemented. Counts of users or owners can overlap between servers or apps. Aggregate access is not a statistical anonymity guarantee, particularly with few reporters.

## Capabilities for other Sandstorm apps

The HTTP bridge advertises two persistent `ApiSession` capabilities in the Powerbox:

| Capability tag `canonicalUrl` | Granted permission | Capability-relative paths |
| --- | --- | --- |
| `https://sandstorm.io/stats/aggregate/v1` | `read` | `aggregate`, `apps` |
| `https://sandstorm.io/stats/report/v1` | `submit` | `data` |

These URLs are protocol identifiers, not hosted services. Request tag ID `0xc879e379c625cdc7` (the `ApiSession` interface ID) with the corresponding `ApiSession.PowerboxTag`. `integration/powerbox.capnp` contains descriptors for both. Encode one, for example in the dev VM:

```sh
capnp eval -I/opt/sandstorm/latest/usr/include --packed integration/powerbox.capnp aggregateQuery | base64 -w0
```

Pass the base64 result in `window.parent.postMessage({powerboxRequest: {rpcId, query: [descriptor], saveLabel: {defaultText: "Stats"}}}, "*")`. The consuming app claims the returned claim token through its own bridge session, with appropriate `requiredPermissions`, and persists the durable capability token. Calls through the aggregate capability are scoped to `/api/v1/` and get only `read`. This grant cannot ingest reports or retrieve raw report IDs, billing data, or report payloads. The reporter capability gets only `submit`.

## Permission boundaries

The bridge supplies `X-Sandstorm-Permissions` from the session's effective permission bits. The collector matches whole comma-separated names, denying missing or unknown permissions. It must run behind the Sandstorm HTTP bridge: its loopback listener is not a standalone authenticated service. Sandstorm filters incoming headers so callers cannot supply their own permission or identity headers.

| Grant | Read aggregates | Submit reports |
| --- | --- | --- |
| Owner | Yes | Yes |
| Reader (role 0, default) | Yes | No |
| Reporter (role 1) | No | Yes |
| No permission bits | No | No |

Permission indexes are `read = 0`, `submit = 1`, `manageMarketplace = 2`. The owner has all three; Reader and Reporter roles exclude marketplace management. Both permission and role indexes are persisted in grants: never reorder or repurpose them. The UI requests explicit role IDs when creating tokens. UI visibility is only a convenience; every data endpoint enforces its permission on the server. Anonymous capability holders are supported without requiring `X-Sandstorm-User-Id`. `/api/access` reveals only the current session's own permissions; static assets contain no statistics.

The Powerbox grants use the same bits. The bridge checks required permissions when fulfilling the request and Sandstorm retains that requirement on the saved capability. `saveIdentityCaps` supports restoring these bridge capabilities; it does not grant additional permissions. API paths and hidden buttons are not authorization boundaries. Even if a webkey is opened as a sharing link, it retains its effective permissions. Raw reports, SQLite files, and maintenance commands have no HTTP route.

`POST /data` requires `Content-Type: application/json` (an optional charset is accepted), as well as `submit`. This rejects browser form/simple-request content types before buffering. No permissive CORS policy is enabled. Responses, including early authorization/admission errors, carry `no-store`, `nosniff`, and a restrictive script policy. Report-derived UI strings use text nodes rather than HTML interpolation.

Reporters are trusted to submit truthful data. A Reporter can submit arbitrary valid counters and server IDs, and can consume persistent storage with distinct request IDs. The app does not authenticate a server identity or enforce a per-server quota. Revocation prevents future requests; it cannot undo a completed report or information already read. Six-month raw retention does not bound permanent ledger/aggregate growth.

The installed-package audit covers role isolation (including HEAD), missing authentication, forged permission headers, child/grandchild attenuation, cross-role delegation, live parent downgrade, and parent revocation. `tests/permissions.cjs` exports `verify(page)` for a Playwright page logged into the owner account and open to a disposable installed grain on the local development server. It writes test reports and creates test grants; never run it against production data. Tokens stay in memory. Its `verifyBrowser(page, grainFrame)` also checks cookie-authenticated requests, simple content types, foreign/null origins, and CORS preflight denial. Anonymous Reader and Reporter sharing were checked through the shell. Powerbox fulfillment and persistence checks were additionally reviewed in Sandstorm's bridge and `hack-session.js`; this is not a complete consumer-app restore/revocation integration test.

**Platform limitation found during the audit:** the tested Sandstorm source validates custom `addPermissions` / `removePermissions` fields but `PermissionSet.fromRoleAssignment` reads `addPermissionSet` / `removePermissionSet`. An actual token requesting removal of read access retained it. This app's fixed role grants do not use those fields; fixed-role attenuation, downgrade, and revocation passed. Do not rely on custom permission removal until Sandstorm fixes this mismatch. Sandstorm's gateway also accepts `Origin: null` for legacy compatibility; requiring JSON here avoids accepting simple cross-origin form submissions through that exception.

## Marketplace app names

The owner can click **resolve app ids from marketplace** beside the App usage description and grant `https://app-index.sandstorm.io/apps` through Powerbox. The collector fetches `index.json` through the bridge's outbound `ApiSession` proxy. It downloads the whole index without sending reported app IDs. Names appear above their IDs; apps absent from a successfully cached index display “Private Package” above their IDs. Until names have been fetched, the table shows IDs alone. Aggregate app responses gain an optional `name` field without changing keys or counts.

The temporary Powerbox claim token is exchanged through `/session/<session-id>/claim`. That bridge endpoint calls Sandstorm's capability `save()` and returns a durable token. SQLite stores that token, and the bridge restores it on later requests. Claiming requires `manageMarketplace`, preserving the granting user's permission requirement. Readers and Reporters cannot connect or disconnect the source. Tokens are never returned through the app API or logged.

The cache refreshes after 24 hours, checked on startup and hourly while running. Failed refreshes keep the last successful names and retry on the next check. The first failed fetch retains the connection for retry and shows an error. Requests time out after 20 seconds, reject redirects, and limit index responses to 8 MiB / 10,000 apps. **disconnect marketplace** stops future fetches and deletes the locally stored token and names. This forgets the connection; it does not call Sandstorm's capability `drop()` (the HTTP bridge has no endpoint for that operation).

The browser integration was checked against the live index: names resolved, a forced stale-cache refresh succeeded after restarting the grain using its saved capability, and disconnect restored IDs. Schema version 3 adds the singleton `marketplace` table without changing reports or rollups.

## Storage and scale

Ingestion inserts the report and increments per-date/per-window, per-app, and per-server rollups in one SQLite transaction. The unique request ID index makes retries cheap. Indexed aggregate reads depend on requested days and app cardinality rather than the number of raw reports. A single connection serializes operations; requests await its async mutex before starting a blocking worker. Uploads and reads each have a separate 16-request limit; excess requests receive 503 and `Retry-After: 1`. Upload permissions are checked before buffering and uploads have a 10-second body deadline (408 on timeout). Senders should retry with backoff/jitter and the same request ID. Deploy the included sender patch for automatic retries. WAL and full synchronous commits keep reports durable. At 5,000 daily reporters, average input is only about 0.06 reports/second, though the shared 10:00 UTC schedule can cause a burst.

Raw JSON is retained for **six calendar months from receipt**, with month-end dates clamped (August 31 expires February 28 or 29). Cleanup starts in the background at server startup and runs hourly while the grain is running, releasing database access after each batch of at most 256 payloads; a suspended grain cleans up on its next start. Expired payloads can therefore remain until the next cleanup. Retries do not extend retention. Deduplication fingerprints, report metadata (including supplied server IDs), and aggregate history remain indefinitely. Late reports are retained for six months after arrival, regardless of report date. Raw storage stabilizes with input volume, but the ledger and aggregates continue growing. SQLite reuses deleted pages; cleanup does not automatically shrink the database file. Secure-delete is enabled, but retention is not a promise of erasing old backups or every WAL/filesystem copy. Reporter capabilities should be shared only with trusted reporters: the protocol authenticates permission to report, not the truth of a submitted statistic.

## Checks

```sh
cargo test --locked
cargo test --release --locked scale_check -- --ignored --nocapture
node tests/retry.mjs
node --check web/assets/app.js
```

The tests cover role isolation, ID conflicts and retries, missing IDs, invalid input, UTC buckets, gaps, app totals, and persistence. The opt-in scale check inserts 150,000 reports (5,000/day for 30 days), measures aggregation, and reports database size. In a local run with the small two-app fixture, ingestion took 12.2 seconds, the 30-day aggregate read took 0.13 ms, and the database was 208 MB. This is not an HTTP throughput benchmark. `tests/smoke.py` exercises a running HTTP listener inside the development VM; `tests/browser.cjs` exercises the dashboard through the actual Sandstorm shell using an installed Playwright package.

The VM release build with one job and no LTO peaked at about 477 MiB sampled compiler/linker RSS and kept at least 2.8 GiB guest memory available. An idle collector grain used about 5.7 MiB RSS. Run `python3 tests/measure-build.py` inside the VM to repeat the build measurement.

Dependencies are updated to the latest releases available at implementation time. Axum 0.8.9 pins its transitive router `matchit` to exactly 0.8.4; that upstream constraint prevents 0.8.6 without an Axum patch. Use `cargo update --verbose` to review future updates, including upstream pins.

## Database schema and maintenance

The executable owns schema versioning through `PRAGMA user_version`. Migrations are transactional, and opening a database from a newer app version fails rather than guessing its layout. The initial migration rebuilds aggregates from the old stored reports before applying retention. Old reports retain their previous retry semantics (unknown fields had already been discarded). Back up the grain before upgrading; migration temporarily needs space for both old and new tables.

| Table | Key | Purpose / retention |
| --- | --- | --- |
| `reports` | integer `id`; unique non-null `request_id` | Optional `server_id`, UTC `report_day`, report and receipt timestamps in Unix milliseconds, fingerprint version and 32-byte SHA-256; permanent |
| `raw_reports` | `report_id`, foreign key to `reports.id` | Original JSON and indexed expiry timestamp; six months |
| `totals` | `(day, window)` | Report count and summed activity counters; permanent |
| `apps` | `(day, window, app_id)` | Per-app report counts and summed counters; permanent |
| `reporting_servers` | `(day, server_id)` | Number of identified reports, allowing distinct-server and unidentified-report counts; permanent |
| `marketplace` | singleton `id = 1` | Durable capability token, cached ID/name map, last successful refresh time; cleared on disconnect |

All tables are STRICT, with non-null keys and checks for valid dates, windows and nonnegative counters. Rollups use WITHOUT ROWID composite keys. Ledger indexes cover request ID and report date; schema version 2 removes the unused receipt-time and server/date indexes. Exact definitions are in [src/schema.sql](src/schema.sql) and [src/rollups.sql](src/rollups.sql).

Administrative commands run against `STATS_DB` (default `/var/stats.sqlite3`) inside the grain/VM:

```sh
sandstorm-stats check 2026-10-01 2026-10-31
sandstorm-stats rebuild 2026-10-01 2026-10-31
sandstorm-stats prune
```

`check` compares all three derived tables against retained raw reports and exits nonzero for differences. `rebuild` atomically replaces that date range. Both verify fingerprints and refuse any range with missing raw reports, including a partially expired day. Ranges are inclusive and limited to 366 days; these operations take the SQLite writer lock, so schedule large rebuilds during quiet periods. These are administrative CLI operations, not capability endpoints. Arguments and date ranges are validated before opening the database. CLI commands never implicitly prune raw reports; `prune` reports its actual deletion count. Opening a database may still apply transactional schema migrations.

After expiration, old aggregates cannot be recomputed from this database. They remain usable, but new metrics cannot be backfilled beyond retained raw history. Request IDs remain the deduplication boundary: two different request IDs from one server on the same day still contribute twice to activity sums, while counting as one reporting server.

The VM regression scripts `tests/smoke.py` and `tests/uploads.py` accept the release binary path. They cover maintenance side effects, accurate pruning counts, early upload authorization, independent read capacity, and upload deadlines. `tests/bench_ingest.py` measures serial local HTTP ingestion against fresh on-disk databases; it is not an aged-database or concurrent-load benchmark.

## Reviewing changes

| Area | What to check |
| --- | --- |
| `src/lib.rs`: `app`, `admit`, `ingest` | Admission runs before body extraction; uploads and reads have independent limits. Only body reading has the upload deadline, so a timed-out commit isn't reported as an upload timeout. |
| `src/db.rs`: `ingest_at` | Existing IDs use stored fingerprint rules; new reports pass current validation. Ledger, raw JSON, and all rollups commit together. |
| `src/fingerprint.rs` | Versioned normalization is a compatibility contract. Known fields are normalized, unknown fields survive in v2, and object-key order is irrelevant. Don't derive old fingerprints from a changing serializer. |
| `src/db.rs`: `reconcile` | Require every raw payload, verify it against the ledger, stage derived rows, then replace the requested range in one transaction. Difference counts measure rows on both sides, not changed fields. |
| `integration/stats-report-retry.js` | Persist payload and next attempt before network I/O. Retrying after a lost response or restart must send the same ID and contents. Only opted-in servers drain the queue. |

The fingerprint and rebuild paths intentionally retain more checks than ordinary ingestion helpers: after raw retention expires, mistakes there cannot be repaired by replaying old payloads. The collector tests exercise those invariants; `tests/retry.mjs` exercises the sender's retry state transitions.

## License

Sandstorm Stats is licensed under the [Apache License 2.0](LICENSE), the same license used by Sandstorm itself. Third-party components retain their respective licenses.
