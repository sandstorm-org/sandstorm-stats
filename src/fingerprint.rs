//! Normalize report contents before hashing so equivalent JSON can be retried.
use crate::model::Report;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const VERSION: i64 = 3;

pub fn fingerprint(original: &Value, report: &Report) -> Vec<u8> {
    let mut normalized = original.clone();
    overlay_normalized_fields(&mut normalized, normalized_fields(report));
    Sha256::digest(serde_json::to_vec(&normalized).expect("JSON serialization")).to_vec()
}

fn normalized_fields(r: &Report) -> Value {
    let mut value = json!({
        "requestId": r.request_id,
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
