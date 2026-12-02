//! Persistent identity (REQ-COGNITIVE-003): a versioned profile in the database (professional,
//! intelligent, contextually ironic, multilingual), the system prompt derived from it, and the
//! language and humor decisions that depend on the conversation. The same prompt goes to every
//! provider, so switching provider keeps the persona. The profile is configuration, not a claim about
//! consciousness.

use crate::selfmodel::SelfModel;
use crate::types::{GenRequest, Message, Role};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub traits: Vec<String>,
    /// Language codes the persona speaks, `en` first.
    pub languages: Vec<String>,
    /// Persona instructions per language code; every language needs one.
    pub persona: BTreeMap<String, String>,
    /// Topics where irony is never used (matched case-insensitively as substrings).
    pub no_humor_topics: Vec<String>,
}

fn bad(m: impl Into<String>) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

impl Identity {
    pub fn parse(text: &str) -> Result<Self, JarvisError> {
        let i: Self = toml::from_str(text).map_err(|e| bad(format!("invalid identity: {e}")))?;
        i.validate()?;
        Ok(i)
    }

    pub fn validate(&self) -> Result<(), JarvisError> {
        let clean =
            |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control) && s.len() <= 2_000;
        if !clean(&self.name) || self.name.len() > 40 {
            return Err(bad(
                "identity name is empty, too long or has control characters",
            ));
        }
        if self.traits.is_empty() || !self.traits.iter().all(|t| clean(t)) {
            return Err(bad("identity needs at least one valid trait"));
        }
        if self.languages.first().map(String::as_str) != Some("en") {
            return Err(bad("the first language must be en (the fallback)"));
        }
        for l in &self.languages {
            if l.len() != 2 || !l.chars().all(|c| c.is_ascii_lowercase()) {
                return Err(bad(format!("invalid language code {l:?}")));
            }
            if !self.persona.get(l).is_some_and(|p| clean_multiline(p)) {
                return Err(bad(format!("no valid persona text for language {l}")));
            }
        }
        if self.persona.keys().any(|k| !self.languages.contains(k)) {
            return Err(bad("persona text for a language that is not listed"));
        }
        if self.no_humor_topics.iter().any(|t| t.trim().is_empty()) {
            return Err(bad("empty no-humor topic"));
        }
        Ok(())
    }
}

fn clean_multiline(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 2_000 && !s.chars().any(|c| c.is_control() && c != '\n')
}

/// Versioned storage of identity profiles. A new version never overwrites an old one, so a bad
/// profile can be rolled back with [`IdentityStore::activate`].
pub struct IdentityStore<'a>(pub &'a Store);

