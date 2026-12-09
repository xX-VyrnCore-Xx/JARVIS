//! The client of the Windows helper `jarvis-uia` (ADR-039). One helper process per request: it gets one
//! JSON line on standard input, answers one on standard output and exits, so a crash or a hang in a COM
//! call costs one request and never the core. The answer is size-capped and decoded with caps; the core
//! trusts none of it (the policy in `jarvis-uiwire` runs on it again).

use jarvis_tools::ui::{
    decode_ack, decode_elements, decode_idle, decode_windows, encode_request, Action, Element,
    Request, Ui, Window,
};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const MAX_ANSWER: u64 = 2 << 20;
const TIMEOUT: Duration = Duration::from_secs(12);

pub struct UiaHelper {
    exe: PathBuf,
    timeout: Duration,
}

impl UiaHelper {
    pub fn new(exe: PathBuf) -> Self {
        Self::with_timeout(exe, TIMEOUT)
    }

    pub fn with_timeout(exe: PathBuf, timeout: Duration) -> Self {
        Self { exe, timeout }
    }

    fn ask(&self, r: &Request) -> Result<String, String> {
        let mut cmd = Command::new(&self.exe);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd
            .spawn()
            .map_err(|_| "the screen helper did not start".to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{}", encode_request(r));
        }
        let mut out = child.stdout.take().ok_or("no output")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut s = String::new();
            let n = (&mut out).take(MAX_ANSWER + 1).read_to_string(&mut s);
            let _ = tx.send(n.map(|_| s));
        });
        let got = rx.recv_timeout(self.timeout);
        let _ = child.kill();
        let _ = child.wait();
        match got {
            Ok(Ok(s)) if (s.len() as u64) <= MAX_ANSWER => {
                Ok(s.lines().next().unwrap_or_default().to_string())
            }
            _ => Err("the screen helper did not answer".into()),
        }
    }
}

/// A frame that lives as long as this guard: dropping it stops the helper, and the bars go with it.
struct FrameGuard(std::process::Child);
impl Drop for FrameGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Ui for UiaHelper {
    fn frame(&self, window: &str) -> Option<Box<dyn Send>> {
        let mut cmd = Command::new(&self.exe);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().ok()?;
        let line = encode_request(&Request::Frame {
            window: window.to_string(),
            ms: jarvis_tools::ui::MAX_FRAME_MS,
        });
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{line}");
        }
        Some(Box::new(FrameGuard(child)))
    }

    fn windows(&self) -> Result<Vec<Window>, String> {
        decode_windows(&self.ask(&Request::Windows)?)
    }
    fn tree(&self, window: &str) -> Result<Vec<Element>, String> {
        decode_elements(&self.ask(&Request::Tree(window.to_string()))?)
    }
    fn owner_idle_ms(&self) -> Option<u64> {
        decode_idle(&self.ask(&Request::Idle).ok()?).ok()
    }

    fn act(&self, window: &str, action: &Action, expect: Option<&Element>) -> Result<(), String> {
        // The control the plan was made for travels with the action, so the helper can refuse when the
        // element now under that id is a different one. An element action without it is not sent.
        let (control, name) = match (action, expect) {
            (Action::Key { .. }, _) => (String::new(), String::new()),
            (_, Some(e)) => (e.control.clone(), e.name.clone()),
            (_, None) => return Err("the control the action was planned for is missing".into()),
        };
        let line = self.ask(&Request::Act {
            window: window.to_string(),
            action: action.clone(),
            control,
            name,
        })?;
        decode_ack(&line)
    }
}
