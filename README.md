# Sandstorm Stats

A Rust/SQLite collector for Sandstorm's daily activity reports. One grain holds the reports and dashboard.

![Sandstorm Stats dashboard showing report totals and an active-user chart](.sandstorm/screenshot.png)

## Build and run in Sandstorm

Requires `spktool` and Lima on the host. The guest setup installs current stable Rust; `Cargo.lock` fixes the dependency versions for reproducible builds.

The guest build uses one Cargo job and disables release link-time optimization to reduce peak compiler/linker memory.

```sh
spktool vm create        # first setup; use vm up for an existing VM
spktool vm provision     # after changing setup.sh
spktool init             # only when creating your own app identity; this checkout already has one
spktool dev
mkdir -p build
spktool pack build/sandstorm-stats.spk
spktool verify build/sandstorm-stats.spk
```

Open the development Sandstorm server at `http://local.sandstorm.org:6090` and create a Stats collector. Change `.sandstorm/box.toml` if that port is occupied. `spktool upgradevm` regenerates provider configuration after edits.

The app listens on loopback port 8000 behind `sandstorm-http-bridge`. Do not expose the Rust listener directly: Sandstorm supplies the trusted permission headers. SQLite lives at `/var/stats.sqlite3` inside the grain. The binary bundles SQLite. The SPK includes the entire `web/` directory at `/opt/app/web`. Files under `web/assets/` are served at the corresponding URL path, and `web/index.html` is served at `/` after the dashboard permission check. Sandstorm grain backups include the database; for a live manual copy, use SQLite's backup API instead of copying only the main file while WAL is active.

## Sharing and permissions

**Reader** (the default) can view and export aggregate statistics. **Reporter** can submit reports. The grain owner can do both and manage the marketplace connection. Give Reporter access only to servers you trust to submit accurate counts.

## Sending reports

Open **Connect → Create reporter token**. Copy the webkey from the offer. The part before `#` is the endpoint and the part after it is the bearer token. Use the token within five minutes to activate it; Sandstorm handles token expiration and revocation.

The existing sender in Sandstorm's `shell/imports/server/stats-server.js` posts once daily around 10:00 UTC, after stats reporting is enabled by its administrator. The sender patch in this repository targets the planned production collector on Oasis using its public Reporter token. To submit to your own collector, substitute its reporter endpoint and token.

The sender saves a random `requestId` with each snapshot and reuses it for retries. It keeps up to 14 pending report references, drops the oldest when full, and retries on the next daily run. After queuing the daily snapshot, the sender waits a random interval of up to 15 minutes before attempting delivery. Disabling reporting clears the queue. The sender omits `serverId`, so its snapshots contribute to report counts and all activity totals. Only senders that supply a stable `serverId` contribute to the distinct-server count.

```sh
curl "${COLLECTOR_WEBKEY%%#*}" \
  -H "Authorization: Bearer ${COLLECTOR_WEBKEY#*#}" \
  -H 'Content-Type: application/json' \
  --data-binary @report.json
```

To import the full history from a Sandstorm stats JSON link, use a **Reporter** webkey from Connect or Sandstorm’s sharing menu:

```sh
python3 integration/import-stats.py "$STATS_JSON_URL" "$COLLECTOR_WEBKEY"
```

The importer sends one report per export record. It preserves existing request IDs and otherwise derives one from the source hostname and record ID, so rerunning the same import skips duplicates. It stops on a rejected report, including a conflict if a previously submitted payload differs. Direct submissions originally sent without a request ID cannot be matched reliably to the export.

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

Official builds send a `sandstormBuild` as an integer, for example `308` (displayed as **0.308**). Unofficial builds send `0` (displayed as **Custom**). The optional `updateChannel` is `dev`, `beta`, `stable`, `none` (updates disabled), or `custom`. The dashboard shows the percentage of daily reports for each combination, including reports missing either field in the denominator.

Each `apps` object maps an app ID to optional `grains`, `owners`, `sharedUsers`, `appDemoUsers`, `deleted`, and `demoed` counters. Missing app counters mean zero. Unknown fields are retained in the original JSON, but do not affect aggregates. Optional `serverId`, `plans`, `computeTime`, `serverAge`, and optional `totalCharges` are retained locally but are not exported. Raw reports have no HTTP read endpoint.

