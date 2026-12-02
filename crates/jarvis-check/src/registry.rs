//! REQ-REQUIREMENTS-001 / REQ-ACCEPTANCE-CRITERIA-001 / REQ-TESTING-001:
//! registry <-> owning spec <-> backlog consistency and evidence references.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const HEADER: &str = "id,title,owner,milestone,status,test,acceptance,evidence";
const STATUSES: [&str; 3] = ["planned", "partial", "implemented"];

pub fn parse_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

pub fn md_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if !matches!(name.as_str(), ".git" | "target" | "dist" | "node_modules") {
                    stack.push(p);
                }
            } else if name.ends_with(".md") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

pub fn check(root: &Path) -> Vec<String> {
    let mut errs = Vec::new();
    let csv_path = root.join("docs/08-planning/REQUIREMENTS.csv");
    let Ok(csv) = fs::read_to_string(&csv_path) else {
        return vec![format!("cannot read {}", csv_path.display())];
    };
    let backlog = fs::read_to_string(root.join("docs/08-planning/BACKLOG.md")).unwrap_or_default();
    let mut lines = csv.lines();
    if lines.next() != Some(HEADER) {
        errs.push(format!("CSV header must be exactly: {HEADER}"));
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (i, line) in lines.enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let row = i + 2;
        let f = parse_csv_line(line);
        if f.len() != 8 {
            errs.push(format!("row {row}: expected 8 fields, got {}", f.len()));
            continue;
        }
        let (id, owner, ms, status, test, acc, ev) =
            (&f[0], &f[2], &f[3], &f[4], &f[5], &f[6], &f[7]);
        *seen.entry(id.clone()).or_default() += 1;
        if !id.starts_with("REQ-") {
            errs.push(format!("{id}: id must start with REQ-"));
        }
        if *test != id.replacen("REQ-", "TEST-", 1) {
            errs.push(format!(
                "{id}: test id '{test}' does not match requirement id"
            ));
        }
        if acc.trim().is_empty() {
            errs.push(format!("{id}: missing acceptance criterion"));
        }
        let ms_ok = ms
            .strip_prefix('M')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| n <= 10);
        if !ms_ok {
            errs.push(format!("{id}: invalid milestone '{ms}'"));
        }
        if !STATUSES.contains(&status.as_str()) {
            errs.push(format!("{id}: invalid status '{status}'"));
        }
        // Owning spec must contain exactly one heading and the matching acceptance line.
        match fs::read_to_string(root.join("docs").join(owner)) {
            Err(_) => errs.push(format!("{id}: owner doc docs/{owner} not found")),
            Ok(doc) => {
                let h = format!("### {id} ");
                if doc.matches(&h).count() != 1 {
                    errs.push(format!("{id}: owner doc must define it exactly once"));
                }
                if !doc.contains(&format!("**Acceptance ({test}):**")) {
                    errs.push(format!("{id}: owner doc lacks '**Acceptance ({test}):**'"));
                }
            }
        }
        if backlog.matches(&format!("[{id}](")).count() != 1
            || !backlog.contains(&format!("Evidence: {test}."))
        {
            errs.push(format!(
                "{id}: must map to exactly one backlog task with 'Evidence: {test}.'"
            ));
        }
        // Evidence rule: never claim progress without a reference that cites the test ID.
        match (status.as_str(), ev.is_empty()) {
            ("planned", false) => {
                errs.push(format!("{id}: planned requirement must not cite evidence"))
            }
            ("partial" | "implemented", true) => {
                errs.push(format!("{id}: {status} requires evidence"))
            }
            (_, false) => {
                let path = ev.split('#').next().unwrap_or("");
                match fs::read_to_string(root.join(path)) {
                    Ok(t) if t.contains(test.as_str()) => {}
                    _ => errs.push(format!(
                        "{id}: evidence '{ev}' missing or does not cite {test}"
                    )),
                }
            }
            _ => {}
        }
    }
    for (id, n) in &seen {
        if *n != 1 {
            errs.push(format!("{id}: appears {n} times in registry"));
        }
    }
    // Reverse direction: every normative heading in docs is registered.
    let known: BTreeSet<&String> = seen.keys().collect();
    for p in md_files(&root.join("docs")) {
        let text = fs::read_to_string(&p).unwrap_or_default();
        for l in text.lines().filter_map(|l| l.strip_prefix("### REQ-")) {
            let id = format!("REQ-{}", l.split_whitespace().next().unwrap_or(""));
            if !known.contains(&id) {
                errs.push(format!("{}: {id} not in registry", p.display()));
            }
        }
    }
    errs
}

