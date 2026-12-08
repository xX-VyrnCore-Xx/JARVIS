//! A small, offline text corrector for Italian and English (no model, no network, no download).
//! It only makes changes it is sure about: spacing and punctuation, sentence capitals, a short list of
//! frequent misspellings and missing accents or apostrophes, and a repeated function word. Anything that
//! looks like code, a path, a link, an address or a number is left exactly as it is. The same text in gives
//! the same text out, and a second pass changes nothing. Words that are also real words in the other
//! language or that are names (for example "faro", "sara", or a lone "i") are never rewritten.

/// One change that was made, so the owner can see what was corrected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub from: String,
    pub to: String,
}

/// Longer than this is left alone (a pasted document is not a chat turn).
const MAX_CHARS: usize = 8_000;

/// Short function words whose accidental repeat ("the the", "che che") is removed. Words that are
/// repeated on purpose ("ha ha", "no no", "very very") are not in this list.
const REPEATABLE: &[&str] = &[
    "the", "a", "an", "to", "of", "in", "is", "and", "or", "it", "for", "on", "at", "il", "lo",
    "la", "le", "di", "da", "che", "un", "una", "per", "con", "del", "della", "non",
];

/// Abbreviations whose full stop does not end a sentence.
const ABBREVIATIONS: &[&str] = &[
    "ecc.", "es.", "sig.", "sig.ra", "dott.", "prof.", "ing.", "avv.", "e.g.", "i.e.", "etc.",
    "vs.", "mr.", "mrs.", "ms.", "dr.", "n.", "pag.", "fig.",
];

/// Frequent mistakes, written lowercase. The match is on whole words and keeps a leading capital.
const FIXES: &[(&str, &str)] = &[
    // Italian: missing or wrong accents and apostrophes
    ("perche", "perché"),
    ("perchè", "perché"),
    ("perche'", "perché"),
    ("poiche", "poiché"),
    ("finche", "finché"),
    ("affinche", "affinché"),
    ("benche", "benché"),
    ("pero'", "però"),
    ("piu", "più"),
    ("piu'", "più"),
    ("cosi", "così"),
    ("cosi'", "così"),
    ("gia'", "già"),
    ("puo", "può"),
    ("puo'", "può"),
    ("pò", "po'"),
    ("e'", "è"),
    ("c'e'", "c'è"),
    ("cio'", "ciò"),
    ("qual'è", "qual è"),
    ("qual'e'", "qual è"),
    ("un'altro", "un altro"),
    ("un'amico", "un amico"),
    ("sopratutto", "soprattutto"),
    ("propio", "proprio"),
    ("pultroppo", "purtroppo"),
    ("daccordo", "d'accordo"),
    ("anchio", "anch'io"),
    // English
    ("dont", "don't"),
    ("cant", "can't"),
    ("wont", "won't"),
    ("didnt", "didn't"),
    ("doesnt", "doesn't"),
    ("isnt", "isn't"),
    ("wasnt", "wasn't"),
    ("couldnt", "couldn't"),
    ("shouldnt", "shouldn't"),
    ("wouldnt", "wouldn't"),
    ("im", "I'm"),
    ("ive", "I've"),
    ("i'm", "I'm"),
    ("i've", "I've"),
    ("i'll", "I'll"),
    ("i'd", "I'd"),
    ("teh", "the"),
    ("recieve", "receive"),
    ("definately", "definitely"),
    ("seperate", "separate"),
    ("occured", "occurred"),
    ("untill", "until"),
    ("wich", "which"),
    ("alot", "a lot"),
    ("thier", "their"),
    ("becuase", "because"),
    ("beleive", "believe"),
];

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '\'' || c == '’'
}

/// Tokens that must never be touched: links, paths, addresses, code, numbers with separators.
fn is_protected(token: &str) -> bool {
    let core = token.trim_matches(|c: char| {
        !c.is_alphanumeric() && !matches!(c, '/' | '\\' | '`' | '_' | '@' | '#' | '=')
    });
    token.contains("://")
        || token.contains('@')
        || token.contains('/')
        || token.contains('\\')
        || token.contains('`')
        || token.contains('_')
        || token.contains('#')
        || token.contains('=')
        || token.starts_with("www.")
        || token.chars().any(|c| c.is_ascii_digit())
        || core.trim_end_matches('.').contains('.')
}

fn match_case(original: &str, fixed: &str) -> String {
    let all_upper = original.chars().count() > 1 && original.chars().all(|c| !c.is_lowercase());
    if all_upper {
        return fixed.to_uppercase();
    }
    if original.chars().next().is_some_and(char::is_uppercase) {
        let mut cs = fixed.chars();
        if let Some(f) = cs.next() {
            return f.to_uppercase().collect::<String>() + cs.as_str();
        }
    }
    fixed.to_string()
}

