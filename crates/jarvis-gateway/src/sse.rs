//! Server-sent-events decoding shared by the streaming codecs.

/// One SSE event: optional `event:` name and the joined `data:` lines.
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    pub name: Option<String>,
    pub data: String,
}

pub fn parse(body: &str) -> Vec<Event> {
    let normalized = body.replace("\r\n", "\n");
    normalized
        .split("\n\n")
        .filter_map(|block| {
            let (mut name, mut data) = (None, Vec::new());
            for line in block.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    name = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("data:") {
                    data.push(v.strip_prefix(' ').unwrap_or(v).to_string());
                }
            }
            (!data.is_empty()).then(|| Event {
                name,
                data: data.join("\n"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_split_and_comments_ignored() {
        let e = parse(": keep-alive\n\nevent: a\ndata: {\"x\":1}\n\ndata: two\ndata: lines\n\r\n\ndata: [DONE]\n\n");
        assert_eq!(e.len(), 3);
        assert_eq!(
            (e[0].name.as_deref(), e[0].data.as_str()),
            (Some("a"), "{\"x\":1}")
        );
        assert_eq!(e[1].data, "two\nlines");
        assert_eq!(e[2].data, "[DONE]");
        assert!(parse("").is_empty() && parse("\n\n").is_empty());
    }
}
