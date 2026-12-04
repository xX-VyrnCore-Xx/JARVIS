//! Control: correct, export, expire, rebuild, backups (REQ-MEMORY-004, TEST-MEMORY-004, TEST-DATA-003).

use jarvis_contracts::ErrorCode;
use jarvis_memory::{Candidate, MemType, Memory, Query, Sensitivity};
use jarvis_store::Store;

const DAY: i64 = 86_400_000;
const T0: i64 = 1_000 * DAY;

fn setup(tag: &str) -> (Store, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("jmk-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Store::open(&d.join("jarvis.db")).unwrap(), d)
}

fn put(m: &Memory, kind: MemType, body: &str, at: i64) -> String {
    m.propose(
        &Candidate {
            kind,
            scope: "owner".into(),
            actor: "owner".into(),
            body: body.into(),
            source: "user:chat".into(),
            confidence: 80,
            sensitivity: Sensitivity::Normal,
        },
        at,
    )
    .unwrap()
    .id
}

fn find(m: &Memory, text: &str, now: i64) -> Vec<String> {
    let q = Query {
        requester: "owner".into(),
        scope: None,
        text: text.into(),
        limit: 20,
        budget: 100_000,
        now,
    };
    m.search(&q)
        .unwrap()
        .into_iter()
        .map(|h| h.item.body)
        .collect()
}

fn dump(s: &Store) -> Vec<String> {
    s.read(|c| {
        let mut out = Vec::new();
        let mut st = c.prepare("SELECT 't:' || term || ':' || item_id FROM mem_terms UNION ALL SELECT 'v:' || item_id || ':' || hex(vec) FROM mem_vec ORDER BY 1")?;
        for r in st.query_map([], |r| r.get::<_, String>(0))? {
            out.push(r?);
        }
        Ok(out)
    })
    .unwrap()
}

#[test]
fn test_memory_004_delete_clears_source_index_and_results_and_export_shows_provenance() {
    let (s, _) = setup("delete");
    let m = Memory::new(&s, &["user"]);
    let a = put(&m, MemType::Semantic, "badger lives in the garden", T0);
    let b = put(&m, MemType::Semantic, "owl lives in the barn", T0);
    // Export carries provenance, validity and sources, and only what the requester may see.
    let exp = m.export("owner").unwrap();
    assert!(exp.contains("badger lives in the garden") && exp.contains("user:chat"));
    assert!(exp.contains("\"state\":\"current\"") && exp.contains("\"valid_from\""));
    assert!(
        m.export("agent:x").unwrap().contains("[]"),
        "an agent exports nothing of the owner's"
    );
    m.forget(&a, "owner").unwrap();
    assert!(!m.export("owner").unwrap().contains("badger"));
    assert_eq!(find(&m, "badger garden", T0), Vec::<String>::new());
    assert_eq!(find(&m, "owl barn", T0), vec!["owl lives in the barn"]);
    assert!(
        dump(&s).iter().all(|l| !l.contains(&a)),
        "no index entry names the deleted item"
    );
    assert!(dump(&s).iter().any(|l| l.contains(&b)));
}

#[test]
fn test_data_003_the_index_rebuilds_to_the_same_content_and_without_a_deleted_item() {
    let (s, _) = setup("rebuild");
    let m = Memory::new(&s, &["user"]);
    put(&m, MemType::Semantic, "alpha beta gamma", T0);
    let gone = put(&m, MemType::Semantic, "delta epsilon", T0);
    put(&m, MemType::Semantic, "zeta eta theta", T0);
    let before = dump(&s);
    assert_eq!(m.rebuild_index().unwrap(), 3);
    assert_eq!(
        dump(&s),
        before,
        "rebuilding from the source gives the same index"
    );
    // Source gone but index entries left behind (as after a crash or a bad restore) are purged.
    s.write(|tx| {
        tx.execute("DELETE FROM mem_items WHERE id = ?1", [&gone])
            .map(|_| ())
    })
    .ok();
    m.rebuild_index().unwrap();
    assert!(dump(&s).iter().all(|l| !l.contains(&gone)));
    assert!(!find(&m, "delta epsilon", T0).contains(&"delta epsilon".to_string()));
}

#[test]
fn a_correction_keeps_the_old_text_as_history_and_retention_expires_items() {
    let (s, _) = setup("correct");
    let m = Memory::new(&s, &["user"]);
    let old = put(&m, MemType::Semantic, "the meeting is on tuesday", T0);
    let new = m
        .correct(&old, "the meeting is on thursday", "owner", T0 + DAY)
        .unwrap();
    assert_ne!(old, new);
    assert_eq!(
        find(&m, "meeting", T0 + 2 * DAY),
        vec!["the meeting is on thursday"]
    );
    let o = m.get(&old).unwrap().unwrap();
    assert_eq!(o.valid_to, Some(T0 + DAY));
    assert_eq!(
        m.get(&new).unwrap().unwrap().supersedes.as_deref(),
        Some(old.as_str())
    );
    assert_eq!(
        m.correct(&old, "again", "agent:x", T0).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        m.correct("mem-nope", "x", "owner", T0).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    // Working memory is kept a day: after that the sweep deletes it and its index entries.
    let w = put(&m, MemType::Working, "scratch idea", T0);
    assert_eq!(m.expire(T0 + DAY / 2).unwrap(), 0);
    assert_eq!(m.expire(T0 + 2 * DAY).unwrap(), 1);
    assert!(m.get(&w).unwrap().is_none());
    assert!(dump(&s).iter().all(|l| !l.contains(&w)));
}

#[test]
fn old_backups_expire_and_nothing_else_is_touched() {
    let (s, d) = setup("backups");
    let _ = &s;
    let dir = d.join("backups");
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("jarvis-backup-1.db");
    let fresh = dir.join("jarvis-backup-2.db");
    let other = dir.join("notes.txt");
    for f in [&old, &fresh, &other] {
        std::fs::write(f, b"x").unwrap();
    }
    let t = std::time::SystemTime::now();
    let set = |f: &std::path::Path, age_days: u64| {
        let file = std::fs::File::options().write(true).open(f).unwrap();
        file.set_modified(t - std::time::Duration::from_secs(age_days * 86_400))
            .unwrap();
    };
    set(&old, 40);
    set(&fresh, 2);
    set(&other, 400);
    let n = jarvis_memory::expire_backups(&dir, 30, t).unwrap();
    assert_eq!(n, 1);
    assert!(!old.exists() && fresh.exists() && other.exists());
    assert!(jarvis_memory::expire_backups(&d.join("missing"), 30, t).is_err());
    assert!(
        jarvis_memory::expire_backups(&dir, 0, t).is_err(),
        "a zero-day policy is refused"
    );
}
