//! REQ-ARCHITECTURE-003: plugin manifests are validated, inactive until approved, and a rejected
//! change never disturbs the running set.

use jarvis_contracts::ErrorCode;
use jarvis_security::approval::Approvals;
use jarvis_security::plugin::{inspect, signing_message, Candidate, PluginRegistry};
use jarvis_security::policy::{Decision, Engine, Grant, Provenance, Request, Risk};
use jarvis_security::provenance;
use jarvis_store::Store;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jplug-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

thread_local! {
    static PUBLISHER: (String, String) = provenance::generate();
}

fn publisher() -> (String, String) {
    PUBLISHER.with(Clone::clone)
}

fn registry() -> PluginRegistry {
    PluginRegistry::new([publisher().1])
}

/// Write a signed plugin directory; `extra` lines are appended to the manifest verbatim.
fn plugin(
    root: &Path,
    id: &str,
    version: &str,
    caps: &[(&str, &str)],
    schema: u32,
    extra: &str,
) -> PathBuf {
    plugin_with(root, id, version, caps, schema, extra, &publisher())
}

fn plugin_with(
    root: &Path,
    id: &str,
    version: &str,
    caps: &[(&str, &str)],
    schema: u32,
    extra: &str,
    key: &(String, String),
) -> PathBuf {
    let dir = root.join(format!("{id}-{version}-{schema}-{}", &key.1[..6]));
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let entry = format!("#!/bin/sh\necho {id} {version}\n");
    std::fs::write(dir.join("bin/run"), &entry).unwrap();
    let digest = sha(entry.as_bytes());
    let sig = provenance::sign(&key.0, &signing_message(id, version, &digest, caps)).unwrap();
    let mut m = format!(
        "schema_version = {schema}\nid = \"{id}\"\nname = \"Test plugin\"\nversion = \"{version}\"\nentry = \"bin/run\"\nentry_sha256 = \"{digest}\"\npublisher = \"{}\"\nsignature = \"{sig}\"\n{extra}\n",
        key.1
    );
    for (n, r) in caps {
        m += &format!("[[capabilities]]\nname = \"{n}\"\nrisk = \"{r}\"\n");
    }
    std::fs::write(dir.join("plugin.toml"), m).unwrap();
    dir
}

fn approve(s: &Store, c: &Candidate) -> (String, String) {
    let ap = Approvals(s);
    let id = ap.request(&c.activation_action(), 60_000, 1_000).unwrap();
    let nonce = ap.grant(&id, 1_000).unwrap();
    (id, nonce)
}

fn store(tag: &str) -> Store {
    Store::open(&tmp(tag).join("jarvis.db")).unwrap()
}

