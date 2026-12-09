//! The files tool, read side (ADR-035): `fs.read` and `fs.search` inside the owner's folders, and the
//! files that stay locked even there. Synthetic files only.

use jarvis_contracts::ErrorCode;
use jarvis_security::policy::{Engine, Grant, Provenance};
use jarvis_tools::{builtin, Call, Registry};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const NOW: i64 = 1_000;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jfiles-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn run(reg: &Registry, root: &Path, tool: &str, args: Value) -> Result<Value, ErrorCode> {
    let mut e = Engine::new();
    for s in reg.specs() {
        e.register(s);
    }
    e.grant(Grant {
        actor: "owner".into(),
        tool: tool.into(),
        scope: root.to_string_lossy().into_owned(),
        expires_at_ms: 10_000,
        required_context: vec![],
    });
    let call = Call {
        actor: "owner".into(),
        tool: tool.into(),
        args,
        provenance: Provenance::Owner,
        context: BTreeSet::new(),
    };
    reg.dispatch(&e, &call, NOW)
        .map(|o| o.data)
        .map_err(|e| e.code)
}

fn p(root: &Path, rel: &str) -> String {
    if rel.is_empty() {
        return root.to_string_lossy().into_owned();
    }
    root.join(rel).to_string_lossy().into_owned()
}

#[test]
fn fs_read_returns_text_with_its_size_and_whether_the_end_was_reached() {
    let root = dir("read");
    std::fs::write(root.join("a.txt"), "ciao mondo\nseconda riga\n").unwrap();
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let all = run(&reg, &root, "fs.read", json!({"path": p(&root, "a.txt")})).unwrap();
    assert_eq!(all["text"], "ciao mondo\nseconda riga\n");
    assert_eq!(all["eof"], true);
    assert_eq!(all["size"], 24);
    let part = run(
        &reg,
        &root,
        "fs.read",
        json!({"path": p(&root, "a.txt"), "offset": 5, "length": 5}),
    )
    .unwrap();
    assert_eq!(part["text"], "mondo");
    assert_eq!(part["eof"], false);
}

#[test]
fn fs_read_never_cuts_a_character_in_half() {
    let root = dir("utf8");
    std::fs::write(root.join("u.txt"), "àèì").unwrap(); // two bytes each
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let r = run(
        &reg,
        &root,
        "fs.read",
        json!({"path": p(&root, "u.txt"), "length": 3}),
    )
    .unwrap();
    assert_eq!(r["text"], "à");
    assert_eq!(r["eof"], false);
}

#[test]
fn fs_read_refuses_binary_oversized_requests_and_non_files() {
    let root = dir("refuse");
    std::fs::write(root.join("bin.dat"), [0u8, 1, 2, 255, 254]).unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    assert_eq!(
        run(&reg, &root, "fs.read", json!({"path": p(&root, "bin.dat")})),
        Err(ErrorCode::CapabilityUnavailable)
    );
    assert_eq!(
        run(&reg, &root, "fs.read", json!({"path": p(&root, "sub")})),
        Err(ErrorCode::CapabilityUnavailable)
    );
    assert_eq!(
        run(
            &reg,
            &root,
            "fs.read",
            json!({"path": p(&root, "bin.dat"), "length": 262_145})
        ),
        Err(ErrorCode::InvalidArgument)
    );
    assert_eq!(
        run(
            &reg,
            &root,
            "fs.read",
            json!({"path": p(&root, "missing.txt")})
        ),
        Err(ErrorCode::InvalidArgument)
    );
}

#[test]
fn secrets_stay_locked_inside_an_allowed_folder() {
    let root = dir("locked");
    for f in [
        ".env",
        ".env.local",
        "server.pem",
        "id_rsa",
        "id_ed25519.pub",
        "vault.kdbx",
        "cert.pfx",
        "login.token",
        "credentials.json",
        "Credentials",
        "UPPER.PEM",
    ] {
        std::fs::write(root.join(f), "segreto").unwrap();
    }
    std::fs::create_dir_all(root.join(".ssh")).unwrap();
    std::fs::write(root.join(".ssh/known_hosts"), "x").unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/config"), "url = secret").unwrap();
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    for f in [
        ".env",
        ".env.local",
        "server.pem",
        "id_rsa",
        "id_ed25519.pub",
        "vault.kdbx",
        "cert.pfx",
        "login.token",
        "credentials.json",
        "Credentials",
        "UPPER.PEM",
        ".ssh/known_hosts",
        ".git/config",
    ] {
        assert_eq!(
            run(&reg, &root, "fs.read", json!({"path": p(&root, f)})),
            Err(ErrorCode::InvalidArgument),
            "{f} must be locked"
        );
    }
    // Other files in the same places are ordinary.
    assert!(run(
        &reg,
        &root,
        "fs.read",
        json!({"path": p(&root, ".git/HEAD")})
    )
    .is_ok());
}

