//! Argument validation over the JSON Schema subset the surface uses.
//!
//! The MCP surface does not execute SQL or storage: every call is a JSON object with a known shape, so a small
//! validator is enough and keeps the implementation honest — unknown keys and wrong types are refused before a
//! command is ever sent to the engine.

/// Validate `args` against a JSON Schema (or, when the schema is absent, accept anything).
/// Returns `Err(message)` carrying the reason.
pub fn validate(schema: &serde_json::Value, args: &serde_json::Value) -> Result<(), String> {
    if let Some(expected) = schema.get("type").and_then(serde_json::Value::as_str) {
        let ok = match expected {
            "object" => args.is_object(),
            "array" => args.is_array(),
            "string" => args.is_string(),
            "number" | "integer" => args.is_number(),
            "boolean" => args.is_boolean(),
            _ => true,
        };
        if !ok {
            return Err(format!("expected {expected}, got {}", kind(args)));
        }
    }

    if let Some(enums) = schema.get("enum").and_then(serde_json::Value::as_array)
        && !enums.iter().any(|candidate| candidate == args)
    {
        return Err(format!(
            "value {} is not one of the allowed choices",
            kind(args)
        ));
    }

    if let Some(minimum) = schema.get("minimum").and_then(serde_json::Value::as_f64)
        && let Some(value) = args.as_f64()
        && value < minimum
    {
        return Err(format!("value {value} is below minimum {minimum}"));
    }
    if let Some(maximum) = schema.get("maximum").and_then(serde_json::Value::as_f64)
        && let Some(value) = args.as_f64()
        && value > maximum
    {
        return Err(format!("value {value} is above maximum {maximum}"));
    }

    if let Some(min_length) = schema.get("minLength").and_then(serde_json::Value::as_u64)
        && let Some(text) = args.as_str()
        && (text.chars().count() as u64) < min_length
    {
        return Err(format!(
            "value must be at least {min_length} characters long"
        ));
    }

    if let Some(min_items) = schema.get("minItems").and_then(serde_json::Value::as_u64)
        && let Some(array) = args.as_array()
        && (array.len() as u64) < min_items
    {
        return Err(format!(
            "the array holds {} items, fewer than the {min_items} required",
            array.len()
        ));
    }
    if let Some(max_items) = schema.get("maxItems").and_then(serde_json::Value::as_u64)
        && let Some(array) = args.as_array()
        && (array.len() as u64) > max_items
    {
        return Err(format!(
            "the array holds {} items, more than the {max_items} allowed",
            array.len()
        ));
    }

    if let Some(items) = schema.get("items")
        && let Some(array) = args.as_array()
    {
        for element in array {
            validate(items, element)?;
        }
    }

    if let Some(object) = args.as_object() {
        let properties = schema
            .get("properties")
            .and_then(serde_json::Value::as_object);
        if schema
            .get("additionalProperties")
            .and_then(serde_json::Value::as_bool)
            == Some(false)
        {
            for key in object.keys() {
                if properties.is_none_or(|props| !props.contains_key(key)) {
                    return Err(format!("unknown argument '{key}'"));
                }
            }
        }
        if let Some(properties) = properties {
            for (name, value) in object {
                if let Some(property) = properties.get(name) {
                    validate(property, value)?;
                }
            }
        }
    }

    if let Some(required) = schema.get("required").and_then(serde_json::Value::as_array) {
        for name in required.iter().filter_map(serde_json::Value::as_str) {
            let present = args
                .as_object()
                .is_some_and(|object| object.contains_key(name));
            if !present {
                return Err(format!("missing required argument '{name}'"));
            }
        }
    }

    Ok(())
}

fn kind(value: &serde_json::Value) -> &'static str {
    if value.is_object() {
        "object"
    } else if value.is_array() {
        "array"
    } else if value.is_string() {
        "string"
    } else if value.is_number() {
        "number"
    } else if value.is_boolean() {
        "boolean"
    } else {
        "null"
    }
}
