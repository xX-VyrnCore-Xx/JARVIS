//! `jarvis-uia`: reads one request line from standard input, answers one line on standard output, exits.
//! It has no network, opens no file and takes no argument.

use jarvis_uiwire::{decode_request, encode_error};
use std::io::{Read, Write};

fn main() {
    let mut line = String::new();
    // A request is tiny: more than 4 KiB is not one.
    let _ = std::io::stdin().take(4096).read_to_string(&mut line);
    let first = line.lines().next().unwrap_or_default();
    let out = match decode_request(first) {
        Ok(r) => jarvis_winui::handle(&r),
        Err(why) => encode_error(why),
    };
    let mut so = std::io::stdout().lock();
    let _ = writeln!(so, "{out}");
    let _ = so.flush();
}
