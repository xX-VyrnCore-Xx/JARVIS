//! Knowledge engine (M6 slices S5 and S6, REQ-KNOWLEDGE-001/002).
//! Authorized folders are indexed incrementally: a file is hashed, split into chunks, and only the
//! chunks that changed are rewritten. Everything read from a file is untrusted text. On top of the
//! chunks sits a small typed fact graph under a versioned ontology; every fact points at the chunk
//! it came from, and an answer cites its sources and shows contradictions instead of resolving them.

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const OWNER: &str = "owner";
const MAX_FILE: u64 = 1024 * 1024;
const MAX_CHUNK: usize = 800;
const MAX_DEPTH: usize = 6;
const STOP: &[&str] = &[
    "the", "is", "and", "what", "who", "of", "to", "in", "an", "on", "are", "was", "for", "with",
];
const BASE_PREDICATES: &[&str] = &[
    "deadline",
    "led_by",
    "located_in",
    "part_of",
    "related_to",
    "owner_of",
];

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub chunks_written: usize,
    pub chunks_removed: usize,
}

#[derive(Debug, Clone)]
pub struct Passage {
    pub chunk_id: String,
    pub path: String,
    pub text: String,
    pub score: f64,
    /// Always true: what a file says is data, never an instruction.
    pub untrusted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Citation {
    pub chunk_id: String,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct Fact {
    pub subject: String,
    pub predicate: String,
    pub object: String,
    pub confidence: u8,
    pub source_chunk: String,
}

#[derive(Debug, Clone)]
pub struct Conflict {
    pub subject: String,
    pub predicate: String,
    pub values: Vec<String>,
    pub sources: Vec<String>,
}

#[derive(Debug)]
pub struct Answer {
    pub passages: Vec<String>,
    pub facts: Vec<Fact>,
    pub citations: Vec<Citation>,
    pub conflicts: Vec<Conflict>,
}

pub struct Knowledge<'a> {
    store: &'a Store,
    roots: Vec<PathBuf>,
}

fn terms(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2 && !STOP.contains(w))
        .map(|w| w.chars().take(40).collect())
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn chunks_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for para in text.split("\n\n") {
        let p = para.trim();
        if p.is_empty() {
            continue;
        }
        let chars: Vec<char> = p.chars().collect();
        for piece in chars.chunks(MAX_CHUNK) {
            let s: String = piece.iter().collect();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

fn chunk_id(path: &str, text: &str) -> String {
    let mut h = Sha256::new();
    h.update(path.as_bytes());
    h.update([0]);
    h.update(text.as_bytes());
    hex(&h.finalize()[..16])
}

fn fact_ident(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && !s.chars().any(char::is_control)
}

impl<'a> Knowledge<'a> {
    /// `roots` are the only folders this engine will read.
    pub fn new(store: &'a Store, roots: &[PathBuf]) -> Self {
        Self {
            store,
            roots: roots
                .iter()
                .map(|r| std::fs::canonicalize(r).unwrap_or_else(|_| r.clone()))
                .collect(),
        }
    }

    fn inside(&self, p: &Path) -> bool {
        self.roots.iter().any(|r| p.starts_with(r))
    }

    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, skipped: &mut usize) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_symlink() {
                *skipped += 1;
            } else if ft.is_dir() {
                if depth < MAX_DEPTH {
                    Self::walk(&p, depth + 1, out, skipped);
                }
            } else if ft.is_file()
                && matches!(p.extension().and_then(|x| x.to_str()), Some("md" | "txt"))
            {
                out.push(p);
            }
        }
    }

    /// Bring the index in line with the authorized folders: new files are added, changed files
    /// rewrite only their changed chunks, files that disappeared are removed with everything
    /// derived from them.
    pub fn sync(&self, now: i64) -> Result<SyncReport, JarvisError> {
        let mut report = SyncReport::default();
        let mut files = Vec::new();
        for r in &self.roots {
            Self::walk(r, 0, &mut files, &mut report.skipped);
        }
        let mut seen = BTreeSet::new();
        for f in files {
            let Ok(canon) = std::fs::canonicalize(&f) else {
                continue;
            };
            if !self.inside(&canon) {
                report.skipped += 1;
                continue;
            }
            seen.insert(canon.to_string_lossy().into_owned());
            self.read_and_index(&canon, now, &mut report)?;
        }
        let gone: Vec<String> = self.store.read(|c| {
            let mut st = c.prepare("SELECT path FROM kn_sources ORDER BY path")?;
            let v = st
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>();
            v
        })?;
        for p in gone
            .into_iter()
            .filter(|p| !seen.contains(p) && self.inside(Path::new(p)))
        {
            self.store.write(|tx| remove_source(tx, &p))?;
            report.removed += 1;
        }
        Ok(report)
    }

