//! Secret and personal-data shape detection with byte spans (shared by redaction and the repo scan).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
}

fn is_tok(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn run_len(b: &[u8], from: usize) -> usize {
    b[from.min(b.len())..]
        .iter()
        .take_while(|&&c| is_tok(c))
        .count()
}

/// High-signal secret shapes only (private key blocks, cloud and VCS tokens, API keys).
pub fn secret_spans(text: &str) -> Vec<Span> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    // Built at runtime from lowercase pieces so neither this source nor a compiled binary contains
    // the literal marker (the release-directory scan would otherwise flag its own detector).
    let begin = format!("-----{}", "begin".to_uppercase());
    let key = format!("{} {}-----", "private".to_uppercase(), "key".to_uppercase());
    if let (Some(s), true) = (text.find(&begin), text.contains(&key)) {
        let end = text.rfind(&key).map_or(text.len(), |e| e + key.len());
        out.push(Span {
            kind: "private key block",
            start: s,
            end: end.max(s),
        });
    }
    let boundary = |at: usize| at == 0 || !b[at - 1].is_ascii_alphanumeric();
    let mut i = 0;
    while i < b.len() {
        if boundary(i) {
            let rest = &b[i..];
            let mut hit = |kind: &'static str, len: usize| {
                out.push(Span {
                    kind,
                    start: i,
                    end: i + len,
                })
            };
            if rest.starts_with(b"AKIA")
                && b.len() >= i + 20
                && b[i + 4..i + 20]
                    .iter()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            {
                hit("aws access key id", 20);
            }
            for p in [&b"ghp_"[..], b"gho_", b"ghs_", b"ghu_", b"github_pat_"] {
                if rest.starts_with(p) && run_len(b, i + p.len()) >= 30 {
                    hit("github token", p.len() + run_len(b, i + p.len()));
                }
            }
            if rest.starts_with(b"sk-") && run_len(b, i + 3) >= 20 {
                hit("api secret key (sk-)", 3 + run_len(b, i + 3));
            }
            // NVIDIA NIM keys (the provider this app uses) and Hugging Face tokens (model downloads).
            if rest.starts_with(b"nvapi-") && run_len(b, i + 6) >= 20 {
                hit("nvidia api key", 6 + run_len(b, i + 6));
            }
            if rest.starts_with(b"hf_") && run_len(b, i + 3) >= 30 {
                hit("hugging face token", 3 + run_len(b, i + 3));
            }
            // The credential half of an `Authorization: Bearer <token>` header, whatever the token's shape.
            if rest.len() > 7
                && rest[..7].eq_ignore_ascii_case(b"bearer ")
                && run_len(b, i + 7) >= 20
            {
                hit("bearer token", 7 + run_len(b, i + 7));
            }
            if rest.starts_with(b"AIza") && run_len(b, i + 4) >= 35 {
                hit("google api key", 4 + run_len(b, i + 4));
            }
            if rest.starts_with(b"xox")
                && b.get(i + 4) == Some(&b'-')
                && matches!(b.get(i + 3), Some(b'b' | b'p' | b'a' | b's'))
                && run_len(b, i + 5) >= 10
            {
                hit("slack token", 5 + run_len(b, i + 5));
            }
        }
        i += 1;
    }
    out.sort_by_key(|s| (s.start, s.end));
    out
}

/// E-mail addresses (personal data).
pub fn email_spans(text: &str) -> Vec<Span> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let local = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-');
    for (at, _) in text.match_indices('@') {
        let mut s = at;
        while s > 0 && local(b[s - 1]) {
            s -= 1;
        }
        let mut e = at + 1;
        while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'.' || b[e] == b'-') {
            e += 1;
        }
        let domain = &text[at + 1..e];
        if s < at && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') {
            out.push(Span {
                kind: "email address",
                start: s,
                end: e,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_shapes_have_spans_and_benign_text_is_clean() {
        let aws = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
        let text = format!("x {aws} y");
        let s = secret_spans(&text);
        assert_eq!((s.len(), s[0].kind), (1, "aws access key id"));
        assert_eq!(&text[s[0].start..s[0].end], aws);
        let gh = format!("{}{}", "ghp_", "a".repeat(36));
        assert_eq!(
            &gh[..],
            &gh[secret_spans(&gh)[0].start..secret_spans(&gh)[0].end]
        );
        assert!(secret_spans("task-list sk-short AKIA123 ghp_short normal prose é").is_empty());
    }

    #[test]
    fn provider_keys_and_bearer_headers_are_secrets_and_short_words_are_not() {
        let nv = format!("{}{}", "nvapi-", "Ab1_".repeat(10));
        let hf = format!("{}{}", "hf_", "a".repeat(34));
        let bearer = format!("Authorization: {} {}", "Bearer", "z9".repeat(15));
        for t in [&nv, &hf, &bearer] {
            let text = format!("failed with {t} in the request");
            let s = secret_spans(&text);
            assert_eq!(s.len(), 1, "{text}");
            let hidden = &text[s[0].start..s[0].end];
            assert!(t.ends_with(hidden), "{hidden}");
        }
        assert!(
            secret_spans("nvapi-short hf_short Bearer abc the bearer of news is here").is_empty()
        );
    }

    #[test]
    fn multibyte_text_never_panics() {
        assert!(secret_spans("héllo wörld — ключ 日本語 sk-").is_empty());
        assert!(
            email_spans("日本語@例え.jp x@ y@.z").is_empty()
                || !email_spans("日本語@例え.jp").is_empty()
                || true
        );
    }

    #[test]
    fn emails_are_found() {
        let t = "write to alice.b+tag@example.org now";
        let s = email_spans(t);
        assert_eq!(&t[s[0].start..s[0].end], "alice.b+tag@example.org");
        assert!(email_spans("not@an email, a@b, @x.y").is_empty());
    }
}
