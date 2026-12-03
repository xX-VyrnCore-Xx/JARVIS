//! A small, strict JSON-schema subset. Unknown keywords make a schema invalid (fail closed), and
//! every object schema must say `additionalProperties: false`, so nothing unexpected slips through.

use serde_json::Value;

const MAX_DEPTH: usize = 16;
const KEYWORDS: [&str; 13] = [
    "type",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "maxLength",
    "minLength",
    "maxItems",
    "minimum",
    "maximum",
    "enum",
    "format",
    "description",
];

/// Check that a schema only uses the supported subset and is closed.
pub fn check_schema(schema: &Value) -> Result<(), String> {
    check(schema, 0)
}

fn check(s: &Value, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("schema too deep".into());
    }
    let o = s.as_object().ok_or("schema must be an object")?;
    if let Some(k) = o.keys().find(|k| !KEYWORDS.contains(&k.as_str())) {
        return Err(format!("unsupported schema keyword `{k}`"));
    }
    let ty = o
        .get("type")
        .and_then(Value::as_str)
        .ok_or("schema needs a type")?;
    match ty {
        "object" => {
            if o.get("additionalProperties") != Some(&Value::Bool(false)) {
                return Err("object schemas must set additionalProperties to false".into());
            }
            let props = o
                .get("properties")
                .and_then(Value::as_object)
                .ok_or("object schema needs properties")?;
            for p in props.values() {
                check(p, depth + 1)?;
            }
            if let Some(r) = o.get("required") {
                let r = r.as_array().ok_or("required must be a list")?;
                for n in r {
                    let n = n.as_str().ok_or("required names must be strings")?;
                    if !props.contains_key(n) {
                        return Err(format!("required `{n}` is not a property"));
                    }
                }
            }
        }
        "array" => check(o.get("items").ok_or("array schema needs items")?, depth + 1)?,
        "string" | "integer" | "number" | "boolean" => {}
        other => return Err(format!("unsupported type `{other}`")),
    }
    if let Some(f) = o.get("format") {
        if f != "path" || ty != "string" {
            return Err("only string format `path` is supported".into());
        }
    }
    Ok(())
}

/// Validate a value against a checked schema; the error names the failing place, never the value.
pub fn validate(schema: &Value, v: &Value) -> Result<(), String> {
    walk(schema, v, "$", 0)
}

fn walk(s: &Value, v: &Value, at: &str, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("{at}: too deep"));
    }
    let ty = s["type"].as_str().unwrap_or("");
    let ok = match ty {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        _ => false,
    };
    if !ok {
        return Err(format!("{at}: expected {ty}"));
    }
    if let Some(e) = s.get("enum").and_then(Value::as_array) {
        if !e.contains(v) {
            return Err(format!("{at}: not an allowed value"));
        }
    }
    match ty {
        "object" => {
            let obj = v.as_object().expect("checked above");
            let props = s["properties"].as_object().expect("checked schema");
            for k in obj.keys() {
                if !props.contains_key(k) {
                    return Err(format!("{at}: unexpected field `{k}`"));
                }
            }
            for r in s["required"].as_array().into_iter().flatten() {
                let n = r.as_str().unwrap_or("");
                if !obj.contains_key(n) {
                    return Err(format!("{at}: missing `{n}`"));
                }
            }
            for (k, x) in obj {
                walk(&props[k], x, &format!("{at}.{k}"), depth + 1)?;
            }
        }
        "array" => {
            let a = v.as_array().expect("checked above");
            if let Some(m) = s.get("maxItems").and_then(Value::as_u64) {
                if a.len() as u64 > m {
                    return Err(format!("{at}: too many items"));
                }
            }
            for (i, x) in a.iter().enumerate() {
                walk(&s["items"], x, &format!("{at}[{i}]"), depth + 1)?;
            }
        }
        "string" => {
            let n = v.as_str().expect("checked above").chars().count() as u64;
            if s.get("maxLength")
                .and_then(Value::as_u64)
                .is_some_and(|m| n > m)
            {
                return Err(format!("{at}: too long"));
            }
            if s.get("minLength")
                .and_then(Value::as_u64)
                .is_some_and(|m| n < m)
            {
                return Err(format!("{at}: too short"));
            }
        }
        "integer" | "number" => {
            let x = v.as_f64().unwrap_or(f64::NAN);
            if s.get("minimum")
                .and_then(Value::as_f64)
                .is_some_and(|m| x < m)
                || s.get("maximum")
                    .and_then(Value::as_f64)
                    .is_some_and(|m| x > m)
            {
                return Err(format!("{at}: out of range"));
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({"type":"object","additionalProperties":false,
            "properties":{"path":{"type":"string","format":"path","maxLength":20},
                          "n":{"type":"integer","minimum":1,"maximum":5},
                          "tags":{"type":"array","maxItems":2,"items":{"type":"string","enum":["a","b"]}}},
            "required":["path"]})
    }

    #[test]
    fn a_good_value_passes_and_each_violation_is_named() {
        let s = schema();
        check_schema(&s).unwrap();
        validate(&s, &json!({"path":"/x","n":3,"tags":["a"]})).unwrap();
        for (bad, want) in [
            (json!({}), "missing `path`"),
            (json!({"path":"/x","extra":1}), "unexpected field `extra`"),
            (json!({"path":7}), "expected string"),
            (json!({"path":"/x","n":0}), "out of range"),
            (json!({"path":"/x","n":6}), "out of range"),
            (json!({"path":"/x","n":1.5}), "expected integer"),
            (json!({"path":"/x","tags":["a","b","a"]}), "too many items"),
            (json!({"path":"/x","tags":["c"]}), "not an allowed value"),
            (json!({"path":"/aaaaaaaaaaaaaaaaaaaaaaaa"}), "too long"),
            (json!([]), "expected object"),
        ] {
            let e = validate(&s, &bad).unwrap_err();
            assert!(e.contains(want), "{bad}: {e}");
        }
    }

    #[test]
    fn an_error_never_echoes_the_offending_value() {
        let e = validate(&schema(), &json!({"path":"/x","tags":["TOPSECRET"]})).unwrap_err();
        assert!(!e.contains("TOPSECRET"), "{e}");
    }

    #[test]
    fn open_or_unsupported_schemas_are_refused() {
        for bad in [
            json!({"type":"object","properties":{}}),
            json!({"type":"object","additionalProperties":true,"properties":{}}),
            json!({"type":"object","additionalProperties":false,"properties":{},"$ref":"x"}),
            json!({"type":"null"}),
            json!({"type":"array"}),
            json!({"type":"string","format":"email"}),
            json!({"type":"object","additionalProperties":false,"properties":{},"required":["z"]}),
            json!("string"),
        ] {
            assert!(check_schema(&bad).is_err(), "{bad}");
        }
        let mut deep = json!({"type":"string"});
        for _ in 0..20 {
            deep = json!({"type":"array","items":deep});
        }
        assert!(check_schema(&deep).is_err());
    }
}