#[test]
fn fs_search_finds_names_and_text_but_never_locked_files() {
    let root = dir("search");
    std::fs::create_dir_all(root.join("docs/deep")).unwrap();
    std::fs::write(root.join("docs/Relazione-2026.txt"), "budget annuale\nnote").unwrap();
    std::fs::write(root.join("docs/deep/appunti.txt"), "il budget di marzo").unwrap();
    std::fs::write(root.join("docs/.env"), "budget=segreto").unwrap();
    std::fs::write(
        root.join("docs/bin.dat"),
        [0u8, b'b', b'u', b'd', b'g', b'e', b't'],
    )
    .unwrap();
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let by_name = run(
        &reg,
        &root,
        "fs.search",
        json!({"path": p(&root, "docs"), "mode": "name", "query": "relazione"}),
    )
    .unwrap();
    assert_eq!(
        by_name["matches"],
        json!([{"path": "Relazione-2026.txt", "line": 0, "snippet": ""}])
    );
    let by_text = run(
        &reg,
        &root,
        "fs.search",
        json!({"path": p(&root, "docs"), "mode": "text", "query": "BUDGET"}),
    )
    .unwrap();
    let hits: Vec<(String, i64)> = by_text["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["path"].as_str().unwrap().to_string(),
                m["line"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        hits,
        vec![
            ("Relazione-2026.txt".to_string(), 1),
            ("deep/appunti.txt".to_string(), 1)
        ]
    );
    assert_eq!(by_text["truncated"], false);
}

#[test]
fn fs_search_is_bounded_in_results_and_depth() {
    let root = dir("bounds");
    for i in 0..230 {
        std::fs::write(root.join(format!("f{i:03}.txt")), "x").unwrap();
    }
    let mut deep = root.clone();
    for i in 0..10 {
        deep = deep.join(format!("d{i}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("tesoro.txt"), "x").unwrap();
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let r = run(
        &reg,
        &root,
        "fs.search",
        json!({"path": p(&root, ""), "mode": "name", "query": "f"}),
    )
    .unwrap();
    assert_eq!(r["matches"].as_array().unwrap().len(), 200);
    assert_eq!(r["truncated"], true);
    let deep_hit = run(
        &reg,
        &root,
        "fs.search",
        json!({"path": p(&root, ""), "mode": "name", "query": "tesoro"}),
    )
    .unwrap();
    assert_eq!(
        deep_hit["matches"],
        json!([]),
        "deeper than eight levels is not searched"
    );
}

#[cfg(unix)]
#[test]
fn fs_search_does_not_follow_links_out_of_the_folder() {
    let root = dir("link");
    let outside = dir("link-outside");
    std::fs::write(outside.join("fuori.txt"), "budget").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("scappatoia")).unwrap();
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let r = run(
        &reg,
        &root,
        "fs.search",
        json!({"path": p(&root, ""), "mode": "text", "query": "budget"}),
    )
    .unwrap();
    assert_eq!(r["matches"], json!([]));
    assert_eq!(
        run(
            &reg,
            &root,
            "fs.read",
            json!({"path": p(&root, "scappatoia/fuori.txt")})
        ),
        Err(ErrorCode::InvalidArgument)
    );
}

#[test]
fn fs_list_says_which_names_are_folders() {
    let root = dir("dirs");
    std::fs::create_dir(root.join("cartella")).unwrap();
    std::fs::write(root.join("file.txt"), "x").unwrap();
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let r = run(&reg, &root, "fs.list", json!({"path": p(&root, "")})).unwrap();
    assert_eq!(r["entries"], json!(["cartella", "file.txt"]));
    assert_eq!(r["dirs"], json!(["cartella"]));
}
