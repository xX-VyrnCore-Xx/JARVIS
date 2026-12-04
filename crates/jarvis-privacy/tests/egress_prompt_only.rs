use jarvis_privacy::classify::Classifier;
use jarvis_privacy::egress::{Destination, Egress};

#[test]
fn prompt_only_cloud_sends_the_current_message_and_never_earlier_turns() {
    let history = vec![
        "I told you my sister is called Marta".to_string(),
        "ok".to_string(),
    ];
    let cloud = Destination::Cloud("nvidia-nim".into());

    // Default policy unchanged: earlier turns still go (redacted).
    let e = Egress::new(Classifier::default());
    assert_eq!(
        e.prepare(&cloud, "sys", &history, "hello")
            .unwrap()
            .history
            .len(),
        2
    );

    // Owner policy: nothing but the system prompt and the current message leaves the Mac.
    let e = Egress::new(Classifier::default()).prompt_only_cloud();
    let p = e.prepare(&cloud, "sys", &history, "hello").unwrap();
    assert!(p.history.is_empty());
    assert_eq!((p.system.as_str(), p.current.as_str()), ("sys", "hello"));
    assert_eq!(
        p.record.bytes,
        "sys".len() + "hello".len(),
        "the recorded size is what was sent"
    );

    // Local destinations keep their context: the rule is about leaving the machine.
    assert_eq!(
        e.prepare(&Destination::Local, "sys", &history, "hello")
            .unwrap()
            .history
            .len(),
        2
    );

    // A restricted current message is still refused, whatever the history policy.
    let secret = format!("-----{} PRIVATE KEY-----", "begin".to_uppercase());
    assert!(e.prepare(&cloud, "sys", &[], &secret).is_err());
}
