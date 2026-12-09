//! The files tool, write side (ADR-035): create, replace, move inside the owner's folders, with a
//! backup before anything is replaced. These functions do the work; whether the owner approved is
//! decided by the core before it calls them. Synthetic files only.

use jarvis_tools::files::{
    create_file, create_folder, move_path, prune_backups, valid_new_name, write_replace, MAX_WRITE,
};
use std::path::{Path, PathBuf};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jwrite-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[test]
fn names_that_windows_or_the_policy_refuse_are_refused_everywhere() {
    for ok in ["a.txt", "Relazione 2026.docx", "è.md", "x"] {
        assert!(valid_new_name(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a:b",
        "a*b",
        "a?b",
        "a\"b",
        "a<b",
        "a>b",
        "a|b",
        "a\nb",
        "trail.",
        "trail ",
        "CON",
        "con.txt",
        "NUL",
        "Com1",
        "lpt9.log",
        "AUX",
        "PRN.x",
        ".env",
        "id_rsa",
        "x.pem",
        "credentials.json",
    ] {
        assert!(valid_new_name(bad).is_err(), "{bad:?}");
    }
    assert!(valid_new_name(&"a".repeat(256)).is_err());
}

#[test]
fn create_makes_a_new_file_and_refuses_to_replace_anything() {
    let root = dir("create");
    let roots = [root.clone()];
    let f = create_file(&roots, &s(&root.join("nuovo.txt")), b"ciao").unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), b"ciao");
    assert!(
        create_file(&roots, &s(&root.join("nuovo.txt")), b"altro").is_err(),
        "never replaces"
    );
    assert_eq!(std::fs::read(&f).unwrap(), b"ciao");
    assert!(create_file(
        &roots,
        &s(&root.join("big.bin")),
        &vec![b'x'; MAX_WRITE + 1]
    )
    .is_err());
    let d = create_folder(&roots, &s(&root.join("cartella"))).unwrap();
    assert!(d.is_dir());
    assert!(create_folder(&roots, &s(&root.join("cartella"))).is_err());
}

#[test]
fn nothing_can_be_created_outside_the_folders_or_under_a_locked_name() {
    let root = dir("outside");
    let other = dir("outside-other");
    let roots = [root.clone()];
    assert!(create_file(&roots, &s(&other.join("x.txt")), b"x").is_err());
    assert!(create_file(&roots, &format!("{}/../x.txt", root.display()), b"x").is_err());
    assert!(create_file(&roots, &s(&root.join(".env")), b"x").is_err());
    assert!(create_file(&roots, &s(&root.join("missing-parent/x.txt")), b"x").is_err());
    std::fs::create_dir(root.join(".ssh")).unwrap();
    assert!(create_file(&roots, &s(&root.join(".ssh/x.txt")), b"x").is_err());
    assert!(!other.join("x.txt").exists() && !root.join(".env").exists());
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_out_is_not_a_way_to_write_outside() {
    let root = dir("link");
    let other = dir("link-other");
    std::os::unix::fs::symlink(&other, root.join("scappatoia")).unwrap();
    let roots = [root.clone()];
    assert!(create_file(&roots, &s(&root.join("scappatoia/x.txt")), b"x").is_err());
    std::fs::write(other.join("t.txt"), "fuori").unwrap();
    std::os::unix::fs::symlink(other.join("t.txt"), root.join("link.txt")).unwrap();
    let backups = dir("link-backups");
    assert!(write_replace(&roots, &s(&root.join("link.txt")), b"nuovo", &backups, 1).is_err());
    assert_eq!(
        std::fs::read_to_string(other.join("t.txt")).unwrap(),
        "fuori"
    );
}

#[test]
fn replacing_keeps_the_old_version_and_leaves_no_temporary_file() {
    let root = dir("replace");
    let backups = dir("replace-backups");
    let roots = [root.clone()];
    let f = root.join("a.txt");
    std::fs::write(&f, "versione uno").unwrap();
    write_replace(&roots, &s(&f), b"versione due", &backups, 5_000).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "versione due");
    let kept: Vec<_> = std::fs::read_dir(&backups)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), "versione uno");
    assert!(kept[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .ends_with("a.txt"));
    let left: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 1, "no temporary file stays behind: {left:?}");
    // A file that does not exist is not "replaced"; that is a create.
    assert!(write_replace(&roots, &s(&root.join("nuovo.txt")), b"x", &backups, 5_000).is_err());
    assert!(
        write_replace(&roots, &s(&root), b"x", &backups, 5_000).is_err(),
        "a folder is not a file"
    );
}