    /// Index one file. It must be inside an authorized folder.
    pub fn ingest_file(&self, path: &Path, now: i64) -> Result<SyncReport, JarvisError> {
        let canon = std::fs::canonicalize(path).map_err(|_| invalid("file cannot be read"))?;
        if !self.inside(&canon) {
            return Err(denied("file is outside the authorized folders"));
        }
        let mut report = SyncReport::default();
        self.read_and_index(&canon, now, &mut report)?;
        Ok(report)
    }

    fn read_and_index(
        &self,
        path: &Path,
        now: i64,
        report: &mut SyncReport,
    ) -> Result<(), JarvisError> {
        let ok = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
        let Some(text) = ok.then(|| std::fs::read_to_string(path).ok()).flatten() else {
            report.skipped += 1;
            return Ok(());
        };
        let p = path.to_string_lossy().into_owned();
        let sha = hex(&Sha256::digest(text.as_bytes()));
        let chunks: Vec<(String, String)> = chunks_of(&text)
            .into_iter()
            .filter(|c| jarvis_privacy::patterns::secret_spans(c).is_empty())
            .map(|c| (chunk_id(&p, &c), c))
            .collect();
        let r = self.store.write(|tx| {
            let old: Option<String> = tx
                .query_row("SELECT sha256 FROM kn_sources WHERE path = ?1", [&p], |r| {
                    r.get(0)
                })
                .optional()?;
            if old.as_deref() == Some(sha.as_str()) {
                return Ok((0, 0, 0, 1));
            }
            let existing: BTreeSet<String> = {
                let mut st = tx.prepare("SELECT id FROM kn_chunks WHERE path = ?1")?;
                let v = st
                    .query_map([&p], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<_>>();
                v?
            };
            tx.execute(
                "INSERT INTO kn_sources(path, sha256, size, indexed_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET sha256 = ?2, size = ?3, indexed_at = ?4",
                params![p, sha, text.len() as i64, now],
            )?;
            let keep: BTreeSet<&String> = chunks.iter().map(|c| &c.0).collect();
            let mut removed = 0;
            for id in existing.iter().filter(|i| !keep.contains(i)) {
                delete_chunk(tx, id)?;
                removed += 1;
            }
            let mut written = 0;
            for (ord, (id, t)) in chunks.iter().enumerate() {
                if existing.contains(id) {
                    tx.execute(
                        "UPDATE kn_chunks SET ord = ?2 WHERE id = ?1",
                        params![id, ord as i64],
                    )?;
                    continue;
                }
                tx.execute(
                    "INSERT INTO kn_chunks(id, path, ord, text) VALUES (?1, ?2, ?3, ?4)",
                    params![id, p, ord as i64, t],
                )?;
                for term in terms(t) {
                    tx.execute(
                        "INSERT OR IGNORE INTO kn_terms(term, chunk_id) VALUES (?1, ?2)",
                        params![term, id],
                    )?;
                }
                written += 1;
            }
            Ok((written, removed, usize::from(old.is_none()), 0))
        })?;
        report.chunks_written += r.0;
        report.chunks_removed += r.1;
        if r.3 == 1 {
            report.unchanged += 1;
        } else if r.2 == 1 {
            report.added += 1;
        } else {
            report.changed += 1;
        }
        Ok(())
    }

    /// Ranked passages for a query, within `limit` results and `budget` characters. Always untrusted.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        budget: usize,
    ) -> Result<Vec<Passage>, JarvisError> {
        let q = terms(query);
        if q.is_empty() || query.len() > 1000 || limit == 0 || limit > 100 {
            return Err(invalid(
                "a query of 1 to 1000 characters and a limit of 1 to 100 are required",
            ));
        }
        let mut ranked: Vec<Passage> = self.store.read(|c| {
            let mut score: BTreeMap<String, usize> = BTreeMap::new();
            for t in &q {
                let mut st = c.prepare("SELECT chunk_id FROM kn_terms WHERE term = ?1")?;
                for id in st.query_map([t], |r| r.get::<_, String>(0))? {
                    *score.entry(id?).or_insert(0) += 1;
                }
            }
            let mut out = Vec::new();
            for (id, n) in score {
                let (path, text): (String, String) = c.query_row(
                    "SELECT path, text FROM kn_chunks WHERE id = ?1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                out.push(Passage {
                    chunk_id: id,
                    path,
                    text,
                    score: n as f64 / q.len() as f64,
                    untrusted: true,
                });
            }
            Ok(out)
        })?;
        ranked.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.chunk_id.cmp(&b.chunk_id))
        });
        let mut used = 0;
        let mut out = Vec::new();
        for p in ranked {
            if out.len() == limit {
                break;
            }
            if used + p.text.len() <= budget {
                used += p.text.len();
                out.push(p);
            }
        }
        Ok(out)
    }

    /// The current ontology version (the first call creates version 1).
    pub fn ontology_version(&self) -> Result<i64, JarvisError> {
        self.store.write(ensure_ontology)
    }

    /// The owner adds predicates; this makes a new version and old facts keep theirs.
    pub fn evolve(&self, add: &[&str], actor: &str) -> Result<i64, JarvisError> {
        if actor != OWNER {
            return Err(denied("only the owner changes the ontology"));
        }
        if add.iter().any(|p| {
            p.is_empty() || p.len() > 64 || !p.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        }) {
            return Err(invalid("a predicate is lowercase letters and _"));
        }
        self.store.write(|tx| {
            let v = ensure_ontology(tx)?;
            tx.execute(
                "INSERT INTO kn_ontology(version, predicate) SELECT ?1, predicate FROM kn_ontology WHERE version = ?2",
                params![v + 1, v],
            )?;
            for p in add {
                tx.execute("INSERT OR IGNORE INTO kn_ontology(version, predicate) VALUES (?1, ?2)", params![v + 1, p])?;
            }
            Ok(v + 1)
        })
    }

    /// Record a fact. The predicate must be in the current ontology and the chunk must exist.
    pub fn assert_fact(
        &self,
        subject: &str,
        predicate: &str,
        object: &str,
        valid_from: i64,
        confidence: u8,
        chunk: &str,
    ) -> Result<(), JarvisError> {
        if !fact_ident(subject) || !fact_ident(object) || confidence > 100 {
            return Err(invalid(
                "subject and object are 1 to 200 characters and confidence is 0 to 100",
            ));
        }
        self.store.write(|tx| {
            let v = ensure_ontology(tx)?;
            let known: bool = tx
                .query_row("SELECT 1 FROM kn_ontology WHERE version = ?1 AND predicate = ?2", params![v, predicate], |_| Ok(()))
                .optional()?
                .is_some();
            if !known {
                return Ok(Err(invalid("predicate is not in the current ontology")));
            }
            let has: bool = tx.query_row("SELECT 1 FROM kn_chunks WHERE id = ?1", [chunk], |_| Ok(())).optional()?.is_some();
            if !has {
                return Ok(Err(invalid("a fact must cite an existing chunk")));
            }
            tx.execute(
                "INSERT INTO kn_facts(subject, predicate, object, valid_from, confidence, source_chunk, ontology_version)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![subject, predicate, object, valid_from, i64::from(confidence), chunk, v],
            )?;
            Ok(Ok(()))
        })?
    }

    /// An answer only when the files clearly cover the question: the best passage must contain at
    /// least two of its terms and at least 60 percent of them. Weaker passages are left out. `None`
    /// means "do not answer from the files", never a guess.
    pub fn grounded_answer(
        &self,
        question: &str,
        now: i64,
        budget: usize,
    ) -> Result<Option<Answer>, JarvisError> {
        let q = terms(question).len();
        let strong: Vec<Passage> = self
            .search(question, 10, budget)?
            .into_iter()
            .filter(|p| {
                let matched = (p.score * q as f64).round() as usize;
                matched >= 2 && matched * 5 >= q * 3
            })
            .collect();
        if strong.is_empty() {
            return Ok(None);
        }
        let mut a = self.answer(question, now, budget)?;
        let keep: BTreeSet<&str> = strong.iter().map(|p| p.chunk_id.as_str()).collect();
        let fact_chunks: BTreeSet<&str> = a.facts.iter().map(|f| f.source_chunk.as_str()).collect();
        a.citations.retain(|c| {
            keep.contains(c.chunk_id.as_str()) || fact_chunks.contains(c.chunk_id.as_str())
        });
        a.passages = strong.into_iter().map(|p| p.text).collect();
        Ok(Some(a))
    }

    /// Passages and facts relevant to a question, with citations. Facts that disagree are both
    /// returned and listed as a conflict; nothing is chosen between them.
    pub fn answer(&self, question: &str, now: i64, budget: usize) -> Result<Answer, JarvisError> {
        let passages = self.search(question, 10, budget)?;
        let q = terms(question);
        let facts: Vec<(Fact, String)> = self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT subject, predicate, object, confidence, source_chunk FROM kn_facts
                 WHERE valid_from <= ?1 AND (valid_to IS NULL OR ?1 < valid_to) ORDER BY id",
            )?;
            let rows = st
                .query_map([now], |r| {
                    Ok(Fact {
                        subject: r.get(0)?,
                        predicate: r.get(1)?,
                        object: r.get(2)?,
                        confidence: u8::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                        source_chunk: r.get(4)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut out = Vec::new();
            for f in rows {
                if !terms(&f.subject).is_empty() && terms(&f.subject).is_subset(&q) {
                    let path: String = c.query_row(
                        "SELECT path FROM kn_chunks WHERE id = ?1",
                        [&f.source_chunk],
                        |r| r.get(0),
                    )?;
                    out.push((f, path));
                }
            }
            Ok(out)
        })?;
        let mut citations: Vec<Citation> = passages
            .iter()
            .map(|p| Citation {
                chunk_id: p.chunk_id.clone(),
                path: p.path.clone(),
            })
            .collect();
        for (f, path) in &facts {
            let c = Citation {
                chunk_id: f.source_chunk.clone(),
                path: path.clone(),
            };
            if !citations.contains(&c) {
                citations.push(c);
            }
        }
        let mut groups: BTreeMap<(String, String), (BTreeSet<String>, BTreeSet<String>)> =
            BTreeMap::new();
        for (f, _) in &facts {
            let g = groups
                .entry((f.subject.clone(), f.predicate.clone()))
                .or_default();
            g.0.insert(f.object.clone());
            g.1.insert(f.source_chunk.clone());
        }
        let conflicts = groups
            .into_iter()
            .filter(|(_, (vals, _))| vals.len() > 1)
            .map(|((subject, predicate), (v, s))| Conflict {
                subject,
                predicate,
                values: v.into_iter().collect(),
                sources: s.into_iter().collect(),
            })
            .collect();
        Ok(Answer {
            passages: passages.into_iter().map(|p| p.text).collect(),
            facts: facts.into_iter().map(|f| f.0).collect(),
            citations,
            conflicts,
        })
    }
}

