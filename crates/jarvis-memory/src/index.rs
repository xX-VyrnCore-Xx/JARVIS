//! The derived indexes behind retrieval: a term index and a small hashed character-trigram
//! vector. The vector is deterministic and local (no model, no download); it catches spelling
//! variants and near words, not meaning. A real embedding model (owner decision D1) can replace
//! it behind the same two functions without changing callers.

use std::collections::BTreeSet;

pub const DIMS: usize = 64;

/// Lowercase words of at least two characters, each at most 40, without repeats.
pub fn terms(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .map(|w| w.chars().take(40).collect())
        .collect()
}

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for x in b {
        h ^= u64::from(*x);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Unit-length trigram counts over each word padded with a space on both sides.
pub fn vector(text: &str) -> [f32; DIMS] {
    let mut v = [0f32; DIMS];
    for w in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let padded: Vec<char> = format!(" {w} ").chars().collect();
        for g in padded.windows(3) {
            let s: String = g.iter().collect();
            v[(fnv(s.as_bytes()) % DIMS as u64) as usize] += 1.0;
        }
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        for x in &mut v {
            *x /= n;
        }
    }
    v
}

pub fn cosine(a: &[f32; DIMS], b: &[f32; DIMS]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum()
}

pub fn to_blob(v: &[f32; DIMS]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn from_blob(b: &[u8]) -> Option<[f32; DIMS]> {
    if b.len() != DIMS * 4 {
        return None;
    }
    let mut v = [0f32; DIMS];
    for (x, c) in v.iter_mut().zip(b.as_chunks::<4>().0) {
        *x = f32::from_le_bytes(*c);
    }
    Some(v)
}

/// Write both index entries for one item.
pub fn add(tx: &rusqlite::Transaction<'_>, id: &str, body: &str) -> rusqlite::Result<()> {
    for t in terms(body) {
        tx.execute(
            "INSERT OR IGNORE INTO mem_terms(term, item_id) VALUES (?1, ?2)",
            rusqlite::params![t, id],
        )?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO mem_vec(item_id, vec) VALUES (?1, ?2)",
        rusqlite::params![id, to_blob(&vector(body))],
    )?;
    Ok(())
}
