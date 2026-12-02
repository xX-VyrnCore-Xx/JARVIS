//! Verification: a claim is only presented as supported when the passages it cites actually contain
//! its content. Otherwise it is marked uncertain and the answer says so.

use crate::retrieval::Passage;
use jarvis_store::index::terms;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub text: String,
    /// Object ids of the passages the claim relies on.
    pub evidence: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Supported,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub claim: Claim,
    pub support: Support,
    /// Share of the claim's content words found in the cited passages, 0..=1.
    pub coverage: f32,
}

const MIN_COVERAGE: f32 = 0.75;

fn content_words(text: &str) -> BTreeSet<String> {
    terms(text.as_bytes())
        .into_iter()
        .filter(|t| t.len() > 3 || t.chars().any(|c| c.is_ascii_digit()))
        .collect()
}

/// Every figure in the claim must appear in the cited passages: a changed number is the classic
/// way for a fluent claim to be wrong while sharing most of its words with the source.
fn numbers_present(claim: &str, cited_words: &BTreeSet<String>) -> bool {
    terms(claim.as_bytes())
        .into_iter()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .all(|t| cited_words.contains(&t))
}

pub fn check(claims: &[Claim], passages: &[Passage]) -> Vec<Checked> {
    claims
        .iter()
        .map(|c| {
            let words = content_words(&c.text);
            let cited: BTreeSet<String> = passages
                .iter()
                .filter(|p| c.evidence.contains(&p.object_id))
                .flat_map(|p| content_words(p.text.as_data()))
                .collect();
            let coverage = if words.is_empty() || cited.is_empty() {
                0.0
            } else {
                words.iter().filter(|w| cited.contains(*w)).count() as f32 / words.len() as f32
            };
            Checked {
                claim: c.clone(),
                support: if coverage >= MIN_COVERAGE && numbers_present(&c.text, &cited) {
                    Support::Supported
                } else {
                    Support::Unsupported
                },
                coverage,
            }
        })
        .collect()
}

/// The answer text: supported claims as they are, unsupported ones marked, plus a plain statement of
/// the uncertainty in the owner's language.
pub fn render(checked: &[Checked], language: &str) -> String {
    let (mark, note) = match language {
        "it" => (
            "(non verificato)",
            "Incertezza: {n} affermazione/i non verificabile/i con le fonti disponibili.",
        ),
        "es" => (
            "(no verificado)",
            "Incertidumbre: {n} afirmación(es) no se pueden verificar con las fuentes disponibles.",
        ),
        _ => (
            "(unverified)",
            "Uncertainty: {n} claim(s) could not be verified against the available sources.",
        ),
    };
    let mut out: Vec<String> = checked
        .iter()
        .map(|c| match c.support {
            Support::Supported => c.claim.text.clone(),
            Support::Unsupported => format!("{mark} {}", c.claim.text),
        })
        .collect();
    let n = checked
        .iter()
        .filter(|c| c.support == Support::Unsupported)
        .count();
    if n > 0 {
        out.push(note.replace("{n}", &n.to_string()));
    }
    out.join("\n")
}
