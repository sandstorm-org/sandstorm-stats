use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const WINDOWS: [&str; 4] = ["daily", "weekly", "monthly", "forever"];
pub const MAX_REPORT_BYTES: usize = 1024 * 1024;
const MAX_COUNT: u64 = 1_000_000_000;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppStats {
    #[serde(default)]
    pub grains: u64,
    #[serde(default)]
    pub owners: u64,
    #[serde(default)]
    pub shared_users: u64,
    #[serde(default)]
    pub app_demo_users: u64,
    #[serde(default)]
    pub deleted: u64,
    #[serde(default)]
    pub demoed: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub active_users: u64,
    pub active_grains: u64,
    pub demo_users: u64,
    pub app_demo_users: u64,
    #[serde(default)]
    pub apps: BTreeMap<String, AppStats>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    #[serde(default)]
    pub request_id: Option<String>,
    // Preserve the original wire representation for reports without server identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandstorm_build: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_channel: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub daily: Snapshot,
    pub weekly: Snapshot,
    pub monthly: Snapshot,
    pub forever: Snapshot,
    #[serde(default)]
    pub server_age: Option<u64>,
    #[serde(default)]
    pub compute_time: Option<u64>,
    // Sender metadata, retained locally, never exported by aggregate APIs.
    #[serde(default)]
    pub plans: BTreeMap<String, u64>,
    #[serde(default)]
    pub total_charges: Option<serde_json::Value>,
}

impl Report {
    pub fn snapshots(&self) -> [&Snapshot; 4] {
        [&self.daily, &self.weekly, &self.monthly, &self.forever]
    }

    pub fn validate(&self) -> Result<(), String> {
        for (field, id) in [
            ("requestId", &self.request_id),
            ("serverId", &self.server_id),
        ] {
            let Some(id) = id else { continue };
            if id.is_empty()
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.:".contains(&c))
            {
                return Err(format!(
                    "{field} must be 1–128 ASCII letters, digits, or _-.:"
                ));
            }
        }
        if let Some(channel) = self.update_channel.as_deref() {
            if !matches!(channel, "dev" | "beta" | "stable" | "none" | "custom") {
                return Err("invalid updateChannel".into());
            }
        }
        if self.timestamp > Utc::now() + chrono::Duration::minutes(5)
            || self.timestamp.timestamp() < 0
        {
            return Err("timestamp must be between 1970 and five minutes in the future".into());
        }
        for s in self.snapshots() {
            check_counts(&[
                s.active_users,
                s.active_grains,
                s.demo_users,
                s.app_demo_users,
            ])?;
            if s.apps.len() > 1000 {
                return Err("at most 1000 apps per window".into());
            }
            for (id, a) in &s.apps {
                // Sandstorm currently can emit an 'undefined' app key for deleted-only apps.
                if id.chars().any(char::is_control) {
                    return Err("app IDs must not contain control characters".into());
                }
                if id.is_empty() || id.len() > 128 {
                    return Err("app IDs must be 1–128 bytes".into());
                }
                check_counts(&[
                    a.grains,
                    a.owners,
                    a.shared_users,
                    a.app_demo_users,
                    a.deleted,
                    a.demoed,
                ])?;
            }
        }
        if self.plans.len() > 1000 {
            return Err("too many plans".into());
        }
        check_counts(&self.plans.values().copied().collect::<Vec<_>>())?;
        Ok(())
    }
}

fn check_counts(values: &[u64]) -> Result<(), String> {
    if values.iter().any(|&n| n > MAX_COUNT) {
        Err("counts must be integers between 0 and 1000000000".into())
    } else {
        Ok(())
    }
}
