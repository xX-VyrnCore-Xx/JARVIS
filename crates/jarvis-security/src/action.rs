//! Canonical action and its hash: what an approval is bound to (REQ-SECURITY-002).

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalAction {
    pub actor: String,
    pub tool: String,
    pub target: String,
    pub args: BTreeMap<String, String>,
}

fn field(h: &mut Sha256, s: &str) {
    // Length-prefixed so no field boundary can be forged by embedding separators in values.
    h.update(s.len().to_string().as_bytes());
    h.update(b":");
    h.update(s.as_bytes());
    h.update(b";");
}

impl CanonicalAction {
    pub fn new(actor: &str, tool: &str, target: &str, args: &[(&str, &str)]) -> Self {
        Self {
            actor: actor.into(),
            tool: tool.into(),
            target: target.into(),
            args: args
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        }
    }

    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"jarvis.action.v1\n");
        field(&mut h, &self.actor);
        field(&mut h, &self.tool);
        field(&mut h, &self.target);
        h.update(self.args.len().to_string().as_bytes());
        h.update(b"#");
        for (k, v) in &self.args {
            field(&mut h, k);
            field(&mut h, v);
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_stable_and_order_independent() {
        let a = CanonicalAction::new("owner", "tool.x", "/t", &[("a", "1"), ("b", "2")]);
        let b = CanonicalAction::new("owner", "tool.x", "/t", &[("b", "2"), ("a", "1")]);
        assert_eq!(a.hash(), b.hash());
        assert_eq!(a.hash().len(), 64);
    }

    #[test]
    fn every_field_changes_the_hash_and_separators_cannot_be_forged() {
        let base = CanonicalAction::new("owner", "tool.x", "/t", &[("k", "v")]);
        let variants = [
            CanonicalAction::new("other", "tool.x", "/t", &[("k", "v")]),
            CanonicalAction::new("owner", "tool.y", "/t", &[("k", "v")]),
            CanonicalAction::new("owner", "tool.x", "/u", &[("k", "v")]),
            CanonicalAction::new("owner", "tool.x", "/t", &[("k", "w")]),
            CanonicalAction::new("owner", "tool.x", "/t", &[("k", "v"), ("extra", "")]),
            CanonicalAction::new("owner", "tool.x", "/t", &[]),
            CanonicalAction::new("owner", "tool.x/t", "", &[("k", "v")]),
        ];
        for v in variants {
            assert_ne!(v.hash(), base.hash(), "{v:?}");
        }
        let p = CanonicalAction::new("o", "t", "x", &[("a", "b=c")]);
        let q = CanonicalAction::new("o", "t", "x", &[("a=b", "c")]);
        assert_ne!(p.hash(), q.hash());
    }
}