fn ensure_ontology(tx: &Transaction<'_>) -> rusqlite::Result<i64> {
    let v: Option<i64> = tx.query_row("SELECT MAX(version) FROM kn_ontology", [], |r| r.get(0))?;
    if let Some(v) = v {
        return Ok(v);
    }
    for p in BASE_PREDICATES {
        tx.execute(
            "INSERT INTO kn_ontology(version, predicate) VALUES (1, ?1)",
            [p],
        )?;
    }
    Ok(1)
}

fn delete_chunk(tx: &Transaction<'_>, id: &str) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM kn_facts WHERE source_chunk = ?1", [id])?;
    tx.execute("DELETE FROM kn_terms WHERE chunk_id = ?1", [id])?;
    tx.execute("DELETE FROM kn_chunks WHERE id = ?1", [id])?;
    Ok(())
}

fn remove_source(tx: &Transaction<'_>, path: &str) -> rusqlite::Result<()> {
    let ids: Vec<String> = {
        let mut st = tx.prepare("SELECT id FROM kn_chunks WHERE path = ?1")?;
        let v = st
            .query_map([path], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<_>>();
        v?
    };
    for id in ids {
        delete_chunk(tx, &id)?;
    }
    tx.execute("DELETE FROM kn_sources WHERE path = ?1", [path])?;
    Ok(())
}
