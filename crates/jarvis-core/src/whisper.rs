use crate::audio::AudioFrame;
use crate::voice::Recognizer;
use jarvis_contracts::{ErrorCode, JarvisError};
use std::path::Path;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

const SAMPLE_RATE: u32 = 16_000;
const MAX_SAMPLES: usize = SAMPLE_RATE as usize * 30;

#[derive(Default)]
struct PcmBuffer {
    samples: Vec<f32>,
}

impl PcmBuffer {
    fn append(&mut self, frame: &AudioFrame) -> Result<(), JarvisError> {
        if frame.rate != SAMPLE_RATE {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "Whisper.cpp audio must be mono 16 kHz PCM",
            ));
        }
        if self.samples.len().saturating_add(frame.samples.len()) > MAX_SAMPLES {
            return Err(JarvisError::new(
                ErrorCode::ResourceExhausted,
                "a Whisper.cpp utterance cannot exceed 30 seconds",
            ));
        }
        self.samples.extend(
            frame
                .samples
                .iter()
                .map(|sample| f32::from(*sample) / 32_768.0),
        );
        Ok(())
    }

    /// Overwrite the audio with zeros, then drop it, so the next utterance starts from nothing.
    fn clear(&mut self) {
        self.samples.fill(0.0);
        self.samples.clear();
    }
}

pub struct WhisperRecognizer {
    _context: WhisperContext,
    state: whisper_rs::WhisperState,
    pcm: PcmBuffer,
}

impl WhisperRecognizer {
    pub fn new(model: &Path) -> Result<Self, JarvisError> {
        let context = WhisperContext::new_with_params(model, WhisperContextParameters::default())
            .map_err(|e| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                format!("Whisper.cpp could not load its local model: {e}"),
            )
        })?;
        let state = context.create_state().map_err(|e| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                format!("Whisper.cpp could not initialize: {e}"),
            )
        })?;
        Ok(Self {
            _context: context,
            state,
            pcm: PcmBuffer::default(),
        })
    }
}

impl Recognizer for WhisperRecognizer {
    fn accept(&mut self, frame: &AudioFrame) -> Result<Option<String>, JarvisError> {
        self.pcm.append(frame)?;
        Ok(None)
    }

    fn finish(&mut self) -> Result<String, JarvisError> {
        let text = self.transcribe();
        self.pcm.clear(); // also after an error: raw audio never stays in memory
        text
    }
}

impl WhisperRecognizer {
    fn transcribe(&mut self) -> Result<String, JarvisError> {
        if self.pcm.samples.is_empty() {
            return Ok(String::new());
        }
        // Beam search reads more accurately than greedy decoding at a small cost in time; the language is
        // still detected from the audio, and a fixed prompt (no user text) spells the name "Jarvis" and
        // the punctuation style the app expects.
        let mut params = FullParams::new(SamplingStrategy::BeamSearch {
            beam_size: 5,
            patience: -1.0,
        });
        params.set_language(None);
        params.set_initial_prompt("Ciao Jarvis, come stai? Hello Jarvis, how are you?");
        params.set_suppress_blank(true);
        params.set_n_threads(4);
        params.set_no_context(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        self.state.full(params, &self.pcm.samples).map_err(|e| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                format!("Whisper.cpp could not transcribe this utterance: {e}"),
            )
        })?;
        let mut text = String::new();
        for i in 0..self.state.full_n_segments() {
            let segment = self.state.get_segment(i).ok_or_else(|| {
                JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    "Whisper.cpp returned an invalid segment",
                )
            })?;
            text.push_str(segment.to_str().map_err(|e| {
                JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    format!("Whisper.cpp returned invalid text: {e}"),
                )
            })?);
        }
        Ok(text)
    }
}

impl Drop for WhisperRecognizer {
    fn drop(&mut self) {
        self.pcm.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioFrame, PcmBuffer, WhisperRecognizer, MAX_SAMPLES, SAMPLE_RATE};
    use jarvis_contracts::ErrorCode;
    use std::path::Path;

    #[test]
    fn an_unavailable_model_returns_a_clear_local_capability_error() {
        let err = WhisperRecognizer::new(Path::new("/no/such/whisper-model"))
            .err()
            .unwrap();
        assert_eq!(err.code, ErrorCode::CapabilityUnavailable);
        assert!(err.message.contains("local model"));
    }

    #[test]
    fn utterances_are_limited_to_thirty_seconds_and_normalized_from_int16() {
        let frame = AudioFrame {
            seq: 0,
            t_ms: 0,
            rate: SAMPLE_RATE,
            samples: vec![i16::MIN, 0, i16::MAX],
        };
        let mut input = PcmBuffer::default();
        input.append(&frame).unwrap();
        assert_eq!(input.samples, [-1.0, 0.0, 32_767.0 / 32_768.0]);

        input.samples.resize(MAX_SAMPLES, 0.0);
        assert_eq!(
            input.append(&frame).unwrap_err().code,
            ErrorCode::ResourceExhausted
        );
    }

    #[test]
    fn clearing_the_buffer_forgets_the_audio_and_lets_a_new_utterance_start_empty() {
        let frame = AudioFrame {
            seq: 0,
            t_ms: 0,
            rate: SAMPLE_RATE,
            samples: vec![1000; 160],
        };
        let mut b = PcmBuffer::default();
        b.append(&frame).unwrap();
        b.clear();
        assert!(b.samples.is_empty(), "a cleared buffer holds no samples");
        // A buffer used for many utterances never reaches the 30-second limit by accumulation.
        for _ in 0..10_000 {
            b.append(&frame).unwrap();
            b.clear();
        }
    }

    #[test]
    fn non_sixteen_kilohertz_frames_are_rejected() {
        let frame = AudioFrame {
            seq: 0,
            t_ms: 0,
            rate: 48_000,
            samples: vec![1; 480],
        };
        assert_eq!(
            PcmBuffer::default().append(&frame).unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
}
