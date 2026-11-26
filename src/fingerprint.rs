//! Frozen idempotency rules. Do not add fields or change defaults in v1/v2.
//! New rules require a new version; retries use the version in their ledger row.
use crate::{db::Error, model::Report};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const CURRENT_VERSION: i64 = 2;

pub fn fingerprint(version: i64, original: &Value, report: &Report) -> Result<Vec<u8>, Error> {
    let known = normalized_v1(report);
    let normalized = match version {
        // Migrated reports originally discarded unrecognized fields.
        1 => known,
        // Normalize known v1 fields but also compare every unrecognized field.
        2 => {
            let mut value = original.clone();
            overlay_normalized_fields(&mut value, known);
            value
        }
        _ => return Err(Error::Invalid("unsupported fingerprint version".into())),
    };
    // serde_json's default map is a sorted BTreeMap: whitespace/key order do not matter.
    Ok(Sha256::digest(serde_json::to_vec(&normalized).expect("JSON serialization")).to_vec())
}

fn normalized_v1(r: &Report) -> Value {
    let mut value = json!({
        "requestId": r.request_id,
        "serverId": r.server_id,
        "timestamp": r.timestamp.to_rfc3339(),
        "serverAge": r.server_age,
        "computeTime": r.compute_time,
        "plans": r.plans,
        "totalCharges": r.total_charges,
    });
    for (name, s) in ["daily", "weekly", "monthly", "forever"]
        .iter()
        .zip(r.snapshots())
    {
        let apps: serde_json::Map<String, Value> = s
            .apps
            .iter()
            .map(|(id, a)| {
                (
                    id.clone(),
                    json!({
                        "grains": a.grains,
                        "owners": a.owners,
                        "sharedUsers": a.shared_users,
                        "appDemoUsers": a.app_demo_users,
                        "deleted": a.deleted,
                        "demoed": a.demoed,
                    }),
                )
            })
            .collect();
        value[*name] = json!({
            "activeUsers": s.active_users,
            "activeGrains": s.active_grains,
            "demoUsers": s.demo_users,
            "appDemoUsers": s.app_demo_users,
            "apps": apps,
        });
    }
    value
}

// Known fields replace their wire representation; unknown object keys survive.
// This is deliberately more than filling missing defaults (e.g. UTC timestamps).
fn overlay_normalized_fields(target: &mut Value, normalized: Value) {
    match (target, normalized) {
        (Value::Object(target), Value::Object(normalized)) => {
            for (key, value) in normalized {
                overlay_normalized_fields(target.entry(key).or_insert(Value::Null), value);
            }
        }
        (target, normalized) => *target = normalized,
    }
}