/// Keeps each spec's `**Status:**` line in sync with the registry (docs must not claim stale status).
/// With `write`, rewrites out-of-date lines; otherwise reports them.
pub fn sync_status(root: &Path, write: bool) -> Vec<String> {
    let csv =
        fs::read_to_string(root.join("docs/08-planning/REQUIREMENTS.csv")).unwrap_or_default();
    let mut by_doc: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for f in csv
        .lines()
        .skip(1)
        .map(parse_csv_line)
        .filter(|f| f.len() == 8)
    {
        let e = by_doc.entry(f[2].clone()).or_default();
        e.0 += 1;
        match f[4].as_str() {
            "implemented" => e.1 += 1,
            "partial" => e.2 += 1,
            _ => {}
        }
    }
    let mut errs = Vec::new();
    for (rel, (n, imp, part)) in by_doc {
        let path = root.join("docs").join(&rel);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(line) = text
            .lines()
            .find(|l| l.starts_with("**Status:** Approved design baseline;"))
        else {
            errs.push(format!("{rel}: no Status line"));
            continue;
        };
        let Some(ms) = line.split("**Primary milestone:**").nth(1) else {
            errs.push(format!("{rel}: Status line lacks Primary milestone"));
            continue;
        };
        let link = if rel.starts_with("08-planning/") {
            "DEVELOPMENT_ROADMAP.md"
        } else {
            "../08-planning/DEVELOPMENT_ROADMAP.md"
        };
        let partial = if part > 0 {
            format!(", {part} partial")
        } else {
            String::new()
        };
        let want = format!(
            "**Status:** Approved design baseline; delivery: {imp}/{n} requirements implemented{partial} ([roadmap]({link})). **Primary milestone:**{ms}"
        );
        if line != want {
            if write {
                let _ = fs::write(&path, text.replacen(line, &want, 1));
            } else {
                errs.push(format!(
                    "{rel}: Status line out of date (run `jarvis-check docs-status --write`)"
                ));
            }
        }
    }
    errs
}

/// A requirement an accepted ADR moves to a later milestone: `Carry-forward: REQ-ID -> Mn | why`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carry {
    pub id: String,
    pub target: String,
    pub adr: String,
}

fn milestone_number(m: &str) -> Option<u8> {
    m.strip_prefix('M')
        .and_then(|n| n.parse().ok())
        .filter(|n| *n <= 10)
}

/// Carry-forward entries from accepted ADRs only (a proposed ADR cannot move work).
pub fn carries(root: &Path) -> Vec<Carry> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(root.join("docs/09-decisions")) else {
        return out;
    };
    let mut files: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    files.sort();
    for p in files {
        let text = fs::read_to_string(&p).unwrap_or_default();
        if !text.lines().any(|l| l.starts_with("Status: Accepted")) {
            continue;
        }
        let adr = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        for l in text
            .lines()
            .filter_map(|l| l.strip_prefix("Carry-forward: "))
        {
            let Some((id, rest)) = l.split_once(" -> ") else {
                continue;
            };
            let target = rest.split('|').next().unwrap_or("").trim();
            out.push(Carry {
                id: id.trim().into(),
                target: target.into(),
                adr: adr.clone(),
            });
        }
    }
    out
}

