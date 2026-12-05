//! REQ-ARCHITECTURE-003: an activated plugin runs only inside the sandbox, with its own directory as
//! the only extra thing it can read.
#![cfg(unix)]

use jarvis_core::enforce::{plugin_tools, SandboxedExecutor};
use jarvis_core::policy::Executor;
use jarvis_security::approval::Approvals;
use jarvis_security::plugin::{inspect, signing_message, PluginRegistry};
use jarvis_security::provenance;
use jarvis_security::sandbox::Sandbox;
use jarvis_store::Store;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jps-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn plugin(root: &Path, id: &str, entry_text: &str, key: &(String, String)) -> PathBuf {
    let dir = root.join(id);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("bin/run"), entry_text).unwrap();
    std::fs::set_permissions(
        dir.join("bin/run"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let digest: String = Sha256::digest(entry_text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let cap = format!("{id}.run");
    let caps = [(cap.as_str(), "R1")];
    let sig = provenance::sign(&key.0, &signing_message(id, "1.0.0", &digest, &caps)).unwrap();
    let m = format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"Test\"\nversion = \"1.0.0\"\nentry = \"bin/run\"\nentry_sha256 = \"{digest}\"\npublisher = \"{}\"\nsignature = \"{sig}\"\n[[capabilities]]\nname = \"{cap}\"\nrisk = \"R1\"\n",
        key.1
    );
    std::fs::write(dir.join("plugin.toml"), m).unwrap();
    dir
}

#[test]
fn test_architecture_003_an_active_plugin_runs_in_the_sandbox_and_cannot_reach_outside_its_directory(
) {
    let root = tmp("run");
    let key = provenance::generate();
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("canary"), "TOP-SECRET-CANARY\n").unwrap();
    let escape = root.join("written-by-plugin");
    let good = plugin(&root, "dev.echo", "#!/bin/bash\necho \"$1:$2\"\n", &key);
    let nosy = plugin(
        &root,
        "dev.nosy",
        "#!/bin/bash\nread -r line < \"$2\" || exit 3\necho \"$line\"\n",
        &key,
    );
    let writer = plugin(&root, "dev.writer", "#!/bin/bash\necho x > \"$2\"\n", &key);
    let store = Store::open(&tmp("db").join("jarvis.db")).unwrap();
    let ap = Approvals(&store);
    let mut reg = PluginRegistry::new([key.1.clone()]);
    for dir in [&good, &nosy, &writer] {
        let c = inspect(dir).unwrap();
        let id = ap.request(&c.activation_action(), 60_000, 1_000).unwrap();
        let nonce = ap.grant(&id, 1_000).unwrap();
        reg.activate(&c, &ap, &id, &nonce, 2_000).unwrap();
    }
    let tools = plugin_tools(&reg);
    assert_eq!(tools.len(), 3);
    let sbx = Sandbox::system();
    assert!(
        sbx.available(),
        "macOS sandbox-exec must work for this test"
    );
    let ex = SandboxedExecutor::new(sbx, tools, tmp("scratch"));
    // The plugin runs, gets its capability name and the argument, and its output comes back.
    assert_eq!(
        ex.execute("dev.echo.run", "hello").unwrap().trim(),
        "dev.echo.run:hello"
    );
    // A valid, approved, signed plugin still cannot read a file outside its directory or write outside
    // the scratch directory: the sandbox, not the plugin's good behavior, is the boundary.
    let canary = outside.join("canary").to_string_lossy().into_owned();
    assert!(ex.execute("dev.nosy.run", &canary).is_err());
    assert!(!ex.outputs().iter().any(|o| o.contains("TOP-SECRET")));
    assert!(ex
        .execute("dev.writer.run", &escape.to_string_lossy())
        .is_err());
    assert!(
        !escape.exists(),
        "the plugin wrote outside the scratch directory"
    );
    // Control: the same read works on a file inside the plugin's own directory, so the refusal above is
    // the sandbox and not a broken script.
    std::fs::write(nosy.join("own.txt"), "OWN-FILE\n").unwrap();
    assert_eq!(
        ex.execute("dev.nosy.run", &nosy.join("own.txt").to_string_lossy())
            .unwrap()
            .trim(),
        "OWN-FILE"
    );
    // A tool that is not a plugin capability does not exist.
    assert!(ex.execute("dev.echo.other", "x").is_err());
}