fn fix_word(word: &str) -> Option<String> {
    let lower = word.to_lowercase().replace('’', "'");
    FIXES
        .iter()
        .find(|(from, to)| *from == lower && from != to)
        .map(|(_, to)| {
            if to.starts_with("I'") {
                (*to).to_string() // "I'm" keeps its own capital whatever the case it was typed in
            } else {
                match_case(word, to)
            }
        })
}

/// Correct `text`. Returns the corrected text and the list of changes (empty when nothing changed).
pub fn polish(text: &str) -> (String, Vec<Change>) {
    if text.chars().count() > MAX_CHARS || text.trim().is_empty() {
        return (text.to_string(), vec![]);
    }
    let mut changes = Vec::new();

    // 1. Tokens on single spaces; known mistakes fixed word by word; inline code left alone.
    let mut tokens: Vec<(String, bool)> = Vec::new(); // (token, protected)
    let mut in_code = false;
    for raw in text.split_whitespace() {
        let protect = in_code || is_protected(raw);
        let mut tok = raw.to_string();
        if !protect {
            let end = raw.trim_end_matches(|c: char| !is_word_char(c)).len();
            let start = raw.len() - raw.trim_start_matches(|c: char| !is_word_char(c)).len();
            if start < end {
                let (lead, rest) = raw.split_at(start);
                let (word, trail) = rest.split_at(end - start);
                if let Some(fixed) = fix_word(word) {
                    changes.push(Change {
                        from: word.to_string(),
                        to: fixed.clone(),
                    });
                    tok = format!("{lead}{fixed}{trail}");
                }
            }
        }
        if raw.matches('`').count() % 2 == 1 {
            in_code = !in_code;
        }
        tokens.push((tok, protect));
    }

    // 2. An accidentally repeated function word.
    let mut kept: Vec<(String, bool)> = Vec::new();
    for (t, p) in tokens {
        if let Some((prev, prev_protected)) = kept.last() {
            let (a, b) = (prev.to_lowercase(), t.to_lowercase());
            if !p && !prev_protected && a == b && REPEATABLE.contains(&a.as_str()) {
                changes.push(Change {
                    from: format!("{prev} {t}"),
                    to: prev.clone(),
                });
                continue;
            }
        }
        kept.push((t, p));
    }

    // 3. Spacing around punctuation, only between unprotected tokens.
    let mut spaced: Vec<(String, bool)> = Vec::new();
    for (t, p) in kept {
        if !p {
            let first = t.chars().next();
            // A token that starts with , ; ! ? belongs to the word before it ("ciao ,come" -> "ciao, come").
            if let (Some(f), Some((prev, false))) = (first, spaced.last_mut()) {
                if (matches!(f, ',' | ';' | '!' | '?') || t == ".")
                    && prev
                        .chars()
                        .last()
                        .is_some_and(|c| c.is_alphanumeric() || matches!(c, ')' | '"' | '\'' | '’'))
                {
                    let rest = t[f.len_utf8()..].to_string();
                    changes.push(Change {
                        from: format!(" {f}"),
                        to: f.to_string(),
                    });
                    prev.push(f);
                    if rest.is_empty() {
                        continue;
                    }
                    spaced.push((rest, false));
                    continue;
                }
            }
        }
        spaced.push((t, p));
    }
    // A comma, semicolon, ! or ? stuck to the next word gets its space ("bene,grazie" -> "bene, grazie").
    let mut out_tokens: Vec<(String, bool)> = Vec::new();
    for (t, p) in spaced {
        if p {
            out_tokens.push((t, p));
            continue;
        }
        let chars: Vec<char> = t.chars().collect();
        let mut s = String::with_capacity(t.len() + 2);
        for (i, c) in chars.iter().enumerate() {
            s.push(*c);
            if matches!(c, ',' | ';')
                && i > 0
                && chars[i - 1].is_alphabetic()
                && chars.get(i + 1).is_some_and(|n| n.is_alphabetic())
            {
                changes.push(Change {
                    from: c.to_string(),
                    to: format!("{c} "),
                });
                s.push(' ');
            }
        }
        out_tokens.push((s, false));
    }

    // 4. A capital at the start of the text and after . ! ?
    let mut start = true;
    let mut parts: Vec<String> = Vec::with_capacity(out_tokens.len());
    for (t, p) in out_tokens {
        // A token that gained an inner space may hold two words; only its first letter matters here.
        let mut word = t.clone();
        if start && !p {
            if let Some((idx, f)) = word.char_indices().find(|(_, c)| c.is_alphabetic()) {
                let leading_ok = word[..idx]
                    .chars()
                    .all(|c| matches!(c, '"' | '(' | '¿' | '¡' | '\'' | '«'));
                if f.is_lowercase() && leading_ok {
                    let up: String = f.to_uppercase().collect();
                    let fixed = format!("{}{}{}", &word[..idx], up, &word[idx + f.len_utf8()..]);
                    changes.push(Change {
                        from: t.clone(),
                        to: fixed.clone(),
                    });
                    word = fixed;
                }
            }
        }
        let bare = word.trim_end_matches(['"', ')', '»']);
        let ends = !p
            && bare.ends_with(['.', '!', '?'])
            && !ABBREVIATIONS.contains(&bare.to_lowercase().as_str())
            && !(bare.len() == 2
                && bare.ends_with('.')
                && bare.chars().next().is_some_and(char::is_alphabetic));
        if word.chars().any(char::is_alphanumeric) {
            start = false;
        }
        if ends {
            start = true;
        }
        parts.push(word);
    }
    let out = parts.join(" ");
    if out == text.trim() {
        return (text.to_string(), vec![]);
    }
    (out, changes)
}

