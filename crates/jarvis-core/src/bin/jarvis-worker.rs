//! Stub worker process for tests and M1 demos. Speaks the line protocol; has no privileges and no
//! knowledge of the store or IPC token. Real cognition workers (Python) replace it in M2.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type ReplySlot = Arc<(Mutex<Option<String>>, Condvar)>;

fn wait_for_reply(
    slot: &ReplySlot,
    cancelled: &Mutex<HashSet<String>>,
    task_id: &str,
) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let (reply, ready) = &**slot;
    let mut reply = reply.lock().unwrap();
    while reply.is_none() {
        if cancelled.lock().unwrap().contains(task_id) {
            return None;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let (next, timeout) = ready.wait_timeout(reply, remaining).unwrap();
        reply = next;
        if timeout.timed_out() && reply.is_none() {
            return None;
        }
    }
    if cancelled.lock().unwrap().contains(task_id) {
        return None;
    }
    reply.clone()
}

fn say(line: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{line}");
    let _ = o.flush();
}

fn main() {
    let leaks = std::env::vars()
        .filter(|(k, _)| k.starts_with("JARVIS_"))
        .count();
    say(&format!("READY envleaks={leaks}"));
    let replies: Arc<Mutex<HashMap<String, ReplySlot>>> = Arc::default();
    let paused: Arc<Mutex<HashSet<String>>> = Arc::default();
    let cancelled: Arc<Mutex<HashSet<String>>> = Arc::default();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if line == "PING" {
            say("PONG");
        } else if line == "EXIT" {
            return;
        } else if let Some(id) = line.strip_prefix("PAUSE ") {
            paused.lock().unwrap().insert(id.to_string());
            say(&format!("PAUSED {id}"));
        } else if let Some(id) = line.strip_prefix("RESUME ") {
            paused.lock().unwrap().remove(id);
            say(&format!("RESUMED {id}"));
        } else if let Some(id) = line.strip_prefix("CANCEL ") {
            cancelled.lock().unwrap().insert(id.to_string());
            if let Some(slot) = replies.lock().unwrap().get(id).cloned() {
                slot.1.notify_all();
            }
        } else if let Some(rest) = line.strip_prefix("REPLY ") {
            if let Some((id, status)) = rest.split_once(' ') {
                if let Some(slot) = replies.lock().unwrap().get(id).cloned() {
                    *slot.0.lock().unwrap() = Some(status.to_string());
                    slot.1.notify_all();
                }
            }
        } else if let Some(rest) = line.strip_prefix("TASK ") {
            let mut it = rest.splitn(3, ' ');
            let id = it.next().unwrap_or("").to_string();
            let ms: u64 = it.next().and_then(|m| m.parse().ok()).unwrap_or(0);
            let opt = it.next().unwrap_or("").to_string();
            let reply_slot = Arc::new((Mutex::new(None), Condvar::new()));
            replies
                .lock()
                .unwrap()
                .insert(id.clone(), reply_slot.clone());
            if let Some(marker) = opt.strip_prefix("freeze:") {
                // Hang the whole worker once (marker file makes it one-shot), to exercise health checks.
                if std::fs::File::create_new(marker).is_ok() {
                    loop {
                        std::thread::sleep(Duration::from_secs(3600));
                    }
                }
            }
            let (replies, paused, cancelled) = (replies.clone(), paused.clone(), cancelled.clone());
            std::thread::spawn(move || {
                if let Some(p) = opt.strip_prefix("propose:") {
                    // propose:<tool>[:<argument>]
                    let (tool, arg) = p.split_once(':').unwrap_or((p, "target"));
                    say(&format!("PROPOSE {id} {tool} {arg}"));
                }
                if opt == "garbage" {
                    for i in 0..10 {
                        say(&format!("???garbage-{i}"));
                    }
                }
                // Work in 20 ms slices: report progress, hold while paused, stop when cancelled.
                let mut done = 0u64;
                let mut said = 0u64;
                while done < ms {
                    if cancelled.lock().unwrap().contains(&id) {
                        replies.lock().unwrap().remove(&id);
                        return;
                    }
                    if paused.lock().unwrap().contains(&id) {
                        std::thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    done += 20;
                    let pct = (done * 100 / ms.max(1)).min(100);
                    if opt.contains("progress") && pct / 25 > said {
                        said = pct / 25;
                        say(&format!("PROGRESS {id} {pct} step {said} of 4"));
                    }
                }
                let result = if opt.starts_with("propose:") {
                    match wait_for_reply(&reply_slot, &cancelled, &id) {
                        Some(status) => format!("proposed:{status}"),
                        None if cancelled.lock().unwrap().contains(&id) => {
                            replies.lock().unwrap().remove(&id);
                            return;
                        }
                        None => "proposed:REPLY_TIMEOUT".to_string(),
                    }
                } else {
                    "ok".to_string()
                };
                say(&format!("DONE {id} {result}"));
                if opt == "dup" {
                    say(&format!("DONE {id} {result}"));
                }
                replies.lock().unwrap().remove(&id);
            });
        }
    }
}
