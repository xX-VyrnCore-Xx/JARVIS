//! Tool manifest: what a tool is, what it may touch and how it is called (REQ-TOOLS-SKILLS-002).

use crate::catalog::Category;
use crate::schema::check_schema;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::policy::Risk;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effects {
    Read,
    Write,
    External,
}

/// Whether a catalog entry can run today. Anything but `Implemented` is refused at dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Implemented,
    Planned,
    Unavailable,
}

impl Status {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Implemented => "implemented",
            Self::Planned => "planned",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub category: Category,
    pub risk: Risk,
    pub effects: Effects,
    pub scopes: Vec<String>,
    pub timeout_ms: u64,
    pub status: Status,
    pub input_schema: Value,
    pub output_schema: Value,
}

fn bad(m: impl Into<String>) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn id_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.split('.').count() >= 2
        && s.split('.').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

fn semver_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split('.').collect();
    p.len() == 3
        && p.iter()
            .all(|x| !x.is_empty() && x.len() <= 9 && x.bytes().all(|b| b.is_ascii_digit()))
}

impl Manifest {
    /// Parse and validate a manifest; every failure is `INVALID_ARGUMENT` and never echoes content.
    pub fn parse(text: &str) -> Result<Self, JarvisError> {
        let v: Value = serde_json::from_str(text).map_err(|_| bad("manifest is not JSON"))?;
        let o = v
            .as_object()
            .ok_or_else(|| bad("manifest must be an object"))?;
        const KEYS: [&str; 10] = [
            "id",
            "version",
            "category",
            "risk",
            "effects",
            "scopes",
            "timeout_ms",
            "status",
            "input_schema",
            "output_schema",
        ];
        if let Some(k) = o.keys().find(|k| !KEYS.contains(&k.as_str())) {
            return Err(bad(format!("unknown manifest field `{k}`")));
        }
        let s = |k: &str| {
            o.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| bad(format!("`{k}` is required")))
        };
        let id = s("id")?;
        if !id_ok(id) {
            return Err(bad("invalid tool id"));
        }
        let version = s("version")?;
        if !semver_ok(version) {
            return Err(bad("version must be MAJOR.MINOR.PATCH"));
        }
        let category = Category::parse(s("category")?).ok_or_else(|| bad("unknown category"))?;
        let risk = Risk::parse(s("risk")?).ok_or_else(|| bad("unknown risk class"))?;
        let effects = match s("effects")? {
            "read" => Effects::Read,
            "write" => Effects::Write,
            "external" => Effects::External,
            _ => return Err(bad("unknown effects")),
        };
        let status = match s("status")? {
            "implemented" => Status::Implemented,
            "planned" => Status::Planned,
            "unavailable" => Status::Unavailable,
            _ => return Err(bad("unknown status")),
        };
        let scopes: Vec<String> = o
            .get("scopes")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("`scopes` is required"))?
            .iter()
            .map(|x| x.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(|| bad("scopes must be strings"))?;
        if scopes.is_empty()
            || scopes.len() > 16
            || scopes.iter().any(|x| x.is_empty() || x.len() > 64)
        {
            return Err(bad("scopes must be 1 to 16 short names"));
        }
        let timeout_ms = o
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .filter(|t| (1..=300_000).contains(t))
            .ok_or_else(|| bad("timeout_ms must be 1 to 300000"))?;
        if effects != Effects::Read && risk < Risk::R2 {
            return Err(bad("a tool with effects cannot be classed below R2"));
        }
        let input_schema = o
            .get("input_schema")
            .cloned()
            .ok_or_else(|| bad("`input_schema` is required"))?;
        let output_schema = o
            .get("output_schema")
            .cloned()
            .ok_or_else(|| bad("`output_schema` is required"))?;
        for sc in [&input_schema, &output_schema] {
            check_schema(sc).map_err(bad)?;
            if sc["type"] != "object" {
                return Err(bad("schemas describe objects"));
            }
        }
        Ok(Self {
            id: id.into(),
            version: version.into(),
            category,
            risk,
            effects,
            scopes,
            timeout_ms,
            status,
            input_schema,
            output_schema,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn good() -> String {
        r#"{"id":"fs.list","version":"1.0.0","category":"file_system","risk":"R0","effects":"read",
        "scopes":["fixture:read"],"timeout_ms":5000,"status":"implemented",
        "input_schema":{"type":"object","properties":{"path":{"type":"string","format":"path"}},"required":["path"],"additionalProperties":false},
        "output_schema":{"type":"object","properties":{"entries":{"type":"array","items":{"type":"string"}}},"required":["entries"],"additionalProperties":false}}"#
            .into()
    }

    #[test]
    fn the_specification_example_parses() {
        let m = Manifest::parse(&good()).unwrap();
        assert_eq!(
            (m.id.as_str(), m.risk, m.timeout_ms),
            ("fs.list", Risk::R0, 5000)
        );
        assert_eq!(m.category, Category::FileSystem);
    }

    #[test]
    fn each_invalid_field_is_refused() {
        let g = good();
        for (from, to) in [
            ("\"fs.list\"", "\"FS List\""),
            ("\"fs.list\"", "\"list\""),
            ("1.0.0", "1.0"),
            ("file_system", "nothing"),
            ("\"R0\"", "\"R9\""),
            ("\"read\"", "\"delete\""),
            ("\"implemented\"", "\"done\""),
            ("[\"fixture:read\"]", "[]"),
            ("5000", "0"),
            ("5000", "999999"),
            ("\"id\"", "\"idd\""),
            ("\"read\"", "\"write\""),
        ] {
            let t = g.replacen(from, to, 1);
            assert!(Manifest::parse(&t).is_err(), "{from} -> {to}");
        }
        assert!(Manifest::parse("not json").is_err());
        assert!(Manifest::parse("[]").is_err());
        let extra = g.replacen('{', "{\"x\":1,", 1);
        assert!(Manifest::parse(&extra).is_err());
    }
}
