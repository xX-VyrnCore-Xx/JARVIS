//! REQ-SECURITY-004: known-vulnerability scan of every locked dependency (Cargo, uv, pnpm), without this
//! tool ever touching the network. `queries` prints the request a CI step sends to the OSV service
//! (public package names and versions only); `check` reads the answers and fails on any advisory that is
//! not covered by a dated, justified allowance. Fail closed: a response that does not match the request,
//! cannot be parsed or is missing is an error, never a pass.

use crate::sbom::{components, Component};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub const CHUNK: usize = 500;

fn osv_name(eco: &str) -> &'static str {
    match eco {
        "cargo" => "crates.io",
        "pypi" => "PyPI",
        _ => "npm",
    }
}

/// What is looked up: every locked component except this repository's own crates.
pub fn subjects(root: &Path) -> Result<Vec<Component>, String> {
    let (mut all, _) = components(root)?;
    all.retain(|c| {
        !(c.ecosystem == "cargo" && c.name.starts_with("jarvis-")) && !c.version.is_empty()
    });
    Ok(all)
}

pub fn chunks(root: &Path) -> Result<usize, String> {
    Ok(subjects(root)?.len().div_ceil(CHUNK))
}

/// The OSV `querybatch` request for chunk `i` (0-based).
pub fn queries(root: &Path, i: usize) -> Result<String, String> {
    let s = subjects(root)?;
    let part: Vec<Value> = s
        .iter()
        .skip(i * CHUNK)
        .take(CHUNK)
        .map(|c| json!({"package": {"name": c.name, "ecosystem": osv_name(c.ecosystem)}, "version": c.version}))
        .collect();
    if part.is_empty() {
        return Err(format!("no chunk {i}"));
    }
    Ok(json!({ "queries": part }).to_string())
}

/// `ID | reason | until YYYY-MM-DD`, one per line; blank lines and `#` comments are ignored.
#[derive(Debug, PartialEq, Eq)]
pub struct Allowance {
    pub id: String,
    pub reason: String,
    pub until: (i64, u32, u32),
}

pub fn parse_allowances(text: &str) -> Result<Vec<Allowance>, String> {
    let mut out = vec![];
    for (n, l) in text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())) {
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = l.split('|').map(str::trim).collect();
        let [id, reason, until] = parts[..] else {
            return Err(format!(
                "line {n}: expected `ID | reason | until YYYY-MM-DD`"
            ));
        };
        let d = until
            .strip_prefix("until ")
            .ok_or(format!("line {n}: the third field starts with `until `"))?;
        let nums: Vec<i64> = d.split('-').filter_map(|x| x.parse().ok()).collect();
        let [y, m, dd] = nums[..] else {
            return Err(format!("line {n}: bad date"));
        };
        if id.is_empty() || reason.len() < 10 || !(1..=12).contains(&m) || !(1..=31).contains(&dd) {
            return Err(format!(
                "line {n}: an allowance needs an id, a real reason and a valid date"
            ));
        }
        out.push(Allowance {
            id: id.into(),
            reason: reason.into(),
            until: (y, m as u32, dd as u32),
        });
    }
    Ok(out)
}

/// The vulnerabilities in one OSV `querybatch` answer, in request order.
fn answers(text: &str) -> Result<Vec<Vec<String>>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("response is not JSON: {e}"))?;
    let results = v
        .get("results")
        .and_then(Value::as_array)
        .ok_or("response has no `results`")?;
    results
        .iter()
        .map(|r| {
            Ok(r.get("vulns")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("id").and_then(Value::as_str).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default())
        })
        .collect()
}

/// Compare the answers (one file per chunk, in order) with the locked components.
pub fn check(
    root: &Path,
    responses: &[String],
    allow: Option<&str>,
    today: (i64, u32, u32),
) -> Vec<String> {
    let mut errs = vec![];
    let subjects = match subjects(root) {
        Ok(s) => s,
        Err(e) => return vec![e],
    };
    let allowances = match allow.map(parse_allowances).transpose() {
        Ok(a) => a.unwrap_or_default(),
        Err(e) => return vec![format!("allowances: {e}")],
    };
    let want = subjects.len().div_ceil(CHUNK);
    if responses.len() != want {
        return vec![format!(
            "expected {want} response file(s), got {}",
            responses.len()
        )];
    }
    let mut used = std::collections::BTreeSet::new();
    for (ci, text) in responses.iter().enumerate() {
        let part = &subjects[ci * CHUNK..((ci + 1) * CHUNK).min(subjects.len())];
        let got = match answers(text) {
            Ok(g) => g,
            Err(e) => {
                errs.push(format!("response {ci}: {e}"));
                continue;
            }
        };
        if got.len() != part.len() {
            errs.push(format!(
                "response {ci} has {} results for {} queries",
                got.len(),
                part.len()
            ));
            continue;
        }
        for (c, ids) in part.iter().zip(got) {
            for id in ids {
                match allowances.iter().find(|a| a.id == id) {
                    Some(a) if a.until >= today => {
                        used.insert(a.id.clone());
                    }
                    Some(a) => errs.push(format!(
                        "{} {} is affected by {id}; its allowance expired on {}-{:02}-{:02}",
                        c.name, c.version, a.until.0, a.until.1, a.until.2
                    )),
                    None => errs.push(format!(
                        "{} {} ({}) is affected by {id}",
                        c.name,
                        c.version,
                        osv_name(c.ecosystem)
                    )),
                }
            }
        }
    }
    for a in &allowances {
        if !used.contains(&a.id) && a.until >= today && !errs.iter().any(|e| e.contains(&a.id)) {
            errs.push(format!(
                "allowance for {} is not needed (nothing is affected): remove it",
                a.id
            ));
        }
    }
    errs
}