impl IdentityStore<'_> {
    pub fn save(&self, id: &Identity, note: &str) -> Result<u32, JarvisError> {
        id.validate()?;
        let body = serde_json::to_string(id).map_err(|_| bad("identity not serializable"))?;
        self.0.write(|tx| {
            let v: u32 = tx.query_row(
                "SELECT COALESCE(MAX(version), 0) + 1 FROM identity_profiles",
                [],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO identity_profiles(version, body, note, created_at) VALUES (?1, ?2, ?3, ?4)",
                (v, &body, note, jarvis_contracts::now_unix_ms()),
            )?;
            tx.execute(
                "INSERT INTO identity_active(id, version) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET version = ?1",
                [v],
            )?;
            Ok(v)
        })
    }

    pub fn active(&self) -> Result<Option<(u32, Identity)>, JarvisError> {
        let row: Option<(u32, String)> = self.0.read(|c| {
            match c.query_row(
                "SELECT p.version, p.body FROM identity_active a JOIN identity_profiles p ON p.version = a.version",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ) {
                Ok(r) => Ok(Some(r)),
                Err(jarvis_store::rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(e),
            }
        })?;
        row.map(|(v, b)| {
            let i: Identity =
                serde_json::from_str(&b).map_err(|_| bad("stored identity is damaged"))?;
            i.validate()?;
            Ok((v, i))
        })
        .transpose()
    }

    pub fn activate(&self, version: u32) -> Result<(), JarvisError> {
        let n = self.0.write(|tx| {
            tx.execute(
                "UPDATE identity_active SET version = ?1 WHERE id = 1 AND EXISTS(SELECT 1 FROM identity_profiles WHERE version = ?1)",
                [version],
            )
        })?;
        if n == 0 {
            return Err(bad("unknown identity version"));
        }
        Ok(())
    }

    pub fn versions(&self) -> Result<Vec<(u32, String)>, JarvisError> {
        self.0.read(|c| {
            c.prepare("SELECT version, note FROM identity_profiles ORDER BY version")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
    }
}

/// Best guess of the language of `text` among `supported` (stop-word scoring, no model): `en` when
/// nothing is recognised. Short or mixed text can be misjudged; the persona then answers in English.
pub fn detect_language(text: &str, supported: &[String]) -> String {
    const WORDS: &[(&str, &[&str])] = &[
        (
            "en",
            &[
                "the", "and", "is", "are", "what", "how", "with", "you", "please", "this", "that",
                "my",
            ],
        ),
        (
            "it",
            &[
                "il", "lo", "la", "gli", "che", "non", "per", "con", "una", "sono", "come", "puoi",
                "mi", "del", "della", "è",
            ],
        ),
        (
            "es",
            &[
                "el", "los", "las", "que", "por", "con", "una", "para", "como", "puedes", "mi",
                "del", "es", "está", "qué",
            ],
        ),
        (
            "fr",
            &[
                "le", "les", "des", "est", "pour", "avec", "une", "pas", "que", "vous", "peux",
                "mon", "dans", "où",
            ],
        ),
        (
            "de",
            &[
                "der", "die", "das", "und", "ist", "nicht", "mit", "ein", "eine", "ich", "kannst",
                "mein", "für",
            ],
        ),
    ];
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != 'è' && c != 'é')
        .filter(|w| !w.is_empty())
        .collect();
    WORDS
        .iter()
        .filter(|(l, _)| supported.iter().any(|s| s == l))
        .map(|(l, set)| (*l, words.iter().filter(|w| set.contains(w)).count()))
        .filter(|(_, n)| *n > 0)
        .max_by_key(|(l, n)| (*n, *l == "en"))
        .map_or_else(|| "en".to_string(), |(l, _)| l.to_string())
}

/// Irony is allowed unless the message touches a topic where it would be unkind or unsafe.
pub fn irony_allowed(id: &Identity, user_text: &str) -> bool {
    let t = user_text.to_lowercase();
    !id.no_humor_topics
        .iter()
        .any(|k| t.contains(&k.to_lowercase()))
}

/// The system prompt: persona in the user's language, humor rule, and what the system can and cannot
/// do right now. Contains no user data, resources, goals or performance figures, so it is safe for any
/// provider.
pub fn system_prompt(id: &Identity, model: &SelfModel, user_text: &str) -> String {
    let lang = detect_language(user_text, &id.languages);
    let persona = id
        .persona
        .get(&lang)
        .or_else(|| id.persona.get("en"))
        .cloned()
        .unwrap_or_default();
    let humor = if irony_allowed(id, user_text) {
        "Humor: dry, light irony is welcome when it fits; never at the user's expense."
    } else {
        "Humor: none in this conversation; be warm, plain and serious."
    };
    format!(
        "You are {}. Character: {}.\nReply in the language of the user's message ({lang}).\n{persona}\n{humor}\n{}",
        id.name,
        id.traits.join(", "),
        model.describe_for_prompt()
    )
}

/// The request with the persona in front of any system text the caller supplied.
pub fn with_persona(req: &GenRequest, system: &str) -> GenRequest {
    let mut messages = vec![Message::new(Role::System, system)];
    messages.extend(req.messages.iter().cloned());
    GenRequest {
        messages,
        ..req.clone()
    }
}
