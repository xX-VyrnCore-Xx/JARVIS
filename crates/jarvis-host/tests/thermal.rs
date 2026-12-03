//! The precise thermal state from the Swift helper (REQ-PERFORMANCE-001): parsing, fallback to the
//! `pmset` approximation, agreement with the real machine and the governor's reaction.

use jarvis_host::{
    parse_thermal, parse_thermal_state, thermal_from_helper, Governor, HelperProbe, Level,
    Pressure, Probe, Thermal, Throttle,
};
use std::path::{Path, PathBuf};
use std::process::Command;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jthm-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    p
}

#[test]
fn the_helper_words_are_parsed_and_anything_else_is_refused() {
    for (w, t) in [
        ("nominal", Thermal::Nominal),
        ("fair\n", Thermal::Fair),
        (" serious ", Thermal::Serious),
        ("critical", Thermal::Critical),
    ] {
        assert_eq!(parse_thermal_state(w), Some(t), "{w:?}");
    }
    for bad in ["", "unknown", "NOMINAL", "hot", "nominal fair", "0"] {
        assert_eq!(parse_thermal_state(bad), None, "{bad:?}");
    }
}

#[test]
fn a_helper_that_is_missing_broken_or_confused_falls_back_to_the_approximation() {
    let d = tmp("fallback");
    assert_eq!(thermal_from_helper(Path::new("/nonexistent/helper")), None);
    assert_eq!(
        thermal_from_helper(&script(&d, "garbage", "echo banana")),
        None
    );
    assert_eq!(
        thermal_from_helper(&script(&d, "fails", "echo serious; exit 3")),
        None,
        "a failing helper is not trusted"
    );
    assert_eq!(thermal_from_helper(&script(&d, "silent", "true")), None);
    // The probe still returns a complete reading from the other sources.
    let s = HelperProbe(d.join("garbage")).read();
    assert_eq!(
        s.thermal,
        parse_thermal(&String::from_utf8_lossy(
            &Command::new("/usr/bin/pmset")
                .args(["-g", "therm"])
                .output()
                .unwrap()
                .stdout
        ))
    );
}

#[test]
fn test_performance_001_the_governor_reacts_to_the_precise_state_the_helper_reports() {
    let d = tmp("react");
    for (word, want) in [
        ("nominal", Level::Normal),
        ("fair", Level::Reduced),
        ("serious", Level::Paused),
        ("critical", Level::Paused),
    ] {
        let probe = HelperProbe(script(&d, word, &format!("echo {word}")));
        let mut g = Governor::new(Throttle::default());
        let mut level = Level::Normal;
        for _ in 0..6 {
            // Only the thermal reading is under test: the machine's own battery, memory and swap
            // (a laptop at 14% on battery is legitimately "reduced") must not leak into the result.
            let mut s = probe.read();
            s.pressure = Pressure::Normal;
            s.mem_available_percent = None;
            s.swap_used_mib = 0;
            s.on_battery = None;
            s.battery_percent = None;
            level = g.observe(&s);
        }
        assert_eq!(level, want, "{word}");
    }
    let serious = Governor::new(Throttle::default())
        .observe(&HelperProbe(script(&d, "s2", "echo serious")).read());
    assert!(
        serious >= Level::Reduced,
        "a serious thermal state throttles on the first reading"
    );
}

fn swift_helper() -> PathBuf {
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../native/JarvisNative");
    let ok = Command::new("swift")
        .args([
            "build",
            "-c",
            "release",
            "--product",
            "jarvis-thermal",
            "--package-path",
        ])
        .arg(&pkg)
        .output()
        .expect("the swift toolchain is required for this test");
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let bin = Command::new("swift")
        .args([
            "build",
            "-c",
            "release",
            "--show-bin-path",
            "--package-path",
        ])
        .arg(&pkg)
        .output()
        .unwrap();
    PathBuf::from(String::from_utf8(bin.stdout).unwrap().trim()).join("jarvis-thermal")
}

#[test]
fn the_real_helper_reports_the_machines_state_consistently_with_pmset() {
    let helper = swift_helper();
    let precise =
        thermal_from_helper(&helper).expect("the helper answers with one of the four words");
    let pmset = Command::new("/usr/bin/pmset")
        .args(["-g", "therm"])
        .output()
        .unwrap();
    let approx = parse_thermal(&String::from_utf8_lossy(&pmset.stdout));
    // `pmset` only knows the CPU is being limited; the OS state is at least as informative. If the OS
    // limits the CPU, it must not report a calm machine; if `pmset` sees nothing, the OS is calm or fair.
    if approx >= Thermal::Serious {
        assert!(precise >= Thermal::Fair, "{precise:?} vs {approx:?}");
    } else if approx == Thermal::Nominal {
        assert!(precise <= Thermal::Fair, "{precise:?} vs {approx:?}");
    }
    let s = HelperProbe(helper).read();
    assert_eq!(s.thermal, precise);
    assert!(s.swap_used_mib < 1_000_000);
}
