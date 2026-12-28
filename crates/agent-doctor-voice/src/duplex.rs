//! Full-duplex audio stream: always-on microphone capture + streaming playback
//! with hardware echo cancellation when available.
//!
//! Capture emits 16 kHz mono s16le frames packed to a fixed frame duration
//! (default 20 ms = 640 bytes), matching real-time voice APIs (Doubao
//! Seed-Realtime, Qwen Omni Realtime, Gemini Live Duplex, GPT-Live).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use crate::types::{SpeechError, SpeechErrorCode};

/// Default capture format: 16 kHz mono 16-bit signed little-endian PCM.
pub const DUPLEX_INPUT_SAMPLE_RATE: u32 = 16_000;
/// 20 ms at 16 kHz mono s16le = 320 samples = 640 bytes.
pub const DUPLEX_FRAME_MS: u64 = 20;
pub const DUPLEX_FRAME_BYTES: usize = 640;

/// One microphone frame emitted by [`DuplexAudio`].
#[derive(Debug, Clone)]
pub struct DuplexFrame {
    /// 16 kHz mono s16le PCM bytes (typically [`DUPLEX_FRAME_BYTES`]).
    pub pcm16_16k: Vec<u8>,
    /// Root-mean-square loudness in `0.0..=1.0` after hardware AEC (if active).
    pub rms: f32,
    /// Frame duration in milliseconds.
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct DuplexConfig {
    /// Request OS voice processing (AEC + noise suppression).
    pub aec_enabled: bool,
    /// Target frame size in bytes (default 640 = 20 ms @ 16 kHz mono s16le).
    pub frame_bytes: usize,
}

impl Default for DuplexConfig {
    fn default() -> Self {
        Self {
            aec_enabled: true,
            frame_bytes: DUPLEX_FRAME_BYTES,
        }
    }
}

/// Commands sent from the session loop to the duplex playback engine.
#[derive(Debug)]
pub enum DuplexPlaybackCmd {
    /// Enqueue mono s16le PCM at `sample_rate` Hz (e.g. 24000 or 16000).
    PlayPcm { pcm16: Vec<u8>, sample_rate: u32 },
    /// Immediately stop and discard queued audio (used on barge-in).
    Flush,
    /// Tear down the audio engine and exit the thread.
    Stop,
}

/// Handle to a running full-duplex audio session.
pub struct DuplexAudio {
    aec_active: Arc<AtomicBool>,
    pub rx: Receiver<DuplexFrame>,
    tx: mpsc::Sender<DuplexPlaybackCmd>,
}

impl DuplexAudio {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn new(
        aec_active: Arc<AtomicBool>,
        rx: Receiver<DuplexFrame>,
        tx: mpsc::Sender<DuplexPlaybackCmd>,
    ) -> Self {
        Self { aec_active, rx, tx }
    }

    /// Can change during a session, because another headset may not support it.
    pub fn aec_active(&self) -> bool {
        self.aec_active.load(Ordering::Relaxed)
    }

    /// Queue mono s16le audio for immediate playback through the AEC-coupled output.
    pub fn play_pcm16(&self, pcm16: Vec<u8>, sample_rate: u32) -> Result<(), SpeechError> {
        if pcm16.is_empty() {
            return Ok(());
        }
        self.tx
            .send(DuplexPlaybackCmd::PlayPcm { pcm16, sample_rate })
            .map_err(|_| SpeechError::new(SpeechErrorCode::Failed, "duplex audio closed"))
    }

    /// Stop playback immediately and drop any buffered audio (barge-in).
    pub fn flush_playback(&self) {
        let _ = self.tx.send(DuplexPlaybackCmd::Flush);
    }

    /// Stop capture and playback and release the microphone.
    pub fn stop(&self) {
        let _ = self.tx.send(DuplexPlaybackCmd::Stop);
    }
}

impl Drop for DuplexAudio {
    fn drop(&mut self) {
        let _ = self.tx.send(DuplexPlaybackCmd::Stop);
    }
}

/// Packs arbitrary-sized PCM chunks into fixed-size 20 ms frames and computes RMS.
#[derive(Debug, Default)]
pub struct FramePacer {
    buf: Vec<u8>,
    frame_bytes: usize,
}

impl FramePacer {
    pub fn new(frame_bytes: usize) -> Self {
        let aligned = (frame_bytes.max(2) / 2) * 2;
        Self {
            buf: Vec::with_capacity(aligned * 2),
            frame_bytes: aligned,
        }
    }

    /// Push s16le PCM bytes and collect every complete frame ready to send.
    pub fn push(&mut self, pcm16: &[u8]) -> Vec<DuplexFrame> {
        self.buf.extend_from_slice(pcm16);
        let mut out = Vec::new();
        while self.buf.len() >= self.frame_bytes {
            let chunk: Vec<u8> = self.buf.drain(..self.frame_bytes).collect();
            let rms = pcm16_rms(&chunk);
            let samples = (chunk.len() / 2) as u64;
            let duration_ms = ((samples * 1000) / DUPLEX_INPUT_SAMPLE_RATE as u64).max(1);
            out.push(DuplexFrame {
                pcm16_16k: chunk,
                rms,
                duration_ms,
            });
        }
        out
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

/// Compute normalized RMS (`0.0..=1.0`) for little-endian signed 16-bit PCM.
pub fn pcm16_rms(pcm16: &[u8]) -> f32 {
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for pair in pcm16.chunks_exact(2) {
        let sample = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
        sum += sample * sample;
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f32).sqrt()
    }
}

/// Generate a gentle sine-wave tone (mono s16le) for local AEC verification.
pub fn synth_test_tone_pcm16(freq_hz: f32, duration_ms: u64, sample_rate: u32) -> Vec<u8> {
    let total_samples = ((sample_rate as u64) * duration_ms / 1000) as usize;
    let mut out = Vec::with_capacity(total_samples * 2);
    let fade = (sample_rate as usize / 25).max(1); // 40 ms fade in/out
    for i in 0..total_samples {
        let t = i as f32 / sample_rate as f32;
        let env = if i < fade {
            i as f32 / fade as f32
        } else if i + fade > total_samples {
            (total_samples - i) as f32 / fade as f32
        } else {
            1.0
        };
        let s = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * 0.22 * env;
        let q = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

/// Start a full-duplex audio session on the active platform.
pub fn start_duplex_audio(config: DuplexConfig) -> Result<DuplexAudio, SpeechError> {
    #[cfg(target_os = "macos")]
    {
        crate::macos_duplex::start_duplex_audio(config)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = config;
        Err(SpeechError::new(
            SpeechErrorCode::Unavailable,
            "full-duplex audio is currently only implemented on macOS",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_pacer_emits_exact_20ms_frames() {
        let mut pacer = FramePacer::new(DUPLEX_FRAME_BYTES);
        assert!(pacer.push(&vec![0u8; 300]).is_empty());
        let frames = pacer.push(&vec![0u8; 1000]);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].pcm16_16k.len(), 640);
        assert_eq!(frames[0].duration_ms, 20);
        assert_eq!(frames[0].rms, 0.0);
    }

    #[test]
    fn test_tone_has_expected_length_and_audible_rms() {
        let pcm = synth_test_tone_pcm16(440.0, 500, 16_000);
        assert_eq!(pcm.len(), 16_000);
        let rms = pcm16_rms(&pcm);
        assert!(rms > 0.10 && rms < 0.25, "unexpected rms {rms}");
    }
}