- New reports return **201** with `requestId`, `duplicate: false`, and `generatedRequestId`.
- An identical report with the same ID returns **200**, `duplicate: true`; no totals change. Equality uses a versioned SHA-256 fingerprint of normalized known fields plus unknown fields; JSON whitespace and object-key order do not matter.
- Different data under an existing ID returns **409**; the original remains unchanged.
- Missing or null `serverId` remains absent; no server ID is generated. If supplied, it must be stable across reports from the same server and follow the same character/length rules as `requestId`. It identifies distinct reporting servers per UTC date; deduplication still uses `requestId`, and changing `serverId` on a retry returns **409**.
- Missing or null `requestId` generates a random UUID. Each such submission counts separately. The returned ID can be included in subsequent retries.
- Invalid reports return **400**; missing permission returns **403**; bodies over 1 MiB return **413**.
- Counts must be nonnegative integers at most one billion. Each window allows up to 1,000 app entries. Timestamps are RFC 3339, normalized to UTC, between 1970 and five minutes in the future. IDs are 1–128 ASCII letters, digits, or `_-.:`.

## Reading aggregates

For API access, open **Connect → Create reader token** and use the bearer token with the endpoints below.

| Endpoint | Parameters | Response |
| --- | --- | --- |
| `GET /api/v1/aggregate` | `window`, `from`, `to` | Ordered daily series of aggregate counters |
| `GET /api/v1/versions` | `date` | Report counts grouped by Sandstorm version and update channel for one UTC date |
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
| `https://sandstorm.org/stats/aggregate/v1` | `read` | `aggregate`, `apps` |
| `https://sandstorm.org/stats/report/v1` | `submit` | `data` |

These URLs are protocol identifiers, not hosted services. Request tag ID `0xc879e379c625cdc7` (the `ApiSession` interface ID) with the corresponding `ApiSession.PowerboxTag`. `integration/powerbox.capnp` contains descriptors for both. Encode one, for example in the dev VM:

```sh
capnp eval -I/opt/sandstorm/latest/usr/include --packed integration/powerbox.capnp aggregateQuery | base64 -w0
```

Pass the base64 result in `window.parent.postMessage({powerboxRequest: {rpcId, query: [descriptor], saveLabel: {defaultText: "Stats"}}}, "*")`. The consuming app claims the returned claim token through its own bridge session, with appropriate `requiredPermissions`, and persists the durable capability token.

## Marketplace app names

The owner can click **resolve app ids from marketplace** beside the App usage description and grant `https://apps.sandstorm.org/apps` through Powerbox. The collector fetches `index.json` through the bridge's outbound `ApiSession` proxy. It downloads the whole index without sending reported app IDs. Names appear above their IDs; apps absent from a successfully cached index display “Private Package” above their IDs. Until names have been fetched, the table shows IDs alone. Aggregate app responses gain an optional `name` field without changing keys or counts.

The connection is saved in SQLite and restored by the Sandstorm bridge after a restart.

The cache refreshes after 24 hours, checked on startup and hourly while running. Failed refreshes keep the last successful names and retry on the next check. The first failed fetch retains the connection for retry and shows an error. Requests time out after 20 seconds, reject redirects, and limit index responses to 8 MiB / 10,000 apps. **disconnect marketplace** stops future fetches and deletes the locally stored token and names. This forgets the connection; it does not call Sandstorm's capability `drop()` (the HTTP bridge has no endpoint for that operation).

The browser integration was checked against the live index: names resolved, a forced stale-cache refresh succeeded after restarting the grain using its saved capability, and disconnect restored IDs.

## Storage and scale

Ingestion inserts the report and increments per-date/per-window, per-app, and per-server rollups in one SQLite transaction. The unique request ID index makes retries cheap. Indexed aggregate reads depend on requested days and app cardinality rather than the number of raw reports. A single connection serializes operations; requests await its async mutex before starting a blocking worker. Uploads and reads each have a separate 16-request limit; excess requests receive 503 and `Retry-After: 1`. Upload permissions are checked before buffering and uploads have a 10-second body deadline (408 on timeout). Senders should retry with backoff/jitter and the same request ID. Deploy the included sender patch for automatic retries. WAL and full synchronous commits keep reports durable. At 5,000 daily reporters, average input is only about 0.06 reports/second, though the shared 10:00 UTC schedule can cause a burst.