/// Today as (year, month, day) in UTC.
pub fn today() -> (i64, u32, u32) {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn read_all(paths: &[String]) -> Result<Vec<String>, String> {
    paths
        .iter()
        .map(|p| fs::read_to_string(p).map_err(|e| format!("{p}: {e}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    const LOCK: &str = "[[package]]\nname = \"jarvis-x\"\nversion = \"0.0.1\"\n\n[[package]]\nname = \"left-pad\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\n[[package]]\nname = \"right-pad\"\nversion = \"2.1.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n";
    const PNPM: &str = "packages:\n  react@19.3.1:\n    resolution: {integrity: sha512-abc}\n";
    const TODAY: (i64, u32, u32) = (2026, 12, 2);

    fn root() -> std::path::PathBuf {
        let r = tmp();
        write(&r, "Cargo.lock", LOCK);
        write(&r, "apps/desktop/pnpm-lock.yaml", PNPM);
        r
    }

    fn resp(vulns: &[&[&str]]) -> String {
        json!({"results": vulns.iter().map(|v| if v.is_empty() { json!({}) } else { json!({"vulns": v.iter().map(|id| json!({"id": id, "modified": "2026-01-01T00:00:00Z"})).collect::<Vec<_>>()}) }).collect::<Vec<_>>()}).to_string()
    }

    #[test]
    fn queries_cover_every_locked_component_except_our_own_crates() {
        let r = root();
        let s = subjects(&r).unwrap();
        let names: Vec<&str> = s.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["left-pad", "right-pad", "react"],
            "cargo components, then npm; our own crate is left out"
        );
        assert!(!names.contains(&"jarvis-x"));
        let q: Value = serde_json::from_str(&queries(&r, 0).unwrap()).unwrap();
        let q = q["queries"].as_array().unwrap();
        assert_eq!(q.len(), 3);
        assert!(q.iter().any(|x| x["package"]["ecosystem"] == "crates.io"
            && x["package"]["name"] == "left-pad"
            && x["version"] == "1.0.0"));
        assert!(q
            .iter()
            .any(|x| x["package"]["ecosystem"] == "npm" && x["package"]["name"] == "react"));
        assert!(queries(&r, 1).is_err());
        assert_eq!(chunks(&r).unwrap(), 1);
    }

    #[test]
    fn test_security_004_a_known_vulnerable_dependency_fails_the_gate() {
        let r = root();
        let clean = resp(&[&[], &[], &[]]);
        assert_eq!(check(&r, &[clean], None, TODAY), Vec::<String>::new());
        let order: Vec<String> = subjects(&r)
            .unwrap()
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let at = order.iter().position(|n| n == "left-pad").unwrap();
        let mut v: Vec<&[&str]> = vec![&[], &[], &[]];
        v[at] = &["RUSTSEC-2099-0001"];
        let e = check(&r, &[resp(&v)], None, TODAY);
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(
            e[0].contains("left-pad 1.0.0")
                && e[0].contains("RUSTSEC-2099-0001")
                && e[0].contains("crates.io"),
            "{e:?}"
        );
    }

    #[test]
    fn a_dated_justified_allowance_covers_an_advisory_until_it_expires() {
        let r = root();
        let order: Vec<String> = subjects(&r)
            .unwrap()
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let at = order.iter().position(|n| n == "right-pad").unwrap();
        let mut v: Vec<&[&str]> = vec![&[], &[], &[]];
        v[at] = &["GHSA-xxxx-yyyy-zzzz"];
        let r1 = resp(&v);
        let allow = "# reviewed\nGHSA-xxxx-yyyy-zzzz | not reachable: the vulnerable function is never called | until 2027-03-01\n";
        assert_eq!(
            check(&r, std::slice::from_ref(&r1), Some(allow), TODAY),
            Vec::<String>::new()
        );
        let e = check(&r, std::slice::from_ref(&r1), Some(allow), (2027, 3, 2));
        assert!(e.iter().any(|m| m.contains("allowance expired")), "{e:?}");
        // An allowance that no longer matches anything must be removed.
        let e = check(&r, &[resp(&[&[], &[], &[]])], Some(allow), TODAY);
        assert!(e.iter().any(|m| m.contains("not needed")), "{e:?}");
        // Malformed or lazy allowances are refused.
        for bad in [
            "ID | short | until 2027-01-01",
            "ID | a long enough reason | 2027-01-01",
            "ID | a long enough reason | until 2027-13-01",
            " | a long enough reason | until 2027-01-01",
            "only one field",
        ] {
            assert!(
                check(&r, std::slice::from_ref(&r1), Some(bad), TODAY)[0]
                    .starts_with("allowances:"),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_missing_wrong_sized_or_unreadable_answer_is_never_a_pass() {
        let r = root();
        assert!(check(&r, &[], None, TODAY)[0].contains("expected 1 response"));
        assert!(check(&r, &["{}".into()], None, TODAY)[0].contains("no `results`"));
        assert!(check(&r, &["not json".into()], None, TODAY)[0].contains("not JSON"));
        assert!(check(&r, &[resp(&[&[]])], None, TODAY)[0].contains("1 results for 3 queries"));
        assert!(
            check(&r, &[resp(&[&[], &[], &[]]), resp(&[&[]])], None, TODAY)[0]
                .contains("expected 1 response")
        );
        assert!(
            !check(&tmp(), &[], None, TODAY).is_empty(),
            "no lockfiles is an error"
        );
    }

    #[test]
    fn dates_are_computed_correctly() {
        let t = today();
        assert!(t.0 >= 2026 && (1..=12).contains(&t.1) && (1..=31).contains(&t.2));
    }
}
