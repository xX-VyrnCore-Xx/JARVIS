//! Stand-in UI process: connects to the core over IPC, submits one task, then idles until killed.

use std::io::Write;

fn main() {
    let dir = std::env::args().nth(1).expect("ipc dir");
    let ms = std::env::args().nth(2).unwrap_or_else(|| "500".into());
    let key = std::env::args().nth(3).unwrap_or_else(|| "ui-1".into());
    let mut c = jarvis_ipc::Client::connect(std::path::Path::new(&dir), "owner").expect("connect");
    let mut req = jarvis_ipc::request("ui-req", "owner", "task.submit", &key, 10_000);
    req.payload = ms.into_bytes();
    let resp = c.call(&req).expect("call");
    println!(
        "SUBMITTED {} {}",
        resp.status,
        String::from_utf8_lossy(&resp.payload)
    );
    let _ = std::io::stdout().flush();
    std::thread::sleep(std::time::Duration::from_secs(120));
}