#[test]
fn old_backups_are_pruned_after_thirty_days_and_recent_ones_stay() {
    let backups = dir("prune");
    let day = 86_400_000_i64;
    std::fs::write(backups.join(format!("{}-aaaa-old.txt", 1_000)), "x").unwrap();
    std::fs::write(backups.join(format!("{}-bbbb-new.txt", 31 * day - 5)), "x").unwrap();
    std::fs::write(backups.join("not-a-backup"), "x").unwrap();
    let n = prune_backups(&backups, 31 * day);
    assert_eq!(n, 1);
    let mut names: Vec<String> = std::fs::read_dir(&backups)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            format!("{}-bbbb-new.txt", 31 * day - 5),
            "not-a-backup".to_string()
        ]
    );
}

#[test]
fn move_renames_inside_the_folders_and_never_overwrites() {
    let root = dir("move");
    let roots = [root.clone()];
    std::fs::write(root.join("a.txt"), "uno").unwrap();
    std::fs::write(root.join("b.txt"), "due").unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    move_path(
        &roots,
        &s(&root.join("a.txt")),
        &s(&root.join("sub/a2.txt")),
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("sub/a2.txt")).unwrap(),
        "uno"
    );
    assert!(!root.join("a.txt").exists());
    assert!(
        move_path(
            &roots,
            &s(&root.join("b.txt")),
            &s(&root.join("sub/a2.txt"))
        )
        .is_err(),
        "never overwrites"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("sub/a2.txt")).unwrap(),
        "uno"
    );
    let other = dir("move-other");
    assert!(move_path(&roots, &s(&root.join("b.txt")), &s(&other.join("b.txt"))).is_err());
    assert!(move_path(&roots, &s(&root.join("b.txt")), &s(&root.join(".env"))).is_err());
    // A locked file cannot be moved either: moving is a way to read it into a name the owner sees.
    std::fs::write(root.join("server.pem"), "segreto").unwrap();
    assert!(move_path(
        &roots,
        &s(&root.join("server.pem")),
        &s(&root.join("visibile.txt"))
    )
    .is_err());
    assert!(root.join("server.pem").exists() && !root.join("visibile.txt").exists());
}

#[test]
fn a_delete_is_checked_and_sized_before_the_owner_is_asked() {
    use jarvis_tools::files::{check_delete, delete_to_recycle};
    let root = dir("delete");
    let roots = [root.clone()];
    std::fs::create_dir_all(root.join("cartella/sotto")).unwrap();
    std::fs::write(root.join("cartella/a.txt"), "12345").unwrap();
    std::fs::write(root.join("cartella/sotto/b.txt"), "123").unwrap();
    std::fs::write(root.join("file.txt"), "ciao").unwrap();
    let (path, size) = check_delete(&roots, &s(&root.join("cartella"))).unwrap();
    assert_eq!(path, root.join("cartella"));
    assert_eq!(
        (size.items, size.bytes),
        (4, 8),
        "two files and two folders, eight bytes"
    );
    assert_eq!(
        check_delete(&roots, &s(&root.join("file.txt")))
            .unwrap()
            .1
            .items,
        1
    );
    assert!(
        check_delete(&roots, &s(&root)).is_err(),
        "an allowed folder itself is never deleted"
    );
    assert!(check_delete(&roots, &s(&root.join("manca.txt"))).is_err());
    std::fs::write(root.join("server.pem"), "x").unwrap();
    assert!(
        check_delete(&roots, &s(&root.join("server.pem"))).is_err(),
        "locked files are not touched"
    );
    let other = dir("delete-other");
    std::fs::write(other.join("f.txt"), "x").unwrap();
    assert!(check_delete(&roots, &s(&other.join("f.txt"))).is_err());
    // Too many items for the Recycle Bin: refused rather than risk a permanent delete.
    std::fs::create_dir(root.join("troppi")).unwrap();
    for i in 0..1001 {
        std::fs::write(root.join(format!("troppi/{i}.txt")), "").unwrap();
    }
    assert!(check_delete(&roots, &s(&root.join("troppi"))).is_err());
    // Without a Recycle Bin (not Windows) nothing is deleted.
    if !cfg!(windows) {
        assert!(delete_to_recycle(&roots, &s(&root.join("file.txt"))).is_err());
        assert!(root.join("file.txt").exists());
    }
}

#[cfg(unix)]
#[test]
fn a_delete_never_follows_a_link_out_of_the_folder() {
    use jarvis_tools::files::check_delete;
    let root = dir("delete-link");
    let other = dir("delete-link-other");
    std::fs::write(other.join("f.txt"), "x").unwrap();
    std::os::unix::fs::symlink(&other, root.join("scappatoia")).unwrap();
    let roots = [root.clone()];
    assert!(check_delete(&roots, &s(&root.join("scappatoia/f.txt"))).is_err());
    // The link itself resolves outside, so it is refused too; its target is never counted or touched.
    assert!(check_delete(&roots, &s(&root.join("scappatoia"))).is_err());
    assert!(other.join("f.txt").exists());
}
