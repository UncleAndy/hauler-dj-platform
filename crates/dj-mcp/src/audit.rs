//! A ring buffer of the tool calls the server has served.
//!
//! Every call is recorded — what was asked, how it ended — so an operator (or a later ИИ) can see
//! what the surface has done. Entries never carry secrets: arguments are redacted before they are
//! stored, and headers never appear at all.

use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::{Value, json};

/// One recorded call.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    /// Unix timestamp of the call, seconds.
    pub time: u64,
    /// The tool that was called.
    pub tool: String,
    /// The arguments, with secret-bearing keys redacted.
    pub args: Value,
    /// How the call ended: "applied", "accepted", "refused:...", "engine:...".
    pub outcome: String,
}

impl AuditEntry {
    pub fn as_json(&self) -> Value {
        json!({
            "time": self.time,
            "tool": self.tool,
            "args": self.args,
            "outcome": self.outcome,
        })
    }
}

/// The bounded audit log.
pub struct AuditLog {
    entries: Mutex<VecDeque<AuditEntry>>,
    cap: usize,
}

impl AuditLog {
    pub fn new(cap: usize) -> Self {
        Self {
            entries: Mutex::new(VecDeque::with_capacity(cap.min(256))),
            cap,
        }
    }

    /// Record a call. Never panics: the log is a convenience, not a constraint.
    pub fn record(&self, tool: &str, args: &Value, outcome: impl Into<String>) {
        let entry = AuditEntry {
            time: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            tool: tool.to_owned(),
            args: redact(args),
            outcome: outcome.into(),
        };
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= self.cap {
            guard.pop_front();
        }
        guard.push_back(entry);
    }

    /// The most recent entries, oldest first, at most `limit` of them.
    pub fn latest(&self, limit: usize) -> Vec<AuditEntry> {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.iter().rev().take(limit).rev().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Redact the keys that should never appear in an audit entry.
fn redact(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                let lower = key.to_ascii_lowercase();
                if lower.contains("token")
                    || lower.contains("secret")
                    || lower.contains("password")
                    || lower.contains("bearer")
                {
                    out.insert(key.clone(), Value::String("[redacted]".to_owned()));
                } else {
                    out.insert(key.clone(), redact(value));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        value => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    #[test]
    fn redacts_secret_keys() {
        let entries = AuditLog::new(10);
        entries.record(
            "state.get",
            &json!({"token": "abc", "deck": "A", "password": "x", "nested": {"secret": "y"}}),
            "applied",
        );
        let latest = entries.latest(10);
        let args = latest.first().expect("entry").args.clone();
        assert_eq!(args["token"], "[redacted]");
        assert_eq!(args["password"], "[redacted]");
        assert_eq!(args["nested"]["secret"], "[redacted]");
        assert_eq!(args["deck"], "A");
    }

    #[test]
    fn keeps_the_last_n_entries() {
        let entries = AuditLog::new(3);
        for i in 0..5 {
            entries.record("state.get", &json!({"i": i}), "applied");
        }
        let latest = entries.latest(10);
        assert_eq!(latest.len(), 3);
        assert_eq!(latest[0].args["i"], 2);
        assert_eq!(latest[2].args["i"], 4);
    }
}
