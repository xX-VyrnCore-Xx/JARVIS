//! Perception: intent, entities and ambiguity from the owner's message. Rule-based and
//! deterministic (en, it, es); anything it cannot place is reported as ambiguous rather than guessed.

use jarvis_gateway::identity::detect_language;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Impact {
    Low,
    /// Destroys, sends, pays, publishes or executes: hard or impossible to undo.
    High,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    Action { verb: String, impact: Impact },
    Question,
    Chat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityKind {
    Path,
    File,
    Email,
    Number,
    Quoted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entity {
    pub kind: EntityKind,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ambiguity {
    /// An action with nothing concrete to act on.
    MissingTarget,
    /// "it", "that", "them": refers to something the message does not name.
    Reference(String),
    /// "all", "everything": the scope is unbounded.
    Wildcard(String),
    /// A payment or transfer without an amount.
    MissingAmount,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Perception {
    pub language: String,
    pub intent: Intent,
    pub entities: Vec<Entity>,
    pub ambiguities: Vec<Ambiguity>,
}

const HIGH: &[&str] = &[
    "delete",
    "remove",
    "erase",
    "wipe",
    "overwrite",
    "format",
    "send",
    "email",
    "pay",
    "transfer",
    "wire",
    "publish",
    "share",
    "post",
    "install",
    "uninstall",
    "execute",
    "run",
    "elimina",
    "cancella",
    "rimuovi",
    "invia",
    "manda",
    "paga",
    "bonifico",
    "pubblica",
    "condividi",
    "installa",
    "esegui",
    "borra",
    "envía",
    "envia",
    "transfiere",
    "publica",
    "comparte",
    "instala",
    "ejecuta",
];
const LOW: &[&str] = &[
    "open",
    "read",
    "show",
    "find",
    "search",
    "list",
    "summarize",
    "summarise",
    "apri",
    "leggi",
    "mostra",
    "cerca",
    "riassumi",
    "abre",
    "lee",
    "muestra",
    "busca",
    "resume",
];
const IT_ONLY: &[&str] = &[
    "elimina",
    "cancella",
    "rimuovi",
    "invia",
    "manda",
    "paga",
    "bonifico",
    "pubblica",
    "condividi",
    "installa",
    "esegui",
    "apri",
    "leggi",
    "mostra",
    "cerca",
    "riassumi",
];
const ES_ONLY: &[&str] = &[
    "borra",
    "envía",
    "envia",
    "transfiere",
    "publica",
    "comparte",
    "instala",
    "ejecuta",
    "abre",
    "lee",
    "muestra",
    "busca",
    "resume",
];
const REFERENCES: &[&str] = &[
    "it", "that", "this", "them", "those", "these", "lo", "la", "li", "quello", "quella", "questo",
    "esso", "eso", "ese", "esa", "esto", "ellos",
];
const WILDCARDS: &[&str] = &[
    "all",
    "everything",
    "every",
    "tutto",
    "tutti",
    "tutte",
    "todo",
    "todos",
    "todas",
];
const PAYMENT: &[&str] = &["pay", "transfer", "wire", "paga", "bonifico", "transfiere"];
const QUESTION_WORDS: &[&str] = &[
    "what", "how", "why", "when", "where", "who", "che", "come", "perché", "quando", "dove", "chi",
    "qué", "cómo", "por", "cuándo", "dónde", "quién",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| c.is_whitespace() || ",;:!()[]".contains(c))
        .map(|w| w.trim_matches(|c: char| c == '?' || c == '.' || c == '"' || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn entities(text: &str) -> Vec<Entity> {
    let mut out = vec![];
    for raw in text.split_whitespace() {
        let t = raw.trim_matches(|c: char| ",;:!?()[]\"'".contains(c));
        let t = t.strip_suffix('.').unwrap_or(t);
        if t.is_empty() {
            continue;
        }
        let ent = if t.starts_with('/') || t.starts_with("~/") {
            Some(EntityKind::Path)
        } else if t.contains('@') && t.contains('.') && !t.starts_with('@') {
            Some(EntityKind::Email)
        } else if t.chars().next().is_some_and(|c| c.is_ascii_digit())
            && t.chars().all(|c| c.is_ascii_digit() || ".,€$%".contains(c))
        {
            Some(EntityKind::Number)
        } else if t.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && stem.chars().any(char::is_alphabetic)
        }) {
            Some(EntityKind::File)
        } else {
            None
        };
        if let Some(kind) = ent {
            out.push(Entity {
                kind,
                text: t.to_string(),
            });
        }
    }
    let mut rest = text;
    while let Some(i) = rest.find('"') {
        let after = &rest[i + 1..];
        let Some(j) = after.find('"') else { break };
        if j > 0 {
            out.push(Entity {
                kind: EntityKind::Quoted,
                text: after[..j].to_string(),
            });
        }
        rest = &after[j + 1..];
    }
    out
}

pub fn perceive(text: &str, languages: &[String]) -> Perception {
    let language = detect_language(text, languages);
    let w = words(text);
    let entities = entities(text);
    let verb = w
        .iter()
        .find(|x| HIGH.contains(&x.as_str()))
        .map(|v| (v.clone(), Impact::High))
        .or_else(|| {
            w.iter()
                .find(|x| LOW.contains(&x.as_str()))
                .map(|v| (v.clone(), Impact::Low))
        });
    let asks = w
        .first()
        .is_some_and(|f| QUESTION_WORDS.contains(&f.as_str()));
    let ends_q = text.trim_end().ends_with('?');
    let intent = match verb {
        // "When did the office open?" is a question even though it contains a verb.
        Some((_, Impact::Low)) if ends_q || asks => Intent::Question,
        Some((_, Impact::High)) if asks => Intent::Question,
        Some((verb, impact)) => Intent::Action { verb, impact },
        None if ends_q || asks => Intent::Question,
        None => Intent::Chat,
    };
    // A short message may carry no stop words; the language of its verb then decides.
    let verb_lang = match &intent {
        Intent::Action { verb, .. } => {
            if IT_ONLY.contains(&verb.as_str()) {
                Some("it")
            } else if ES_ONLY.contains(&verb.as_str()) {
                Some("es")
            } else {
                None
            }
        }
        _ => None,
    };
    let language = match verb_lang {
        Some(l) if language == "en" && languages.iter().any(|x| x == l) => l.to_string(),
        _ => language,
    };
    let mut ambiguities = vec![];
    if let Intent::Action { verb, .. } = &intent {
        let concrete = entities.iter().any(|e| {
            matches!(
                e.kind,
                EntityKind::Path | EntityKind::File | EntityKind::Email | EntityKind::Quoted
            )
        });
        if !concrete {
            ambiguities.push(Ambiguity::MissingTarget);
        }
        if let Some(r) = w.iter().find(|x| REFERENCES.contains(&x.as_str())) {
            if !concrete {
                ambiguities.push(Ambiguity::Reference(r.clone()));
            }
        }
        if let Some(a) = w.iter().find(|x| WILDCARDS.contains(&x.as_str())) {
            ambiguities.push(Ambiguity::Wildcard(a.clone()));
        }
        if PAYMENT.contains(&verb.as_str())
            && !entities.iter().any(|e| e.kind == EntityKind::Number)
        {
            ambiguities.push(Ambiguity::MissingAmount);
        }
    }
    Perception {
        language,
        intent,
        entities,
        ambiguities,
    }
}

/// The question to ask before doing anything, when the request is high-impact and not clear enough.
pub fn clarification(p: &Perception) -> Option<String> {
    let Intent::Action {
        verb,
        impact: Impact::High,
    } = &p.intent
    else {
        return None;
    };
    if p.ambiguities.is_empty() {
        return None;
    }
    Some(match p.language.as_str() {
        "it" => format!("Prima di procedere con \"{verb}\": su quale elemento preciso devo agire, e confermi la portata? Non farò nulla finché non è chiaro."),
        "es" => format!("Antes de continuar con \"{verb}\": ¿sobre qué elemento exacto debo actuar y confirmas el alcance? No haré nada hasta que quede claro."),
        _ => format!("Before I proceed with \"{verb}\": which exact item should I act on, and do you confirm the scope? I will not do anything until it is clear."),
    })
}