/// The carry-forward that currently applies to each requirement: when a later ADR carries a
/// requirement again, it supersedes the earlier ADR's target (ADRs are read in numeric order).
fn effective(all: &[Carry]) -> Vec<Carry> {
    let mut out: Vec<Carry> = Vec::new();
    for c in all {
        match out.iter_mut().find(|e| e.id == c.id) {
            Some(e) => *e = c.clone(),
            None => out.push(c.clone()),
        }
    }
    out
}

/// REQ-ROADMAP-001: a milestone may close only when every requirement it owns is implemented, or is
/// partial and explicitly carried to a later milestone by an accepted ADR. Requirements carried *into*
/// the milestone must themselves be implemented. Planned requirements can never be carried.
pub fn milestone_gate(root: &Path, milestone: &str) -> Vec<String> {
    let mut errs = check(root);
    let csv =
        fs::read_to_string(root.join("docs/08-planning/REQUIREMENTS.csv")).unwrap_or_default();
    let rows: Vec<Vec<String>> = csv
        .lines()
        .skip(1)
        .map(parse_csv_line)
        .filter(|f| f.len() == 8)
        .collect();
    let all = carries(root);
    for (i, c) in all.iter().enumerate() {
        if let Some(prev) = all[..i].iter().rev().find(|p| p.id == c.id) {
            if milestone_number(&c.target) < milestone_number(&prev.target) {
                errs.push(format!(
                    "{}: {} was carried to {} by {} and cannot be moved earlier",
                    c.adr, c.id, prev.target, prev.adr
                ));
            }
        }
    }
    let carried = effective(&all);
    let this = milestone_number(milestone);
    for c in &carried {
        match rows.iter().find(|f| f[0] == c.id) {
            None => errs.push(format!(
                "{}: carry-forward of unknown requirement {} ",
                c.adr, c.id
            )),
            Some(f) => {
                let (from, to) = (milestone_number(&f[3]), milestone_number(&c.target));
                if to.is_none() || from.is_none() || to <= from {
                    errs.push(format!(
                        "{}: {} must be carried to a later milestone than {} (got '{}')",
                        c.adr, c.id, f[3], c.target
                    ));
                }
                // An implemented requirement with a carry-forward is a fulfilled promise, not an error.
                if f[4] == "planned" {
                    errs.push(format!("{}: {} is only planned and cannot be carried; deliver at least a partial slice", c.adr, c.id));
                }
            }
        }
    }
    let mut n = 0;
    for f in &rows {
        if f[3] == milestone {
            n += 1;
            let carried_out = carried
                .iter()
                .any(|c| c.id == f[0] && f[4] == "partial" && milestone_number(&c.target) > this);
            if f[4] != "implemented" && !carried_out {
                errs.push(format!(
                    "{}: status '{}' blocks closing {milestone}",
                    f[0], f[4]
                ));
            }
        }
    }
    for c in carried.iter().filter(|c| c.target == milestone) {
        if rows
            .iter()
            .find(|f| f[0] == c.id)
            .is_some_and(|f| f[4] != "implemented")
        {
            errs.push(format!(
                "{}: carried into {milestone} by {} and not yet implemented",
                c.id, c.adr
            ));
        }
    }
    if n == 0 {
        errs.push(format!("no requirements found for milestone {milestone}"));
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    fn fixture(csv_row: &str, doc: &str, backlog: &str) -> PathBuf {
        let r = tmp();
        write(
            &r,
            "docs/08-planning/REQUIREMENTS.csv",
            &format!("{HEADER}\n{csv_row}\n"),
        );
        write(&r, "docs/01-product/X.md", doc);
        write(&r, "docs/08-planning/BACKLOG.md", backlog);
        r
    }
    const ROW: &str = "REQ-X-001,T,01-product/X.md,M0,planned,TEST-X-001,Do it.,";
    const DOC: &str = "### REQ-X-001 — T\n**Acceptance (TEST-X-001):** Do it.\n";
    const BL: &str = "[REQ-X-001](x.md) Evidence: TEST-X-001.\n";

    #[test]
    fn test_requirements_001_good_fixture_passes() {
        assert_eq!(check(&fixture(ROW, DOC, BL)), Vec::<String>::new());
    }

    #[test]
    fn test_requirements_001_duplicate_and_unregistered_fail() {
        let r = fixture(&format!("{ROW}\n{ROW}"), DOC, BL);
        assert!(check(&r).iter().any(|e| e.contains("appears 2 times")));
        let r = fixture(ROW, &format!("{DOC}### REQ-Y-009 — U\n"), BL);
        assert!(check(&r)
            .iter()
            .any(|e| e.contains("REQ-Y-009 not in registry")));
    }

    #[test]
    fn test_testing_001_missing_backlog_mapping_fails() {
        assert!(check(&fixture(ROW, DOC, "nothing\n"))
            .iter()
            .any(|e| e.contains("backlog task")));
    }

    #[test]
    fn test_acceptance_001_status_without_evidence_fails() {
        let row = ROW.replace(",planned,", ",implemented,");
        assert!(check(&fixture(&row, DOC, BL))
            .iter()
            .any(|e| e.contains("requires evidence")));
        let row = ROW
            .replace(",planned,", ",partial,")
            .replace("Do it.,", "Do it.,docs/nope.md");
        assert!(check(&fixture(&row, DOC, BL))
            .iter()
            .any(|e| e.contains("missing or does not cite")));
    }

    #[test]
    fn test_acceptance_001_evidence_must_cite_test_id() {
        let r = fixture(
            &ROW.replace(",planned,", ",partial,")
                .replace("Do it.,", "Do it.,docs/E.md"),
            DOC,
            BL,
        );
        write(&r, "docs/E.md", "unrelated");
        assert!(!check(&r).is_empty());
        write(&r, "docs/E.md", "TEST-X-001 passed");
        assert_eq!(check(&r), Vec::<String>::new());
    }

    #[test]
    fn test_roadmap_001_milestone_blocked_until_implemented() {
        let r = fixture(ROW, DOC, BL);
        assert!(milestone_gate(&r, "M0")
            .iter()
            .any(|e| e.contains("blocks closing M0")));
        let done = ROW
            .replace(",planned,", ",implemented,")
            .replace("Do it.,", "Do it.,docs/E.md");
        let r = fixture(&done, DOC, BL);
        write(&r, "docs/E.md", "TEST-X-001 evidence");
        assert_eq!(milestone_gate(&r, "M0"), Vec::<String>::new());
        assert!(!milestone_gate(&r, "M7").is_empty());
    }

    #[test]
    fn docs_status_lines_track_registry() {
        let r = fixture(ROW, DOC, BL);
        let doc = format!("# X\n\n**Status:** Approved design baseline; implementation not started. **Primary milestone:** M0.\n{DOC}");
        write(&r, "docs/01-product/X.md", &doc);
        assert!(!sync_status(&r, false).is_empty());
        assert!(sync_status(&r, true).is_empty());
        assert!(sync_status(&r, false).is_empty());
        assert!(std::fs::read_to_string(r.join("docs/01-product/X.md"))
            .unwrap()
            .contains("0/1 requirements implemented"));
    }

    fn adr(r: &Path, status: &str, lines: &str) {
        write(
            r,
            "docs/09-decisions/ADR-010.md",
            &format!("# ADR\nStatus: {status}\n{lines}\n"),
        );
    }

    #[test]
    fn test_roadmap_001_accepted_adr_can_carry_partial_requirements_forward() {
        let partial = ROW
            .replace(",planned,", ",partial,")
            .replace("Do it.,", "Do it.,docs/E.md");
        let r = fixture(&partial, DOC, BL);
        write(&r, "docs/E.md", "TEST-X-001 partial evidence");
        assert!(milestone_gate(&r, "M0")
            .iter()
            .any(|e| e.contains("blocks closing")));
        adr(&r, "Proposed", "Carry-forward: REQ-X-001 -> M2 | gap");
        assert!(
            milestone_gate(&r, "M0")
                .iter()
                .any(|e| e.contains("blocks closing")),
            "a proposed ADR cannot move work"
        );
        adr(&r, "Accepted", "Carry-forward: REQ-X-001 -> M2 | gap");
        assert_eq!(milestone_gate(&r, "M0"), Vec::<String>::new());
        // The carried item then blocks its target milestone until it is implemented.
        assert!(
            milestone_gate(&r, "M2")
                .iter()
                .any(|e| e.contains("carried into M2")),
            "{:?}",
            milestone_gate(&r, "M2")
        );
    }

    #[test]
    fn test_roadmap_001_a_later_adr_can_carry_a_requirement_again_but_not_earlier() {
        let partial = ROW
            .replace(",planned,", ",partial,")
            .replace("Do it.,", "Do it.,docs/E.md");
        let r = fixture(&partial, DOC, BL);
        write(&r, "docs/E.md", "TEST-X-001 partial evidence");
        adr(&r, "Accepted", "Carry-forward: REQ-X-001 -> M2 | first");
        assert!(milestone_gate(&r, "M2")
            .iter()
            .any(|e| e.contains("carried into M2")));
        write(
            &r,
            "docs/09-decisions/ADR-011.md",
            "# ADR\nStatus: Accepted\nCarry-forward: REQ-X-001 -> M4 | again\n",
        );
        assert!(
            !milestone_gate(&r, "M2")
                .iter()
                .any(|e| e.contains("carried into M2")),
            "the later ADR supersedes the earlier target"
        );
        assert!(milestone_gate(&r, "M4")
            .iter()
            .any(|e| e.contains("carried into M4 by ADR-011")));
        write(
            &r,
            "docs/09-decisions/ADR-012.md",
            "# ADR\nStatus: Accepted\nCarry-forward: REQ-X-001 -> M3 | earlier\n",
        );
        assert!(milestone_gate(&r, "M4")
            .iter()
            .any(|e| e.contains("cannot be moved earlier")));
    }

    #[test]
    fn test_roadmap_001_carry_forward_is_validated() {
        let partial = ROW
            .replace(",planned,", ",partial,")
            .replace("Do it.,", "Do it.,docs/E.md");
        let r = fixture(&partial, DOC, BL);
        write(&r, "docs/E.md", "TEST-X-001 partial evidence");
        for (lines, why) in [
            (
                "Carry-forward: REQ-X-001 -> M0 | same milestone",
                "later milestone",
            ),
            (
                "Carry-forward: REQ-X-001 -> nonsense | bad",
                "later milestone",
            ),
            (
                "Carry-forward: REQ-NOPE-1 -> M2 | unknown",
                "unknown requirement",
            ),
        ] {
            adr(&r, "Accepted", lines);
            assert!(
                milestone_gate(&r, "M0").iter().any(|e| e.contains(why)),
                "{lines}"
            );
        }
        // Planned work cannot be carried; implemented work needs no carry (stale entry is flagged).
        let planned = fixture(ROW, DOC, BL);
        adr(&planned, "Accepted", "Carry-forward: REQ-X-001 -> M2 | gap");
        assert!(milestone_gate(&planned, "M0")
            .iter()
            .any(|e| e.contains("cannot be carried")));
        let done = ROW
            .replace(",planned,", ",implemented,")
            .replace("Do it.,", "Do it.,docs/E.md");
        let r = fixture(&done, DOC, BL);
        write(&r, "docs/E.md", "TEST-X-001 evidence");
        adr(&r, "Accepted", "Carry-forward: REQ-X-001 -> M2 | gap");
        // A fulfilled carry-forward is fine, and it no longer blocks the milestone it was carried to.
        assert_eq!(milestone_gate(&r, "M0"), Vec::<String>::new());
        assert!(!milestone_gate(&r, "M2")
            .iter()
            .any(|e| e.contains("carried into")));
    }

    #[test]
    fn csv_quotes_parse() {
        assert_eq!(
            parse_csv_line(r#"a,"b,c","d""e""#),
            vec!["a", "b,c", "d\"e"]
        );
    }

    #[test]
    fn real_repository_registry_is_consistent() {
        assert_eq!(check(&repo_root()), Vec::<String>::new());
    }
}
