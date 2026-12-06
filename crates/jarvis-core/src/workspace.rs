//! The workspace (REQ-UX-002): projects with conversations, messages, artifacts and tasks, kept in the
//! database so a project resumes after a restart. Message and artifact content is stored as objects
//! (encrypted at rest when a cipher is installed) and is never interpreted here: the core stores and
//! returns bytes and a declared format, and what to do with them safely is the viewer's job.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};

/// A message as read from the database: id, role, format, content object, time.
type MsgRow = (String, String, String, String, i64);
/// A conversation with its messages.
type ConvRow = (String, String, Vec<MsgRow>);

pub const MAX_NAME: usize = 120;
pub const MAX_MESSAGE: usize = 64 * 1024;
pub const MAX_ARTIFACT: usize = 1 << 20;
const ROLES: &[&str] = &["user", "assistant", "system"];
const FORMATS: &[&str] = &["text", "markdown", "code", "html", "table", "chart"];
/// What an artifact may claim to be. Scriptable types (SVG, JavaScript) are not on the list.
const MEDIA: &[&str] = &[
    "text/plain",
    "text/markdown",
    "text/csv",
    "text/html",
    "application/json",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
];

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn clean_name(s: &str) -> Result<(), JarvisError> {
    if s.trim().is_empty() || s.len() > MAX_NAME || s.chars().any(char::is_control) {
        return Err(bad("a name is 1-120 characters without control characters"));
    }
    Ok(())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(b: &[u8]) -> String {
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                o.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                o.push('=');
            }
        }
    }
    o
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for ch in s.bytes() {
        let v = B64.iter().position(|&c| c == ch)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Magic numbers of the image types an artifact may declare: the declared type must match the bytes.
fn sniff_ok(media: &str, b: &[u8]) -> bool {
    match media {
        "image/png" => b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
        "image/jpeg" => b.starts_with(&[0xff, 0xd8, 0xff]),
        "image/gif" => b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a"),
        "image/webp" => b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP",
        _ => std::str::from_utf8(b).is_ok(), // text types must be valid UTF-8
    }
}

impl Core {
    fn now() -> i64 {
        jarvis_contracts::now_unix_ms()
    }

    pub fn create_project(&self, name: &str) -> Result<String, JarvisError> {
        clean_name(name)?;
        if self.is_restricted(name) {
            return Err(bad("the name appears to contain secret material"));
        }
        let id = jarvis_contracts::new_uuid();
        let now = Self::now();
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO projects(id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                (&id, name, now),
            )
        })?;
        Ok(id)
    }

    pub fn list_projects(&self) -> Result<Value, JarvisError> {
        let rows: Vec<Value> = self.store.read(|c| {
            c.prepare("SELECT p.id, p.name, p.updated_at, (SELECT COUNT(*) FROM project_tasks t WHERE t.project_id=p.id), (SELECT COUNT(*) FROM artifacts a WHERE a.project_id=p.id), (SELECT COUNT(*) FROM project_tasks t JOIN tasks k ON k.id=t.task_id WHERE t.project_id=p.id AND k.state='DONE') FROM projects p ORDER BY p.updated_at DESC, p.rowid DESC")?
                .query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "updated_at": r.get::<_, i64>(2)?, "tasks": r.get::<_, i64>(3)?, "artifacts": r.get::<_, i64>(4)?, "tasks_done": r.get::<_, i64>(5)?})))?
                .collect()
        })?;
        Ok(Value::Array(rows))
    }

    fn project_exists(&self, id: &str) -> Result<(), JarvisError> {
        let n: i64 = self.store.read(|c| {
            c.query_row("SELECT COUNT(*) FROM projects WHERE id=?1", [id], |r| {
                r.get(0)
            })
        })?;
        if n == 0 {
            return Err(bad("unknown project"));
        }
        Ok(())
    }

    /// Append a message; a conversation is created when none is named.
    pub fn add_message(
        &self,
        project: &str,
        conversation: Option<&str>,
        role: &str,
        format: &str,
        body: &str,
    ) -> Result<Value, JarvisError> {
        self.project_exists(project)?;
        if !ROLES.contains(&role) || !FORMATS.contains(&format) {
            return Err(bad("unknown role or format"));
        }
        if body.is_empty() || body.len() > MAX_MESSAGE {
            return Err(bad("a message is 1 byte to 64 KiB"));
        }
        if self.is_restricted(body) {
            return Err(bad(
                "the message appears to contain secret material; keep secrets in the keychain",
            ));
        }
        let object = self.store.put_object(body.as_bytes())?;
        let (msg, conv) = (
            jarvis_contracts::new_uuid(),
            conversation.map(str::to_string),
        );
        let now = Self::now();
        let conv_id = self.store.write(|tx| {
            let conv_id = match conv {
                Some(c) => {
                    let ok: i64 = tx.query_row("SELECT COUNT(*) FROM conversations WHERE id=?1 AND project_id=?2", (&c, project), |r| r.get(0))?;
                    if ok == 0 {
                        return Ok(None);
                    }
                    c
                }
                None => {
                    let n: i64 = tx.query_row("SELECT COUNT(*) FROM conversations WHERE project_id=?1", [project], |r| r.get(0))?;
                    let id = jarvis_contracts::new_uuid();
                    tx.execute("INSERT INTO conversations(id, project_id, title, created_at) VALUES (?1, ?2, ?3, ?4)", (&id, project, format!("Conversation {}", n + 1), now))?;
                    id
                }
            };
            tx.execute("INSERT INTO messages(id, conversation_id, role, format, object_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", (&msg, &conv_id, role, format, &object, now))?;
            tx.execute("UPDATE projects SET updated_at=?2 WHERE id=?1", (project, now))?;
            Ok(Some(conv_id))
        })?;
        let Some(conv_id) = conv_id else {
            let _ = self.store.delete_object(&object);
            return Err(bad("unknown conversation for this project"));
        };
        Ok(json!({"conversation": conv_id, "message": msg}))
    }

    pub fn add_artifact(
        &self,
        project: &str,
        name: &str,
        media_type: &str,
        bytes: &[u8],
    ) -> Result<String, JarvisError> {
        self.project_exists(project)?;
        clean_name(name)?;
        if !MEDIA.contains(&media_type) {
            return Err(bad("this media type is not accepted"));
        }
        if bytes.is_empty() || bytes.len() > MAX_ARTIFACT || !sniff_ok(media_type, bytes) {
            return Err(bad(
                "the content is empty, over 1 MiB or does not match its declared type",
            ));
        }
        let textual = media_type.starts_with("text/") || media_type == "application/json";
        if textual && self.is_restricted(&String::from_utf8_lossy(bytes)) {
            return Err(bad("the content appears to contain secret material"));
        }
        let object = self.store.put_object(bytes)?;
        let (id, now) = (jarvis_contracts::new_uuid(), Self::now());
        self.store.write(|tx| {
            tx.execute("INSERT INTO artifacts(id, project_id, name, media_type, object_id, size, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", (&id, project, name, media_type, &object, bytes.len() as i64, now))?;
            tx.execute("UPDATE projects SET updated_at=?2 WHERE id=?1", (project, now))
        })?;
        Ok(id)
    }

    /// An artifact's content for display: text types as text, images as base64.
    pub fn artifact_content(&self, id: &str) -> Result<Value, JarvisError> {
        let row: Option<(String, String, String)> = self.store.read(|c| {
            c.query_row(
                "SELECT name, media_type, object_id FROM artifacts WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map(Some)
            .or_else(|e| match e {
                jarvis_store::rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
        })?;
        let (name, media, object) = row.ok_or_else(|| bad("unknown artifact"))?;
        let bytes = self
            .store
            .get_object(&object)?
            .ok_or_else(|| bad("the artifact's content is missing"))?;
        Ok(if media.starts_with("image/") {
            json!({"name": name, "media_type": media, "b64": b64_encode(&bytes)})
        } else {
            json!({"name": name, "media_type": media, "text": String::from_utf8_lossy(&bytes)})
        })
    }

    pub fn link_task(&self, project: &str, task: &str, title: &str) -> Result<(), JarvisError> {
        self.project_exists(project)?;
        clean_name(title)?;
        let n = self.store.write(|tx| {
            let known: i64 = tx.query_row("SELECT COUNT(*) FROM tasks WHERE id=?1", [task], |r| r.get(0))?;
            if known == 0 {
                return Ok(0);
            }
            tx.execute("INSERT OR REPLACE INTO project_tasks(task_id, project_id, title, created_at) VALUES (?1, ?2, ?3, ?4)", (task, project, title, Self::now()))?;
            tx.execute("UPDATE projects SET updated_at=?2 WHERE id=?1", (project, Self::now()))?;
            Ok(1)
        })?;
        if n == 0 {
            return Err(bad("unknown task"));
        }
        Ok(())
    }

    /// Everything needed to show a project again: conversations with their messages, artifacts (without
    /// content) and the project's tasks with their progress, in one consistent read.
    pub fn project_view(&self, id: &str) -> Result<Value, JarvisError> {
        self.project_exists(id)?;
        let (name, convs, artifacts, tasks): (String, Vec<ConvRow>, Vec<Value>, Vec<Value>) = self.store.read(|c| {
            let tx = c.unchecked_transaction()?;
            let name: String = tx.query_row("SELECT name FROM projects WHERE id=?1", [id], |r| r.get(0))?;
            let conv_rows: Vec<(String, String)> = tx.prepare("SELECT id, title FROM conversations WHERE project_id=?1 ORDER BY created_at, rowid")?.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            let mut convs: Vec<ConvRow> = vec![];
            for (cid, title) in conv_rows {
                let msgs = tx.prepare("SELECT id, role, format, object_id, created_at FROM (SELECT id, role, format, object_id, created_at, rowid FROM messages WHERE conversation_id=?1 ORDER BY rowid DESC LIMIT 200) ORDER BY rowid")?.query_map([&cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
                convs.push((cid, title, msgs));
            }
            let artifacts: Vec<Value> = tx.prepare("SELECT id, name, media_type, size, created_at FROM artifacts WHERE project_id=?1 ORDER BY created_at, rowid")?.query_map([id], |r| Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "media_type": r.get::<_, String>(2)?, "size": r.get::<_, i64>(3)?, "at": r.get::<_, i64>(4)?})))?.collect::<Result<_, _>>()?;
            let task_rows: Vec<(String, String, String)> = tx.prepare("SELECT p.task_id, p.title, t.state FROM project_tasks p JOIN tasks t ON t.id=p.task_id WHERE p.project_id=?1 ORDER BY p.created_at, p.rowid")?.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
            let mut tasks = vec![];
            for (tid, title, state) in task_rows {
                let prog: Vec<Value> = tx.prepare("SELECT percent, note, created_at FROM (SELECT id, percent, note, created_at FROM task_progress WHERE task_id=?1 ORDER BY id DESC LIMIT 20) ORDER BY id")?.query_map([&tid], |r| Ok(json!({"percent": r.get::<_, i64>(0)?, "note": r.get::<_, String>(1)?, "at": r.get::<_, i64>(2)?})))?.collect::<Result<_, _>>()?;
                let percent = prog.last().and_then(|p| p["percent"].as_i64()).unwrap_or(0);
                tasks.push(json!({"task_id": tid, "title": title, "state": state, "percent": if state == "DONE" { 100 } else { percent }, "progress": prog}));
            }
            Ok((name, convs, artifacts, tasks))
        })?;
        let mut conversations = vec![];
        for (cid, title, msgs) in convs {
            let mut out = vec![];
            for (mid, role, format, object, at) in msgs {
                let body = match self.store.get_object(&object) {
                    Ok(Some(b)) => String::from_utf8_lossy(&b).into_owned(),
                    _ => "[this message cannot be read]".to_string(),
                };
                out.push(
                    json!({"id": mid, "role": role, "format": format, "body": body, "at": at}),
                );
            }
            conversations.push(json!({"id": cid, "title": title, "messages": out}));
        }
        Ok(
            json!({"id": id, "name": name, "conversations": conversations, "artifacts": artifacts, "tasks": tasks}),
        )
    }
}
