//! Static MCP prompt that teaches clients the engine-owned script workflow.

use serde_json::{Value, json};

pub const SCRIPT_WORKFLOW_NAME: &str = "hauler_scripts_workflow";

const TITLE: &str = "Hauler DJ script workflow";
const DESCRIPTION: &str = "Prepare, load, start, and monitor a declarative Hauler DJ script so the engine can execute a complete event schedule without depending on slow AI round trips.";

const GUIDE: &str = include_str!("../prompts/hauler_scripts_workflow.md");

pub fn list_result() -> Value {
    json!({
        "cacheScope": "private",
        "resultType": "complete",
        "ttlMs": 0,
        "prompts": [{
            "name": SCRIPT_WORKFLOW_NAME,
            "title": TITLE,
            "description": DESCRIPTION,
        }],
    })
}

pub fn get_result(name: &str) -> Option<Value> {
    (name == SCRIPT_WORKFLOW_NAME).then(|| {
        json!({
            "description": DESCRIPTION,
            "messages": [{
                "role": "user",
                "content": { "type": "text", "text": GUIDE },
            }],
            "resultType": "complete",
        })
    })
}