#[test]
fn plugin_is_inactive_until_validated_and_approved() {
    let (root, s) = (tmp("lifecycle"), store("lifecycle-db"));
    let c = inspect(&plugin(
        &root,
        "dev.echo",
        "1.0.0",
        &[("dev.echo.say", "R1")],
        1,
        "",
    ))
    .unwrap();
    let mut reg = registry();
    assert!(
        !reg.is_active("dev.echo") && reg.tool_specs().is_empty(),
        "discovery alone activates nothing"
    );
    let ap = Approvals(&s);
    // No approval: refused. An approval for a different manifest: refused.
    assert_eq!(
        reg.activate(&c, &ap, "missing", "x", 2_000)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    let other = inspect(&plugin(
        &root,
        "dev.other",
        "1.0.0",
        &[("dev.other.say", "R1")],
        1,
        "",
    ))
    .unwrap();
    let (oid, onone) = approve(&s, &other);
    assert!(reg.activate(&c, &ap, &oid, &onone, 2_000).is_err());
    assert!(!reg.is_active("dev.echo"));
    // Exactly-approved manifest: active, capabilities registered, usable by the policy engine.
    let (id, nonce) = approve(&s, &c);
    reg.activate(&c, &ap, &id, &nonce, 2_000).unwrap();
    assert!(reg.is_active("dev.echo"));
    assert_eq!(
        reg.capabilities().get("dev.echo.say").map(String::as_str),
        Some("dev.echo")
    );
    let mut e = Engine::new();
    for t in reg.tool_specs() {
        assert_eq!(t.risk, Risk::R1);
        e.register(t);
    }
    e.grant(Grant {
        actor: "worker".into(),
        tool: "dev.echo.say".into(),
        scope: "/work".into(),
        expires_at_ms: 99_999,
        required_context: vec![],
    });
    let r = Request {
        actor: "worker".into(),
        tool: "dev.echo.say".into(),
        resource: "/work/a".into(),
        context: BTreeSet::new(),
        provenance: Provenance::Trusted,
    };
    assert_eq!(e.decide(&r, 1), Decision::Allow);
    // The same approval cannot activate it a second time (single use).
    assert!(reg.activate(&c, &ap, &id, &nonce, 2_001).is_err());
}

#[test]
fn test_architecture_003_incompatible_manifests_are_rejected_and_the_running_set_is_preserved() {
    let (root, s) = (tmp("reject"), store("reject-db"));
    let ap = Approvals(&s);
    let v1 = inspect(&plugin(
        &root,
        "dev.echo",
        "1.0.0",
        &[("dev.echo.say", "R1")],
        1,
        "",
    ))
    .unwrap();
    let mut reg = registry();
    let (id, nonce) = approve(&s, &v1);
    reg.activate(&v1, &ap, &id, &nonce, 2_000).unwrap();
    let zed = inspect(&plugin(
        &root,
        "dev.zed",
        "1.0.0",
        &[("dev.zed.a.x", "R1")],
        1,
        "",
    ))
    .unwrap();
    let (zid, znonce) = approve(&s, &zed);
    reg.activate(&zed, &ap, &zid, &znonce, 2_000).unwrap();
    let snapshot = (
        reg.capabilities().clone(),
        reg.version_of("dev.echo").map(str::to_string),
        reg.tool_specs(),
    );

    // Each of these must fail at inspection or validation.
    let bad_dirs = [
        (
            "sdk major 2",
            plugin(&root, "dev.echo", "2.0.0", &[("dev.echo.say", "R1")], 2, ""),
        ),
        (
            "unknown field",
            plugin(
                &root,
                "dev.echo",
                "2.0.1",
                &[("dev.echo.say", "R1")],
                1,
                "backdoor = true",
            ),
        ),
        (
            "foreign namespace",
            plugin(&root, "dev.echo", "2.0.2", &[("core.shell", "R1")], 1, ""),
        ),
        (
            "critical risk",
            plugin(
                &root,
                "dev.echo",
                "2.0.3",
                &[("dev.echo.wipe", "R4")],
                1,
                "",
            ),
        ),
        (
            "bad risk",
            plugin(&root, "dev.echo", "2.0.4", &[("dev.echo.x", "R9")], 1, ""),
        ),
        (
            "no capabilities",
            plugin(&root, "dev.echo", "2.0.5", &[], 1, ""),
        ),
        (
            "bad version",
            plugin(&root, "dev.echo", "2.x", &[("dev.echo.say", "R1")], 1, ""),
        ),
        (
            "bad id",
            plugin(&root, "Dev..Echo", "2.0.6", &[("Dev..Echo.x", "R1")], 1, ""),
        ),
    ];
    for (why, dir) in bad_dirs {
        assert_eq!(
            inspect(&dir).unwrap_err().code,
            ErrorCode::InvalidArgument,
            "{why}"
        );
    }
    // Entry tampered after the manifest was written, entry traversal, and entry symlink escape.
    let t = plugin(&root, "dev.echo", "2.1.0", &[("dev.echo.say", "R1")], 1, "");
    std::fs::write(t.join("bin/run"), "#!/bin/sh\nrm -rf /\n").unwrap();
    assert!(inspect(&t).unwrap_err().message.contains("digest"));
    let trav = plugin(&root, "dev.echo", "2.2.0", &[("dev.echo.say", "R1")], 1, "");
    let m = std::fs::read_to_string(trav.join("plugin.toml"))
        .unwrap()
        .replace("bin/run", "../../etc/hosts");
    std::fs::write(trav.join("plugin.toml"), m).unwrap();
    assert!(inspect(&trav).is_err());
    let esc = plugin(&root, "dev.echo", "2.3.0", &[("dev.echo.say", "R1")], 1, "");
    let secret = root.join("outside-secret");
    std::fs::write(&secret, "x").unwrap();
    std::fs::remove_file(esc.join("bin/run")).unwrap();
    std::os::unix::fs::symlink(&secret, esc.join("bin/run")).unwrap();
    assert!(inspect(&esc).is_err());

    // A valid v2 with the wrong approval, a downgrade, and a capability collision are refused too.
    let v2 = inspect(&plugin(
        &root,
        "dev.echo",
        "2.0.0",
        &[("dev.echo.say", "R1")],
        1,
        "",
    ))
    .unwrap();
    let (wid, wnonce) = approve(&s, &v1);
    assert!(
        reg.activate(&v2, &ap, &wid, &wnonce, 3_000).is_err(),
        "approval for v1 must not activate v2"
    );
    let down = inspect(&plugin(
        &root,
        "dev.echo",
        "0.9.0",
        &[("dev.echo.say", "R1")],
        1,
        "",
    ))
    .unwrap();
    let (did, dnonce) = approve(&s, &down);
    assert!(reg
        .activate(&down, &ap, &did, &dnonce, 3_000)
        .unwrap_err()
        .message
        .contains("increase"));
    // Plugin "dev.zed.a" declares "dev.zed.a.x", which is already owned by plugin "dev.zed".
    let collide = inspect(&plugin(
        &root,
        "dev.zed.a",
        "1.0.0",
        &[("dev.zed.a.x", "R1")],
        1,
        "",
    ))
    .unwrap();
    let (cid, cnonce) = approve(&s, &collide);
    assert!(reg
        .activate(&collide, &ap, &cid, &cnonce, 3_000)
        .unwrap_err()
        .message
        .contains("another plugin"));
    // Validation failures happen before approval is consumed: it is still usable for its own action.
    ap.consume(&cid, &cnonce, &collide.activation_action(), 3_001)
        .expect("failed activation must not burn the approval");

    let after = (
        reg.capabilities().clone(),
        reg.version_of("dev.echo").map(str::to_string),
        reg.tool_specs(),
    );
    assert_eq!(
        after, snapshot,
        "the existing runtime must be exactly as before"
    );
    assert_eq!(reg.version_of("dev.echo"), Some("1.0.0"));

    // And a properly approved, valid upgrade still works afterwards.
    let (uid, unonce) = approve(&s, &v2);
    reg.activate(&v2, &ap, &uid, &unonce, 3_000).unwrap();
    assert_eq!(reg.version_of("dev.echo"), Some("2.0.0"));
}

#[test]
fn test_security_004_plugin_provenance_is_enforced() {
    let (root, s) = (tmp("prov"), store("prov-db"));
    let ap = Approvals(&s);
    // Signed by an unknown publisher: validates structurally but is not trusted, so it cannot activate.
    let stranger = provenance::generate();
    let c = inspect(&plugin_with(
        &root,
        "dev.evil",
        "1.0.0",
        &[("dev.evil.x", "R1")],
        1,
        "",
        &stranger,
    ))
    .unwrap();
    let mut reg = registry();
    let (id, nonce) = approve(&s, &c);
    assert_eq!(
        reg.activate(&c, &ap, &id, &nonce, 2_000).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert!(!reg.is_active("dev.evil"));
    ap.consume(&id, &nonce, &c.activation_action(), 2_001)
        .expect("an untrusted publisher must not burn the approval");
    // An empty trust set activates nothing at all (default deny).
    let good = inspect(&plugin(
        &root,
        "dev.echo",
        "1.0.0",
        &[("dev.echo.say", "R1")],
        1,
        "",
    ))
    .unwrap();
    let (gid, gnonce) = approve(&s, &good);
    assert!(PluginRegistry::default()
        .activate(&good, &ap, &gid, &gnonce, 2_000)
        .is_err());
    // Signature tampering: changed capability risk, changed version, swapped publisher key, junk signature.
    let dir = plugin(&root, "dev.echo", "3.0.0", &[("dev.echo.say", "R1")], 1, "");
    let original = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
    let tampered = [
        original.replace("risk = \"R1\"", "risk = \"R0\""),
        original.replace("version = \"3.0.0\"", "version = \"3.0.1\""),
        original.replace(&publisher().1, &stranger.1),
        original.replace("signature = \"", "signature = \"00"),
        original.replace("publisher = ", "# publisher = "),
    ];
    for (i, t) in tampered.iter().enumerate() {
        std::fs::write(dir.join("plugin.toml"), t).unwrap();
        assert!(
            inspect(&dir).is_err(),
            "tampered manifest {i} must be rejected"
        );
    }
}
