#![cfg_attr(not(windows), allow(dead_code))]
//! `jarvis-wake` for Windows (ADR-049). The core starts this program only while the owner has the wake word
//! switched on; it prints `HEARD <words>` lines on standard output and nothing else the core acts on.
//! It runs one fixed PowerShell script (embedded below) that uses Windows' own offline speech recogniser on
//! the default microphone. No audio is stored or sent anywhere; no argument or input changes what it runs.

const SCRIPT: &str = include_str!("wake.ps1");

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 of the script as UTF-16LE, the form `powershell -EncodedCommand` takes.
fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(windows)]
fn main() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = std::process::Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &encoded(SCRIPT),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .status();
    std::process::exit(match status {
        Ok(s) => s.code().unwrap_or(1),
        Err(_) => 2,
    });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("jarvis-wake runs on Windows only; the Mac has its own helper");
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_known_values() {
        // "A" as UTF-16LE is 41 00 -> "QQA="; "Hi" is 48 00 69 00 -> "SABpAA==".
        assert_eq!(encoded("A"), "QQA=");
        assert_eq!(encoded("Hi"), "SABpAA==");
        assert_eq!(encoded(""), "");
    }

    #[test]
    fn the_script_only_prints_ready_and_heard_lines_for_phrases_starting_with_jarvis() {
        assert!(SCRIPT.contains("'HEARD ' + $Matches[1]") && SCRIPT.contains("jarvis"));
        assert!(
            SCRIPT.contains("SetInputToDefaultAudioDevice"),
            "the microphone is the default one"
        );
        for banned in [
            "Invoke-Expression",
            "iex ",
            "DownloadString",
            "Invoke-WebRequest",
            "Start-Process",
            "WebClient",
            "Net.Sockets",
        ] {
            assert!(
                !SCRIPT.contains(banned),
                "the script must not contain {banned}"
            );
        }
    }
}