Raw JSON is retained for **six calendar months from receipt**, with month-end dates clamped (August 31 expires February 28 or 29). Cleanup starts in the background at server startup and runs hourly while the grain is running, releasing database access after each batch of at most 256 payloads; a suspended grain cleans up on its next start. Expired payloads can therefore remain until the next cleanup. Retries do not extend retention. Deduplication fingerprints, report metadata (including supplied server IDs), and aggregate history remain indefinitely. Late reports are retained for six months after arrival, regardless of report date. Raw storage stabilizes with input volume, but the ledger and aggregates continue growing. SQLite reuses deleted pages; cleanup does not automatically shrink the database file. Secure-delete is enabled, but retention is not a promise of erasing old backups or every WAL/filesystem copy.

## Checks

```sh
cargo test --locked
cargo test --release --locked scale_check -- --ignored --nocapture
node tests/retry.mjs
node --check web/assets/app.js
```

The tests cover role isolation, ID conflicts and retries, missing IDs, invalid input, UTC buckets, gaps, app totals, and persistence. The opt-in scale check inserts 150,000 reports (5,000/day for 30 days), measures aggregation, and reports database size. In a local run with the small two-app fixture, ingestion took 12.2 seconds, the 30-day aggregate read took 0.13 ms, and the database was 208 MB. This is not an HTTP throughput benchmark. `tests/smoke.py` exercises a running HTTP listener inside the development VM; `tests/browser.cjs` exercises the dashboard through the actual Sandstorm shell using an installed Playwright package.

## Database schema and maintenance

Schema version 4 adds nullable version and update-channel columns to the report ledger. Existing schema-3 databases upgrade transactionally. The collector reopens version 4 directly and rejects unsupported versions and nonempty unversioned databases.

| Table | Key | Purpose / retention |
| --- | --- | --- |
| `reports` | integer `id`; unique non-null `request_id` | Optional `server_id`, UTC `report_day`, report and receipt timestamps in Unix milliseconds, fingerprint version and 32-byte SHA-256; permanent |
| `raw_reports` | `report_id`, foreign key to `reports.id` | Original JSON and indexed expiry timestamp; six months |
| `totals` | `(day, window)` | Report count and summed activity counters; permanent |
| `apps` | `(day, window, app_id)` | Per-app report counts and summed counters; permanent |
| `reporting_servers` | `(day, server_id)` | Number of identified reports, allowing distinct-server and unidentified-report counts; permanent |
| `marketplace` | singleton `id = 1` | Durable capability token, cached ID/name map, last successful refresh time; cleared on disconnect |

All tables are STRICT, with non-null keys and checks for valid dates, windows and nonnegative counters. Rollups use WITHOUT ROWID composite keys. Ledger indexes cover request ID and report date. Exact definitions are in [src/schema.sql](src/schema.sql) and [src/rollups.sql](src/rollups.sql).

Administrative commands run against `STATS_DB` (default `/var/stats.sqlite3`) inside the grain/VM:

```sh
sandstorm-stats check 2026-10-01 2026-10-31
sandstorm-stats rebuild 2026-10-01 2026-10-31
sandstorm-stats prune
```

`check` compares all three derived tables against retained raw reports and exits nonzero for differences. `rebuild` atomically replaces that date range. Both verify fingerprints and refuse any range with missing raw reports, including a partially expired day. Ranges are inclusive and limited to 366 days; these operations take the SQLite writer lock, so schedule large rebuilds during quiet periods. These are administrative CLI operations, not capability endpoints. Arguments and date ranges are validated before opening the database. CLI commands never implicitly prune raw reports; `prune` reports its actual deletion count.

After expiration, old aggregates cannot be recomputed from this database. They remain usable, but new metrics cannot be backfilled beyond retained raw history. Request IDs remain the deduplication boundary: two different request IDs from one server on the same day still contribute twice to activity sums, while counting as one reporting server.

The VM regression scripts `tests/smoke.py` and `tests/uploads.py` accept the release binary path. They cover maintenance side effects, accurate pruning counts, early upload authorization, independent read capacity, and upload deadlines. `tests/bench_ingest.py` measures serial local HTTP ingestion against fresh on-disk databases; it is not an aged-database or concurrent-load benchmark.

## License

Sandstorm Stats is licensed under the [Apache License 2.0](LICENSE), the same license used by Sandstorm itself. Third-party components retain their respective licenses.
