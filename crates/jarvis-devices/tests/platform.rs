use jarvis_contracts::ErrorCode;
use jarvis_devices::{all_adapters, Negotiation, Platform};

#[test]
fn test_platforms_001_capability_negotiation_hides_unsupported_operation_and_reports_reason() {
    let all = all_adapters();

    // macOS with every adapter offers everything.
    let mac = Negotiation::new(Platform::MacOs, &all);
    assert_eq!(mac.offered().len(), 6);
    assert!(mac.report().iter().all(|(_, r)| r.is_ok()));

    // A missing adapter hides exactly its operation, and the reason names the adapter.
    let some: Vec<&str> = all
        .iter()
        .copied()
        .filter(|a| *a != "screencapturekit")
        .collect();
    let n = Negotiation::new(Platform::MacOs, &some);
    assert!(!n.offered().contains(&"screen.capture") && n.offered().contains(&"notify"));
    let e = n.check("screen.capture").unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    assert!(
        e.message.contains("screencapturekit") && e.message.contains("not installed"),
        "{}",
        e.message
    );

    // Phones give no promise of background execution or screen control, even with every adapter.
    for p in [Platform::Ios, Platform::Android] {
        let n = Negotiation::new(p, &all);
        for op in ["screen.capture", "ui.accessibility", "background.run"] {
            assert!(!n.offered().contains(&op), "{op} on {}", p.name());
            let e = n.check(op).unwrap_err();
            assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
            assert!(
                e.message.contains(p.name()) && e.message.contains("no promise"),
                "{}",
                e.message
            );
        }
        assert_eq!(
            n.offered(),
            vec!["keychain.secret", "notify", "speech.listen"]
        );
    }

    // Windows comes later: with no adapters built, nothing is offered and each reason says so.
    let win = Negotiation::new(Platform::Windows, &[]);
    assert!(win.offered().is_empty());
    assert!(win
        .report()
        .iter()
        .all(|(_, r)| r.as_ref().unwrap_err().contains("not installed")));

    // Unknown operations are invalid, not "unavailable".
    assert_eq!(
        mac.check("format.disk").unwrap_err().code,
        ErrorCode::InvalidArgument
    );

    // For every platform and every set of adapters: what is offered is exactly what checks out,
    // and every hidden operation has a reason.
    for p in Platform::ALL {
        for mask in 0..(1u32 << all.len()) {
            let have: Vec<&str> = all
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, a)| *a)
                .collect();
            let n = Negotiation::new(p, &have);
            let offered = n.offered();
            for (op, r) in n.report() {
                assert_eq!(r.is_ok(), offered.contains(&op));
                if let Err(why) = r {
                    assert!(!why.is_empty() && why.contains(op));
                    assert!(n.check(op).is_err());
                }
            }
        }
    }
}
