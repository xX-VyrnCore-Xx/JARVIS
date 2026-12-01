//! REQ-TESTING-002: candidate-vs-baseline comparison; regression beyond threshold blocks release.
//! Files are `metric,value` CSV (higher is better), synthetic data only.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn load(p: &Path) -> Result<BTreeMap<String, f64>, String> {
    let t = fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut m = BTreeMap::new();
    for (i, l) in t
        .lines()
        .enumerate()
        .skip(1)
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let (k, v) = l
            .split_once(',')
            .ok_or(format!("{}:{}: bad row", p.display(), i + 1))?;
        let v: f64 = v
            .trim()
            .parse()
            .map_err(|_| format!("{}:{}: bad number", p.display(), i + 1))?;
        if !v.is_finite() {
            return Err(format!("{}:{}: non-finite", p.display(), i + 1));
        }
        m.insert(k.trim().to_string(), v);
    }
    Ok(m)
}

pub fn compare(baseline: &Path, candidate: &Path, threshold: f64) -> Vec<String> {
    let (b, c) = match (load(baseline), load(candidate)) {
        (Ok(b), Ok(c)) => (b, c),
        (Err(e), _) | (_, Err(e)) => return vec![e],
    };
    let mut errs = Vec::new();
    if b.is_empty() {
        errs.push("baseline has no metrics".into());
    }
    for (k, bv) in &b {
        match c.get(k) {
            None => errs.push(format!("{k}: missing from candidate")),
            Some(cv) if bv - cv > threshold => {
                errs.push(format!(
                    "{k}: regression {bv:.4} -> {cv:.4} exceeds threshold {threshold}"
                ));
            }
            _ => {}
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    fn files(b: &str, c: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let d = tmp();
        write(&d, "b.csv", b);
        write(&d, "c.csv", c);
        (d.join("b.csv"), d.join("c.csv"))
    }

    #[test]
    fn test_testing_002_regression_beyond_threshold_blocks() {
        let (b, c) = files(
            "metric,value\na,1.0\nb,0.9\n",
            "metric,value\na,0.8\nb,0.95\n",
        );
        let e = compare(&b, &c, 0.05);
        assert_eq!(e.len(), 1);
        assert!(e[0].starts_with("a: regression"));
    }

    #[test]
    fn test_testing_002_within_threshold_improvement_and_missing() {
        let (b, c) = files("metric,value\na,1.0\n", "metric,value\na,0.99\n");
        assert!(compare(&b, &c, 0.05).is_empty());
        let (b, c) = files("metric,value\na,1.0\n", "metric,value\nz,1.0\n");
        assert!(compare(&b, &c, 0.05).iter().any(|e| e.contains("missing")));
        let (b, c) = files("metric,value\na,1.0\n", "metric,value\na,NaN\n");
        assert!(!compare(&b, &c, 0.05).is_empty());
    }
}
