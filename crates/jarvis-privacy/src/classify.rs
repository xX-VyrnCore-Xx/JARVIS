//! Data classification and redaction (REQ-PRIVACY-001): public, internal, confidential, restricted.

use crate::patterns::{email_spans, secret_spans, Span};
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Public,
    Internal,
    Confidential,
    Restricted,
}

impl Class {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
            Self::Restricted => "restricted",
        }
    }
}

#[derive(Default, Clone)]
pub struct Classifier {
    /// Exact secrets the owner or a test registered (e.g. a canary): always restricted.
    canaries: BTreeSet<String>,
    /// Secrets learned while running (a key the owner just stored): shared by every clone of this
    /// classifier, so the log and the cloud filter learn it at once.
    live: Arc<RwLock<BTreeSet<String>>>,
    /// Owner-defined sensitive terms (names, project codes): confidential.
    terms: BTreeSet<String>,
}

impl Classifier {
    pub fn register_canary(&mut self, secret: &str) {
        if secret.len() >= 8 {
            self.canaries.insert(secret.to_string());
        }
    }

    /// Like [`Self::register_canary`] but through a shared reference, effective in every clone.
    pub fn register_live_secret(&self, secret: &str) {
        if secret.len() >= 8 {
            self.live
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(secret.to_string());
        }
    }

    pub fn register_term(&mut self, term: &str) {
        if !term.is_empty() {
            self.terms.insert(term.to_lowercase());
        }
    }

    /// Every sensitive span, sorted and non-overlapping (earliest and longest first).
    pub fn spans(&self, text: &str) -> Vec<Span> {
        let mut all = secret_spans(text);
        let live = self
            .live
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for c in self.canaries.iter().chain(live.iter()) {
            all.extend(text.match_indices(c.as_str()).map(|(s, m)| Span {
                kind: "registered secret",
                start: s,
                end: s + m.len(),
            }));
        }
        all.extend(email_spans(text));
        let lower = text.to_lowercase();
        if lower.len() == text.len() {
            for t in &self.terms {
                all.extend(lower.match_indices(t.as_str()).map(|(s, m)| Span {
                    kind: "sensitive term",
                    start: s,
                    end: s + m.len(),
                }));
            }
        }
        all.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
        let mut merged: Vec<Span> = Vec::new();
        for s in all {
            match merged.last_mut() {
                Some(last) if s.start < last.end => last.end = last.end.max(s.end),
                _ => merged.push(s),
            }
        }
        merged
    }

    pub fn classify(&self, text: &str) -> Class {
        let mut class = Class::Internal;
        for s in self.spans(text) {
            let c = if matches!(s.kind, "email address" | "sensitive term") {
                Class::Confidential
            } else {
                Class::Restricted
            };
            class = class.max(c);
        }
        class
    }

    /// Replace every sensitive span with `[REDACTED:<kind>]`; returns the text and the number of spans.
    pub fn redact(&self, text: &str) -> (String, usize) {
        let spans = self.spans(text);
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for s in &spans {
            if !text.is_char_boundary(s.start) || !text.is_char_boundary(s.end) {
                continue;
            }
            out.push_str(&text[at..s.start]);
            out.push_str(&format!("[REDACTED:{}]", s.kind));
            at = s.end;
        }
        out.push_str(&text[at..]);
        (out, spans.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clf() -> (Classifier, String, String) {
        let mut c = Classifier::default();
        let canary = format!("canary-{}", "7f3a9c1e5b2d");
        c.register_canary(&canary);
        c.register_term("Project Nightingale");
        (c, canary, format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP"))
    }

    #[test]
    fn classes_follow_the_most_sensitive_span() {
        let (c, canary, aws) = clf();
        assert_eq!(c.classify("hello there"), Class::Internal);
        assert_eq!(c.classify("mail bob@example.com"), Class::Confidential);
        assert_eq!(
            c.classify("notes on PROJECT nightingale"),
            Class::Confidential
        );
        assert_eq!(c.classify(&format!("key {aws}")), Class::Restricted);
        assert_eq!(
            c.classify(&format!("see {canary} and bob@example.com")),
            Class::Restricted
        );
        assert!(Class::Public < Class::Internal && Class::Confidential < Class::Restricted);
    }

    #[test]
    fn redaction_removes_every_span_and_is_idempotent() {
        let (c, canary, aws) = clf();
        let text = format!("a {canary} b {aws} c bob@example.com d {canary}");
        let (out, n) = c.redact(&text);
        assert_eq!(n, 4);
        assert!(
            !out.contains(&canary) && !out.contains(&aws) && !out.contains("bob@"),
            "{out}"
        );
        assert_eq!(c.redact(&out), (out.clone(), 0));
        assert!(out.starts_with("a [REDACTED:registered secret] b "));
    }

    #[test]
    fn overlapping_spans_merge_and_unicode_is_safe() {
        let (c, canary, _) = clf();
        let text = format!("ключ {canary}日本語");
        let (out, n) = c.redact(&text);
        assert_eq!(n, 1);
        assert!(!out.contains(&canary) && out.contains("日本語") && out.starts_with("ключ "));
    }

    #[test]
    fn a_secret_learned_later_is_hidden_in_every_clone_made_before() {
        let c = Classifier::default();
        let early_clone = c.clone();
        let key = format!("{}{}", "plainkey", "-9f2c7a41d0");
        assert!(early_clone.redact(&format!("oops {key}")).0.contains(&key));
        c.register_live_secret(&key);
        let (clean, found) = early_clone.redact(&format!("oops {key} again"));
        assert!(!clean.contains(&key), "{clean}");
        assert!(found > 0);
        c.register_live_secret("short");
        assert!(early_clone.redact("a short word").0.contains("short"));
    }

    #[test]
    fn short_canaries_are_not_registered() {
        let mut c = Classifier::default();
        c.register_canary("abc");
        assert_eq!(c.classify("abc abc abc"), Class::Internal);
    }
}