#[cfg(test)]
mod tests {
    use super::polish;

    fn fixed(s: &str) -> String {
        polish(s).0
    }

    #[test]
    fn italian_accents_and_apostrophes_are_restored() {
        assert_eq!(
            fixed("perche non e' arrivato, pero' gia' lo sapevo"),
            "Perché non è arrivato, però già lo sapevo"
        );
        assert_eq!(fixed("e' piu bello cosi"), "È più bello così");
        assert_eq!(
            fixed("qual'è il problema? un'altro giorno"),
            "Qual è il problema? Un altro giorno"
        );
    }

    #[test]
    fn sentences_start_with_a_capital_and_spacing_is_tidied() {
        assert_eq!(
            fixed("ciao ,come stai ?  bene grazie . e tu"),
            "Ciao, come stai? Bene grazie. E tu"
        );
        assert_eq!(fixed("bene,grazie"), "Bene, grazie");
    }

    #[test]
    fn english_contractions_are_fixed() {
        assert_eq!(fixed("i dont think im late"), "I don't think I'm late");
        assert_eq!(
            fixed("they cant recieve it. thier loss"),
            "They can't receive it. Their loss"
        );
    }

    #[test]
    fn a_repeated_function_word_is_removed_but_laughter_and_yes_are_kept() {
        assert_eq!(fixed("the the report is ready"), "The report is ready");
        assert_eq!(fixed("che che bello"), "Che bello");
        assert_eq!(fixed("ha ha ha"), "Ha ha ha");
        assert_eq!(fixed("no no grazie"), "No no grazie");
    }

    #[test]
    fn ambiguous_words_and_abbreviations_are_left_alone() {
        assert_eq!(fixed("il faro di sara è bello"), "Il faro di sara è bello");
        assert_eq!(
            fixed("i miei amici ecc. sono qui"),
            "I miei amici ecc. sono qui"
        );
        assert_eq!(fixed("Ciao mondo"), "Ciao mondo");
    }

    #[test]
    fn links_paths_code_numbers_and_addresses_are_never_touched() {
        for tok in [
            "https://example.com/a_b?x=1",
            "/usr/local/bin/tool",
            "mario.rossi@example.com",
            "`cargo build ,perche`",
            "3,50",
            "10:30",
            "12.05.2026",
            "C:\\Users\\me",
        ] {
            let input = format!("guarda {tok} ,perche no");
            let (out, _) = polish(&input);
            assert!(out.contains(tok), "{tok:?} survived in {out:?}");
            assert!(out.ends_with("perché no"), "{out:?}");
        }
    }

    #[test]
    fn a_second_pass_changes_nothing_and_clean_text_is_returned_as_given() {
        for s in [
            "perche non e' vero ,pero' gia lo so",
            "i dont know , the the answer",
            "Tutto a posto. Grazie!",
            "bene,grazie  mille . ok",
        ] {
            let once = fixed(s);
            assert_eq!(fixed(&once), once, "idempotent for {s:?}");
        }
        let (out, changes) = polish("Tutto a posto. Grazie!");
        assert_eq!(out, "Tutto a posto. Grazie!");
        assert!(changes.is_empty());
    }

    #[test]
    fn changes_are_reported_and_very_long_text_is_left_alone() {
        let (_, changes) = polish("perche no");
        assert!(changes
            .iter()
            .any(|c| c.from == "perche" && c.to == "perché"));
        let long = "perche ".repeat(2_000);
        assert_eq!(polish(&long).0, long);
    }
}
