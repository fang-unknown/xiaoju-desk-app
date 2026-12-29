use std::sync::{Mutex, OnceLock};

use crate::state::AppState;

const SAMPLE_RATE: u32 = 16_000;
const SPEECH_RMS_THRESHOLD: f64 = 0.025;
const SILENCE_HANGOVER_SAMPLES: usize = 12_800; // 0.8s of silence ends utterance
const MIN_UTTERANCE_SAMPLES: usize = 6_400;     // 0.4s minimum valid speech
const MAX_UTTERANCE_SAMPLES: usize = 192_000;   // 12.0s hard cap

pub struct AudioStreamBuffer {
    in_speech: bool,
    approval_id: Option<String>,
    silence_samples: usize,
    samples: Vec<i16>,
}

impl Default for AudioStreamBuffer {
    fn default() -> Self {
        Self {
            in_speech: false,
            approval_id: None,
            silence_samples: 0,
            samples: Vec::new(),
        }
    }
}

impl AudioStreamBuffer {
    /// Push a chunk of 16kHz / 16-bit signed little-endian mono PCM bytes.
    /// Returns `Some(wav_bytes)` when VAD detects end-of-utterance (or max duration).
    fn push_pcm_le(
        &mut self,
        bytes: &[u8],
        current_id: impl FnOnce() -> Option<String>,
    ) -> Option<(Vec<u8>, Option<String>)> {
        if bytes.len() < 2 {
            return None;
        }
        let sample_count = bytes.len() / 2;
        let mut chunk = Vec::with_capacity(sample_count);
        let mut sum_sq = 0.0f64;

        for pair in bytes.chunks_exact(2) {
            let s = i16::from_le_bytes([pair[0], pair[1]]);
            chunk.push(s);
            let norm = (s as f64) / 32768.0;
            sum_sq += norm * norm;
        }

        let rms = (sum_sq / (sample_count as f64)).sqrt();
        let is_voice = rms >= SPEECH_RMS_THRESHOLD;

        if is_voice {
            if !self.in_speech {
                self.approval_id = current_id();
            }
            self.in_speech = true;
            self.silence_samples = 0;
            self.samples.extend_from_slice(&chunk);
        } else if self.in_speech {
            self.silence_samples += sample_count;
            self.samples.extend_from_slice(&chunk);
        }

        let reached_end = self.in_speech
            && (self.silence_samples >= SILENCE_HANGOVER_SAMPLES
                || self.samples.len() >= MAX_UTTERANCE_SAMPLES);

        if reached_end {
            let captured = std::mem::take(&mut self.samples);
            let captured_id = self.approval_id.take();
            self.in_speech = false;
            self.silence_samples = 0;
            if captured.len() >= MIN_UTTERANCE_SAMPLES {
                return Some((encode_wav_16k_mono(&captured), captured_id));
            }
        }
        None
    }
}

pub fn encode_wav_16k_mono(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes());  // PCM format
    out.extend_from_slice(&1u16.to_le_bytes());  // Mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // Byte rate
    out.extend_from_slice(&2u16.to_le_bytes());  // Block align
    out.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn global_audio_buf() -> &'static Mutex<AudioStreamBuffer> {
    static BUF: OnceLock<Mutex<AudioStreamBuffer>> = OnceLock::new();
    BUF.get_or_init(|| Mutex::new(AudioStreamBuffer::default()))
}

pub fn ingest_pcm_chunk(state: AppState, bytes: &[u8]) -> serde_json::Value {
    // Ignore pure digital silence (all-zero PCM, e.g. Android AudioFlinger setRecordSilenced when
    // another app holds the phone mic) so it never zeroes mic_level or suppresses the desktop mic.
    let has_signal = bytes
        .chunks_exact(2)
        .any(|pair| i16::from_le_bytes([pair[0], pair[1]]) != 0);
    if !has_signal {
        return serde_json::json!({
            "ok": true,
            "routed": "ignored_digital_silence",
            "utterance_dispatched": false
        });
    }

    // Always update live mic level from incoming remote PCM, independent of whether offline voice models are installed.
    if bytes.len() >= 2 {
        let count = bytes.len() / 2;
        let mut sum_sq = 0.0f64;
        for pair in bytes.chunks_exact(2) {
            let s = i16::from_le_bytes([pair[0], pair[1]]) as f64 / 32768.0;
            sum_sq += s * s;
        }
        let rms = (sum_sq / (count as f64)).sqrt() as f32;
        let level = (rms * 8.0).clamp(0.0, 1.0);
        state.set_mic_level(level);
    }

    // Prefer routing directly into the native Sherpa-ONNX KWS + SenseVoice engine
    // so the Android app works seamlessly as a wireless wake-word microphone.
    if crate::voice::native_engine::push_remote_pcm_le(bytes) {
        return serde_json::json!({
            "ok": true,
            "routed": "native_kws",
            "utterance_dispatched": false
        });
    }

    if state.is_external_mic_busy() {
        if let Ok(mut buf) = global_audio_buf().lock() {
            buf.in_speech = false;
            buf.silence_samples = 0;
            buf.samples.clear();
        }
        return serde_json::json!({
            "ok": true,
            "routed": "suppressed_external_mic",
            "utterance_dispatched": false
        });
    }

    let wav_opt = global_audio_buf()
        .lock()
        .ok()
        .and_then(|mut buf| buf.push_pcm_le(bytes, || state.current_approval().map(|ap| ap.id)));

    if let Some((wav, captured_id)) = wav_opt {
        let wav_len = wav.len();
        tokio::spawn(async move {
            crate::voice::asr::transcribe_and_dispatch(state, wav, captured_id).await;
        });
        serde_json::json!({ "ok": true, "routed": "fallback_vad", "utterance_dispatched": true, "wav_bytes": wav_len })
    } else {
        serde_json::json!({ "ok": true, "routed": "fallback_vad", "utterance_dispatched": false })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vad_segments_utterance_and_encodes_wav() {
        let mut buf = AudioStreamBuffer::default();
        // 0.5s speech tone (8000 samples of amplitude 6000)
        let mut speech = Vec::with_capacity(16_000);
        for _ in 0..8_000 {
            speech.extend_from_slice(&6000i16.to_le_bytes());
        }
        assert!(buf.push_pcm_le(&speech, || Some("first".into())).is_none());

        // 0.9s silence (14400 samples of 0) -> triggers utterance emit
        let silence = vec![0u8; 28_800];
        let (wav, id) = buf.push_pcm_le(&silence, || Some("second".into())).expect("expected segmented wav");
        assert_eq!(id.as_deref(), Some("first"));
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert!(wav.len() > 44 + 16_000);
    }
}
