//! Hybrid retrieval over what the requester may see (REQ-MEMORY-003).

use crate::{
    actor_ok, denied, ident_ok, index, invalid, load, scope_ok, Item, MemType, Memory, OWNER,
};
use jarvis_contracts::JarvisError;
use rusqlite::{params, Connection};
use std::collections::BTreeMap;

pub const MAX_LIMIT: usize = 100;
pub const MAX_QUERY: usize = 1000;
/// Below this cosine a vector match alone is not an answer.
const MIN_VECTOR: f64 = 0.45;
const DAY: f64 = 86_400_000.0;

#[derive(Clone, Debug)]
pub struct Query {
    /// `owner` or `agent:<id>`.
    pub requester: String,
    /// Restrict to one scope; it must be one the requester may see.
    pub scope: Option<String>,
    pub text: String,
    pub limit: usize,
    /// Most characters of memory text the answer may carry.
    pub budget: usize,
    pub now: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Text,
    Vector,
    Graph,
}

#[derive(Debug)]
pub struct Hit {
    pub item: Item,
    pub score: f64,
    pub via: Via,
}

/// Scopes `requester` may read: its own, plus the shared ones it is allowed. The owner reads the
/// owner scope and every shared one, never an agent's private notes.
pub(crate) fn visible(conn: &Connection, requester: &str) -> rusqlite::Result<Vec<String>> {
    if requester == OWNER {
        let mut v = vec![OWNER.to_string()];
        let mut st = conn.prepare(
            "SELECT DISTINCT scope FROM mem_items WHERE scope LIKE 'shared:%' ORDER BY scope",
        )?;
        v.extend(
            st.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        );
        Ok(v)
    } else {
        let mut v = vec![requester.to_string()];
        let mut st = conn.prepare("SELECT name FROM mem_shares WHERE agent = ?1 ORDER BY name")?;
        v.extend(
            st.query_map([requester], |r| {
                Ok(format!("shared:{}", r.get::<_, String>(0)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        );
        Ok(v)
    }
}

fn half_life_days(k: MemType) -> f64 {
    match k {
        MemType::Working => 1.0,
        MemType::ShortTerm => 7.0,
        MemType::Episodic => 90.0,
        MemType::Prospective => 30.0,
        _ => 365.0,
    }
}

impl Memory<'_> {
    fn check_query(q: &Query) -> Result<String, JarvisError> {
        if !actor_ok(&q.requester) {
            return Err(invalid("requester must be owner or agent:<id>"));
        }
        let text = crate::normalize(&q.text);
        if text.is_empty() || text.len() > MAX_QUERY || text.chars().any(char::is_control) {
            return Err(invalid(
                "query must be 1 to 1000 characters without control characters",
            ));
        }
        if q.limit == 0 || q.limit > MAX_LIMIT {
            return Err(invalid("limit is 1 to 100"));
        }
        if q.scope.as_deref().is_some_and(|s| !scope_ok(s)) {
            return Err(invalid("scope must be owner, agent:<id> or shared:<name>"));
        }
        Ok(text)
    }

    /// Ranked answers, never more than `limit` and never more text than `budget`.
    /// Closed, expired and out-of-scope items are not candidates.
    pub fn search(&self, q: &Query) -> Result<Vec<Hit>, JarvisError> {
        let text = Self::check_query(q)?;
        let scopes = self.store.read(|c| visible(c, &q.requester))?;
        let scopes: Vec<String> = match &q.scope {
            Some(s) if scopes.contains(s) => vec![s.clone()],
            Some(_) => return Err(denied("that scope is not visible to this requester")),
            None => scopes,
        };
        let qterms = index::terms(&text);
        let qvec = index::vector(&text);
        let ranked = self.store.read(|conn| {
            let mut cands: BTreeMap<String, (Item, f64, f64)> = BTreeMap::new();
            for scope in &scopes {
                let mut st = conn.prepare(
                    "SELECT id FROM mem_items WHERE scope = ?1 AND state IN ('current', 'alternative')
                     AND valid_from <= ?2 AND (retain_until IS NULL OR retain_until > ?2) ORDER BY id",
                )?;
                let ids = st.query_map(params![scope, q.now], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
                for id in ids {
                    let Some(item) = load(conn, &id)? else { continue };
                    let hit: i64 = if qterms.is_empty() {
                        0
                    } else {
                        let mut n = 0;
                        for t in &qterms {
                            n += conn.query_row(
                                "SELECT COUNT(*) FROM mem_terms WHERE item_id = ?1 AND term = ?2",
                                params![id, t],
                                |r| r.get::<_, i64>(0),
                            )?;
                        }
                        n
                    };
                    let text_score = if qterms.is_empty() { 0.0 } else { hit as f64 / qterms.len() as f64 };
                    let vec_score = conn
                        .query_row("SELECT vec FROM mem_vec WHERE item_id = ?1", [&id], |r| r.get::<_, Vec<u8>>(0))
                        .ok()
                        .and_then(|b| index::from_blob(&b))
                        .map_or(0.0, |v| index::cosine(&qvec, &v));
                    cands.insert(id, (item, text_score, vec_score));
                }
            }
            let mut hits: BTreeMap<String, Hit> = BTreeMap::new();
            for (id, (item, t, v)) in &cands {
                if *t <= 0.0 && *v < MIN_VECTOR {
                    continue;
                }
                let age = (q.now - item.valid_from).max(0) as f64 / DAY;
                let recency = 0.5f64.powf(age / half_life_days(item.kind));
                let score = 0.6 * t + 0.4 * v + 0.2 * recency + 0.05 * f64::from(item.confidence) / 100.0;
                let via = if *t > 0.0 { Via::Text } else { Via::Vector };
                hits.insert(id.clone(), Hit { item: item.clone(), score, via });
            }
            // Neighbors of what matched come along, always below the thing that pulled them in.
            let primary: Vec<(String, f64)> = hits.iter().map(|(i, h)| (i.clone(), h.score)).collect();
            let mut linked: BTreeMap<String, f64> = BTreeMap::new();
            for (id, sc) in &primary {
                let mut st = conn.prepare("SELECT dst FROM mem_links WHERE src = ?1 UNION SELECT src FROM mem_links WHERE dst = ?1")?;
                for n in st.query_map([id], |r| r.get::<_, String>(0))? {
                    let n = n?;
                    if cands.contains_key(&n) && !hits.contains_key(&n) {
                        let e = linked.entry(n).or_insert(0.0);
                        *e = e.max(0.5 * sc);
                    }
                }
            }
            for (id, sc) in linked {
                let item = cands[&id].0.clone();
                hits.insert(id, Hit { item, score: sc, via: Via::Graph });
            }
            let mut out: Vec<Hit> = hits.into_values().collect();
            out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.item.id.cmp(&b.item.id)));
            Ok(out)
        })?;
        let mut used = 0usize;
        let mut out = Vec::new();
        for h in ranked {
            if out.len() == q.limit {
                break;
            }
            let n = h.item.body.len();
            if used + n <= q.budget {
                used += n;
                out.push(h);
            }
        }
        Ok(out)
    }

    /// The owner lets an agent read a shared scope.
    pub fn share(&self, name: &str, agent: &str, actor: &str) -> Result<(), JarvisError> {
        self.share_change(name, agent, actor, true)
    }

    /// Withdraw it.
    pub fn unshare(&self, name: &str, agent: &str, actor: &str) -> Result<(), JarvisError> {
        self.share_change(name, agent, actor, false)
    }

    fn share_change(
        &self,
        name: &str,
        agent: &str,
        actor: &str,
        on: bool,
    ) -> Result<(), JarvisError> {
        if actor != OWNER {
            return Err(denied("only the owner changes sharing"));
        }
        if !ident_ok(name) || !agent.starts_with("agent:") || !actor_ok(agent) {
            return Err(invalid("a shared name and an agent:<id> are required"));
        }
        self.store.write(|tx| {
            if on {
                tx.execute(
                    "INSERT OR IGNORE INTO mem_shares(name, agent) VALUES (?1, ?2)",
                    params![name, agent],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM mem_shares WHERE name = ?1 AND agent = ?2",
                    params![name, agent],
                )?;
            }
            Ok(())
        })
    }

    /// Relate two items the actor can see. The relation is a short lowercase word.
    pub fn link(
        &self,
        src: &str,
        dst: &str,
        relation: &str,
        actor: &str,
        now: i64,
    ) -> Result<(), JarvisError> {
        let rel_ok = !relation.is_empty()
            && relation.len() <= 64
            && relation
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !rel_ok || !actor_ok(actor) || src == dst {
            return Err(invalid(
                "a relation is lowercase letters, digits or _, between two different items",
            ));
        }
        self.store.write(|tx| {
            let scopes = visible(tx, actor)?;
            let mut seen = Vec::new();
            for id in [src, dst] {
                let sc: Option<String> = tx
                    .query_row("SELECT scope FROM mem_items WHERE id = ?1", [id], |r| {
                        r.get(0)
                    })
                    .ok();
                let Some(sc) = sc else {
                    return Ok(Err(invalid("both items must exist")));
                };
                seen.push(sc);
            }
            if seen.iter().any(|s| !scopes.contains(s)) {
                return Ok(Err(denied(
                    "both items must be in scopes this actor can see",
                )));
            }
            tx.execute(
                "INSERT OR IGNORE INTO mem_links(src, dst, relation, at) VALUES (?1, ?2, ?3, ?4)",
                params![src, dst, relation, now],
            )?;
            Ok(Ok(()))
        })?
    }

    /// Delete one memory and everything derived from it: its sources, index entries and links.
    /// The owner may delete anything; an agent only what is in its own scope.
    pub fn forget(&self, id: &str, actor: &str) -> Result<(), JarvisError> {
        if !actor_ok(actor) {
            return Err(invalid("actor must be owner or agent:<id>"));
        }
        self.store.write(|tx| {
            let scope: Option<String> = tx
                .query_row("SELECT scope FROM mem_items WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .ok();
            let Some(scope) = scope else {
                return Ok(Err(invalid("no such memory")));
            };
            if actor != OWNER && actor != scope {
                return Ok(Err(denied("an agent may delete only its own memories")));
            }
            for sql in [
                "DELETE FROM mem_terms WHERE item_id = ?1",
                "DELETE FROM mem_vec WHERE item_id = ?1",
                "DELETE FROM mem_links WHERE src = ?1 OR dst = ?1",
                "DELETE FROM mem_sources WHERE item_id = ?1",
                "UPDATE mem_items SET supersedes = NULL WHERE supersedes = ?1",
                "DELETE FROM mem_items WHERE id = ?1",
            ] {
                tx.execute(sql, [id])?;
            }
            Ok(Ok(()))
        })?
    }
}

impl Memory<'_> {
    /// Replace the text of a memory with a corrected one. The old text stays as closed history
    /// and the new row points at it. Returns the new id.
    pub fn correct(
        &self,
        id: &str,
        body: &str,
        actor: &str,
        now: i64,
    ) -> Result<String, JarvisError> {
        if !actor_ok(actor) {
            return Err(invalid("actor must be owner or agent:<id>"));
        }
        let old = self.get(id)?.ok_or_else(|| invalid("no such memory"))?;
        if actor != OWNER && actor != old.scope {
            return Err(denied("an agent may correct only its own memories"));
        }
        let (writer, source) = (
            actor.to_string(),
            old.sources.first().cloned().unwrap_or_default(),
        );
        let cand = crate::Candidate {
            kind: old.kind,
            scope: old.scope.clone(),
            actor: writer,
            body: body.to_string(),
            source,
            confidence: old.confidence,
            sensitivity: old.sensitivity,
        };
        let new = self.propose(&cand, now)?.id;
        self.store.write(|tx| {
            tx.execute("UPDATE mem_items SET state = 'superseded', valid_to = ?2 WHERE id = ?1 AND state != 'superseded'", params![id, now])?;
            tx.execute("UPDATE mem_items SET supersedes = ?2, subject = ?3 WHERE id = ?1", params![new, id, old.subject])?;
            Ok(())
        })?;
        Ok(new)
    }

    /// Everything the requester may see, as JSON: text, type, scope, state, validity and sources.
    pub fn export(&self, requester: &str) -> Result<String, JarvisError> {
        if !actor_ok(requester) {
            return Err(invalid("requester must be owner or agent:<id>"));
        }
        let ids: Vec<String> = self.store.read(|c| {
            let mut out = Vec::new();
            for s in visible(c, requester)? {
                let mut st =
                    c.prepare("SELECT id FROM mem_items WHERE scope = ?1 ORDER BY valid_from, id")?;
                out.extend(
                    st.query_map([s], |r| r.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
            Ok(out)
        })?;
        let mut rows = Vec::new();
        for id in ids {
            if let Some(i) = self.get(&id)? {
                let state = match i.state {
                    crate::State::Current => "current",
                    crate::State::Alternative => "alternative",
                    crate::State::Superseded => "superseded",
                };
                rows.push(format!(
                    "{{\"id\":{},\"type\":{},\"scope\":{},\"text\":{},\"state\":{},\"confidence\":{},\"valid_from\":{},\"valid_to\":{},\"sources\":[{}]}}",
                    js(&i.id), js(i.kind.name()), js(&i.scope), js(&i.body), js(state), i.confidence, i.valid_from,
                    i.valid_to.map_or("null".to_string(), |t| t.to_string()),
                    i.sources.iter().map(|s| js(s)).collect::<Vec<_>>().join(",")
                ));
            }
        }
        Ok(format!("[{}]", rows.join(",")))
    }

    /// Delete every memory whose retention has run out, with its derived data. Returns how many.
    pub fn expire(&self, now: i64) -> Result<usize, JarvisError> {
        let ids: Vec<String> = self.store.read(|c| {
            let mut st = c.prepare("SELECT id FROM mem_items WHERE retain_until IS NOT NULL AND retain_until <= ?1 ORDER BY id")?;
            let v = st.query_map([now], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>();
            v
        })?;
        for id in &ids {
            self.forget(id, OWNER)?;
        }
        Ok(ids.len())
    }

    /// Drop both derived indexes and build them again from the stored memories. Returns how many.
    pub fn rebuild_index(&self) -> Result<usize, JarvisError> {
        self.store.write(|tx| {
            tx.execute("DELETE FROM mem_terms", [])?;
            tx.execute("DELETE FROM mem_vec", [])?;
            let rows: Vec<(String, String)> = {
                let mut st = tx.prepare("SELECT id, body FROM mem_items ORDER BY id")?;
                let v = st
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>();
                v?
            };
            for (id, body) in &rows {
                index::add(tx, id, body)?;
            }
            Ok(rows.len())
        })
    }
}

fn js(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Delete database backups older than `max_age_days` from `dir`. Only files named
/// `jarvis-backup-*.db` are considered, so nothing else in the folder is touched. A deleted
/// memory stays in older backups until they expire here; that is the documented retention limit.
pub fn expire_backups(
    dir: &std::path::Path,
    max_age_days: u64,
    now: std::time::SystemTime,
) -> Result<usize, JarvisError> {
    if max_age_days == 0 {
        return Err(invalid("backup retention must be at least one day"));
    }
    let cutoff = now - std::time::Duration::from_secs(max_age_days * 86_400);
    let rd = std::fs::read_dir(dir).map_err(|_| invalid("backup folder cannot be read"))?;
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("jarvis-backup-") && name.ends_with(".db")) {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < cutoff);
        if old && std::fs::remove_file(e.path()).is_ok() {
            n += 1;
        }
    }
    Ok(n)
}
