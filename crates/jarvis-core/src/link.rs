//! Opening a link from an answer in the system browser. Only the owner's confirmed click gets here
//! (the window asks first); the core still checks the address so that nothing but a plain web address
//! can ever be handed to the operating system: `http` or `https`, a readable host, no user name or
//! password in the address (the `https://bank.example@evil.example` trick), no spaces or control
//! characters, and no non-ASCII host (look-alike letters). It is never opened inside JARVIS's window.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};

const MAX_LINK: usize = 2048;

fn refuse(why: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, why)
}

/// The address and its host when `url` is a plain web address, else why not.
pub fn checked_link(url: &str) -> Result<(String, String), JarvisError> {
    if url.len() > MAX_LINK {
        return Err(refuse("the link is too long"));
    }
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || !c.is_ascii())
    {
        return Err(refuse(
            "the link has spaces, control or non-ASCII characters",
        ));
    }
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or_else(|| refuse("only http and https links can be opened"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err(refuse("a link with a user name in it is not opened"));
    }
    let host = authority.split(':').next().unwrap_or("");
    let ok_host = !host.is_empty()
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !ok_host {
        return Err(refuse("the link has no readable host"));
    }
    if let Some(port) = authority.split_once(':').map(|(_, p)| p) {
        if port.is_empty() || port.len() > 5 || !port.chars().all(|c| c.is_ascii_digit()) {
            return Err(refuse("the link has an unreadable port"));
        }
    }
    Ok((url.to_string(), host.to_string()))
}

impl Core {
    /// Hands a checked web address to the default browser. Where the platform has no opener the call
    /// fails and says so; nothing else is ever executed.
    pub fn link_open(&self, url: &str) -> Result<Value, JarvisError> {
        let (url, host) = checked_link(url)?;
        let spawned = open_in_browser(&url);
        spawned.map_err(|_| {
            JarvisError::new(ErrorCode::CapabilityUnavailable, "cannot open the browser")
        })?;
        Ok(json!({"host": host}))
    }
}

#[cfg(target_os = "macos")]
fn open_in_browser(url: &str) -> std::io::Result<()> {
    std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map(|_| ())
}

#[cfg(windows)]
fn open_in_browser(url: &str) -> std::io::Result<()> {
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .status()
        .map(|_| ())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn open_in_browser(_url: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("no opener on this platform"))
}

#[cfg(test)]
mod tests {
    use super::checked_link;

    #[test]
    fn only_plain_web_addresses_pass() {
        for ok in [
            "https://example.com",
            "http://example.com/a/b?x=1#top",
            "HTTPS://Docs.Example.com:8443/path",
        ] {
            assert!(checked_link(ok).is_ok(), "{ok}");
        }
        assert_eq!(
            checked_link("https://Example.com:8443/x").unwrap().1,
            "example.com"
        );
    }

    #[test]
    fn everything_else_is_refused() {
        let long = format!("https://example.com/{}", "a".repeat(3000));
        for bad in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "mailto:a@b.c",
            "ftp://example.com",
            "data:text/html,hi",
            "//example.com",
            "https://",
            "https:///path",
            "https://bank.example@evil.example/",
            "https://exa mple.com",
            "https://example.com/\nx",
            "https://exämple.com",
            "https://-example.com",
            "https://example.com:/",
            "https://example.com:99999x/",
            "https://exa_mple.com",
            &long,
        ] {
            assert!(checked_link(bad).is_err(), "{bad:?} must be refused");
        }
    }
}
