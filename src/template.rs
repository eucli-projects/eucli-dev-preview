//! Strict `{{namespace.key}}` template parsing, interpolation, and JSON flattening.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::{PreviewError, Result};

/// Extracts all `{{namespace.key}}` placeholder pairs from a template string.
/// Fails fast on unclosed `{{`, empty placeholders, or missing `.` separator.
pub fn extract_placeholders(input: &str) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            return Err(PreviewError::TemplateError(format!(
                "unclosed placeholder in `{input}`"
            )));
        };
        let raw_expr = after_open[..end].trim();
        let (ns, key) = parse_placeholder_expr(raw_expr)?;
        out.push((ns.to_string(), key.to_string()));
        rest = &after_open[end + 2..];
    }
    Ok(out)
}

/// Replaces every `{{stepId.field}}` and `{{var.key}}` in `input` with resolved values.
/// Fails fast if any referenced step, variable, or field is missing or empty.
pub fn interpolate(
    input: &str,
    outputs: &BTreeMap<String, BTreeMap<String, String>>,
    vars: &BTreeMap<String, String>,
) -> Result<String> {
    if !input.contains("{{") {
        return Ok(input.to_string());
    }
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        result.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            return Err(PreviewError::TemplateError(format!(
                "unclosed placeholder in `{input}`"
            )));
        };
        let raw_expr = after_open[..end].trim();
        let (ns, key) = parse_placeholder_expr(raw_expr)?;

        let value = if ns == "var" {
            vars.get(key).ok_or_else(|| {
                PreviewError::TemplateError(format!(
                    "missing runtime variable `--var {key}=...` referenced by `{{{{{raw_expr}}}}}`"
                ))
            })?
        } else {
            let step_out = outputs.get(ns).ok_or_else(|| {
                PreviewError::TemplateError(format!(
                    "step `{ns}` has no captured outputs for `{{{{{raw_expr}}}}}`"
                ))
            })?;
            step_out.get(key).ok_or_else(|| {
                PreviewError::TemplateError(format!(
                    "step `{ns}` did not emit field `{key}` referenced by `{{{{{raw_expr}}}}}`"
                ))
            })?
        };

        result.push_str(value);
        rest = &after_open[end + 2..];
    }
    result.push_str(rest);
    Ok(result)
}

fn parse_placeholder_expr(raw: &str) -> Result<(&str, &str)> {
    let Some((ns, key)) = raw.split_once('.') else {
        return Err(PreviewError::TemplateError(format!(
            "placeholder `{{{{{raw}}}}}` must use `{{{{stepId.field}}}}` or `{{{{var.key}}}}` form"
        )));
    };
    let ns = ns.trim();
    let key = key.trim();
    if ns.is_empty() || key.is_empty() {
        return Err(PreviewError::TemplateError(format!(
            "placeholder `{{{{{raw}}}}}` has an empty namespace or field"
        )));
    }
    Ok((ns, key))
}

/// Flattens top-level and dotted nested scalar values from a JSON object into string fields.
pub fn flatten_json_object(value: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Value::Object(map) = value {
        flatten_map(map, "", &mut out);
    }
    out
}

fn flatten_map(
    map: &serde_json::Map<String, Value>,
    prefix: &str,
    out: &mut BTreeMap<String, String>,
) {
    for (k, v) in map {
        let full_key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::String(s) => {
                out.insert(full_key, s.clone());
            }
            Value::Number(n) => {
                out.insert(full_key, n.to_string());
            }
            Value::Bool(b) => {
                out.insert(full_key, b.to_string());
            }
            Value::Object(nested) => {
                flatten_map(nested, &full_key, out);
            }
            Value::Null | Value::Array(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn interpolates_step_outputs_and_vars() {
        let mut outputs = BTreeMap::new();
        outputs.insert(
            "box".to_string(),
            BTreeMap::from([
                ("url".to_string(), "http://127.0.0.1:53506".to_string()),
                ("accessKey".to_string(), "abc/123+xyz=".to_string()),
            ]),
        );
        let vars = BTreeMap::from([("preset".to_string(), "stress-layout".to_string())]);

        assert_eq!(
            interpolate("{{box.url}}", &outputs, &vars).unwrap(),
            "http://127.0.0.1:53506"
        );
        assert_eq!(
            interpolate("key={{box.accessKey}}&p={{var.preset}}", &outputs, &vars).unwrap(),
            "key=abc/123+xyz=&p=stress-layout"
        );
    }

    #[test]
    fn rejects_unclosed_or_missing_placeholder() {
        let outputs = BTreeMap::new();
        let vars = BTreeMap::new();
        assert!(extract_placeholders("{{box.url").is_err());
        assert!(extract_placeholders("{{bad}}").is_err());
        assert!(interpolate("{{box.url}}", &outputs, &vars).is_err());
        assert!(interpolate("{{var.missing}}", &outputs, &vars).is_err());
    }

    #[test]
    fn flattens_top_level_and_nested_scalars() {
        let flat = flatten_json_object(&json!({
            "url": "http://127.0.0.1:8080",
            "port": 8080,
            "headless": true,
            "nested": { "token": "xyz" },
            "ignoredNull": null,
            "ignoredArr": [1, 2]
        }));
        assert_eq!(
            flat.get("url").map(String::as_str),
            Some("http://127.0.0.1:8080")
        );
        assert_eq!(flat.get("port").map(String::as_str), Some("8080"));
        assert_eq!(flat.get("headless").map(String::as_str), Some("true"));
        assert_eq!(flat.get("nested.token").map(String::as_str), Some("xyz"));
        assert!(!flat.contains_key("ignoredNull"));
        assert!(!flat.contains_key("ignoredArr"));
    }
}
