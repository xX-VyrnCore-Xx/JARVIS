use crate::audio::{AudioFrame, MAX_SAMPLES};
use crate::capture::{CaptureSource, Poll};
use jarvis_contracts::{ErrorCode, JarvisError};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

const HEADER_BYTES: usize = 28;

fn capability(message: &str) -> JarvisError {
    JarvisError::new(ErrorCode::CapabilityUnavailable, message)
}

fn read_wire_frame(reader: &mut impl Read) -> Result<Option<Vec<u8>>, JarvisError> {
    let mut header = [0; HEADER_BYTES];
    match reader.read(&mut header[..1]) {
        Ok(0) => return Ok(None),
        Ok(1) => {}
        Ok(_) => unreachable!("a one-byte read cannot return more than one byte"),
        Err(e) => {
            return Err(capability(&format!(
                "the microphone stream could not be read: {e}"
            )))
        }
    }
    reader.read_exact(&mut header[1..]).map_err(|e| {
        capability(&format!(
            "the microphone sent an incomplete frame header: {e}"
        ))
    })?;
    let count = u32::from_le_bytes(header[24..28].try_into().unwrap_or([0; 4])) as usize;
    if count == 0 || count > MAX_SAMPLES {
        return Err(JarvisError::new(
            ErrorCode::InvalidArgument,
            "the microphone sent a frame outside the audio limits",
        ));
    }
    let mut bytes = Vec::with_capacity(HEADER_BYTES + count * 2);
    bytes.extend_from_slice(&header);
    bytes.resize(HEADER_BYTES + count * 2, 0);
    reader.read_exact(&mut bytes[HEADER_BYTES..]).map_err(|e| {
        capability(&format!(
            "the microphone sent an incomplete audio frame: {e}"
        ))
    })?;
    AudioFrame::decode(&bytes)?;
    Ok(Some(bytes))
}

pub struct MicrophoneSource {
    helper: PathBuf,
    child: Option<Child>,
    frames: Option<Receiver<Result<Option<Vec<u8>>, JarvisError>>>,
    reader: Option<JoinHandle<()>>,
}

impl MicrophoneSource {
    pub fn new(helper: &Path) -> Self {
        Self {
            helper: helper.to_path_buf(),
            child: None,
            frames: None,
            reader: None,
        }
    }

    fn stream_ended(&mut self) -> Poll {
        let Some(child) = self.child.as_mut() else {
            return Poll::End;
        };
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                Poll::Error(capability("the microphone helper stopped unexpectedly"))
            }
            Ok(Some(status)) => Poll::Error(capability(&format!(
                "the microphone helper exited unsuccessfully: {status}"
            ))),
            Ok(None) => Poll::Error(capability(
                "the microphone helper closed its audio stream unexpectedly",
            )),
            Err(e) => Poll::Error(capability(&format!(
                "the microphone helper status could not be checked: {e}"
            ))),
        }
    }
}

impl CaptureSource for MicrophoneSource {
    fn open(&mut self) -> Result<(), JarvisError> {
        let mut child = Command::new(&self.helper)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| capability(&format!("the microphone helper could not start: {e}")))?;
        let Some(mut out) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(capability(
                "the microphone helper did not open its audio stream",
            ));
        };
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || loop {
            match read_wire_frame(&mut out) {
                Ok(Some(frame)) => {
                    if tx.send(Ok(Some(frame))).is_err() {
                        return;
                    }
                }
                Ok(None) => {
                    let _ = tx.send(Ok(None));
                    return;
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        });
        self.child = Some(child);
        self.frames = Some(rx);
        self.reader = Some(reader);
        Ok(())
    }

    fn poll(&mut self, wait: Duration) -> Poll {
        let Some(frames) = &self.frames else {
            return Poll::End;
        };
        match frames.recv_timeout(wait) {
            Ok(Ok(Some(frame))) => Poll::Frame(frame),
            Ok(Ok(None)) => self.stream_ended(),
            Ok(Err(e)) => Poll::Error(e),
            Err(RecvTimeoutError::Timeout) => Poll::Idle,
            Err(RecvTimeoutError::Disconnected) => {
                Poll::Error(capability("the microphone stream stopped unexpectedly"))
            }
        }
    }

    fn close(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.frames = None;
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for MicrophoneSource {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::{read_wire_frame, HEADER_BYTES};
    use crate::audio::AudioFrame;
    use jarvis_contracts::ErrorCode;
    use std::io::Cursor;

    #[test]
    fn frame_reader_accepts_only_complete_validated_frames() {
        let frame = AudioFrame {
            seq: 4,
            t_ms: 20,
            rate: 16_000,
            samples: vec![-4, 0, 5],
        };
        let mut bytes = Cursor::new(frame.encode());
        assert_eq!(
            AudioFrame::decode(&read_wire_frame(&mut bytes).unwrap().unwrap()).unwrap(),
            frame
        );
        assert!(read_wire_frame(&mut bytes).unwrap().is_none());

        let mut malformed = vec![0; HEADER_BYTES];
        malformed[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            read_wire_frame(&mut Cursor::new(malformed))
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_exits_before_capture_finishes_is_reported_as_an_error() {
        use super::MicrophoneSource;
        use crate::capture::{CaptureSource, Poll};
        use std::os::unix::fs::PermissionsExt;
        use std::time::Duration;

        let dir =
            std::env::temp_dir().join(format!("jarvis-mic-test-{}", jarvis_contracts::new_uuid()));
        std::fs::create_dir(&dir).unwrap();
        let helper = dir.join("helper");
        std::fs::write(&helper, b"#!/bin/sh\nexit 2\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();

        let mut source = MicrophoneSource::new(&helper);
        source.open().unwrap();
        let result = source.poll(Duration::from_secs(2));
        source.close();
        std::fs::remove_dir_all(dir).unwrap();

        let Poll::Error(error) = result else {
            panic!("a failed microphone helper must be surfaced");
        };
        assert_eq!(error.code, ErrorCode::CapabilityUnavailable);
        assert!(error.message.contains("exited unsuccessfully"));
    }
}
