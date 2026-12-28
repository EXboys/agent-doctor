//! On-device speech for Ask.
//!
//! Backends:
//! - macOS: `SFSpeechRecognizer` + `AVSpeechSynthesizer`
//! - Windows: `Windows.Media.SpeechRecognition` + `SpeechSynthesis`
//! - other: unavailable
//!
//! Hosted-mode wording and the listen/speak state machine live in [`policy`]
//! so the desktop app can drive them without a microphone.

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod activity;
mod backend;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod barge;
pub mod duplex;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod live_ctrl;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macos_duplex;
#[cfg(target_os = "macos")]
mod macos_pcm;
#[cfg(target_os = "macos")]
mod macos_playback;
mod policy;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod turn_end;
#[cfg(not(any(target_os = "macos", windows)))]
mod unsupported;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_barge;
#[cfg(windows)]
mod windows_pcm;

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use backend::active_backend;

pub use barge::{BargeAction, BleedGate};
pub use duplex::{
    pcm16_rms, start_duplex_audio, synth_test_tone_pcm16, DuplexAudio, DuplexConfig, DuplexFrame,
    FramePacer, DUPLEX_FRAME_BYTES, DUPLEX_FRAME_MS, DUPLEX_INPUT_SAMPLE_RATE,
};
pub use policy::{
    ack_sentence, asks_about_permission, classify_decision, classify_utterance, failure_sentence,
    permission_brief, permission_sentence, reduce, spoken_reply, status_sentence, HostedEffect,
    HostedInput, HostedState, HostedStep, UtteranceKind,
};
pub use turn_end::{
    assess_turn_end, set_turn_end_decider, RuleTurnEnd, TurnEnd, TurnEndDecider, COMPLETE_HOLD_MS,
    THINKING_HOLD_MS,
};
pub use types::{
    SpeechCapability, SpeechError, SpeechErrorCode, SpeechEvent, SpeechOptions, SpeechResult,
};

mod types;

static RECOGNIZER_BUSY: AtomicBool = AtomicBool::new(false);

pub fn capability() -> SpeechCapability {
    active_backend().capability()
}

fn with_recognizer<T>(work: impl FnOnce() -> Result<T, SpeechError>) -> Result<T, SpeechError> {
    if RECOGNIZER_BUSY
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err(SpeechError::new(
            SpeechErrorCode::Busy,
            "speech recognition already running",
        ));
    }
    let result = work();
    RECOGNIZER_BUSY.store(false, Ordering::SeqCst);
    result
}

/// Acquire the shared recognizer lock so external capture paths (such as local
/// `whisper.cpp` HTTP dictation) cannot race with on-device dictation or hosted
/// listening sessions.
pub fn with_recognizer_lock<T>(
    work: impl FnOnce() -> Result<T, SpeechError>,
) -> Result<T, SpeechError> {
    with_recognizer(work)
}

/// One utterance for the composer microphone button.
pub fn dictate(
    options: SpeechOptions,
    on_partial: &dyn Fn(&str),
    should_cancel: &dyn Fn() -> bool,
) -> Result<SpeechResult, SpeechError> {
    with_recognizer(|| {
        let backend = active_backend();
        if !backend.capability().available {
            return Err(SpeechError::new(
                SpeechErrorCode::Unavailable,
                "backend unavailable",
            ));
        }
        backend.recognize_once(options, on_partial, should_cancel)
    })
}

/// Keep listening until `should_cancel` is true.
/// Silence with no words starts another utterance instead of ending the session.
pub fn listen_session(
    options: SpeechOptions,
    on_partial: &dyn Fn(&str),
    on_utterance: &dyn Fn(&str),
    should_cancel: &dyn Fn() -> bool,
) -> Result<(), SpeechError> {
    with_recognizer(|| {
        let backend = active_backend();
        if !backend.capability().available {
            return Err(SpeechError::new(
                SpeechErrorCode::Unavailable,
                "backend unavailable",
            ));
        }
        let mut failures = 0;
        loop {
            if should_cancel() {
                return Ok(());
            }
            match backend.recognize_once(options.clone(), on_partial, should_cancel) {
                Ok(result) => {
                    failures = 0;
                    let text = result.text.trim();
                    if !text.is_empty() {
                        on_utterance(text);
                    }
                }
                Err(err) if err.code == SpeechErrorCode::NoSpeech => {}
                Err(err) if err.code == SpeechErrorCode::Cancelled => return Ok(()),
                Err(err) => {
                    eprintln!("[voice] recognition failed: {err}");
                    failures += 1;
                    if failures >= 3 {
                        return Err(err);
                    }
                    thread::sleep(Duration::from_millis(400));
                    continue;
                }
            }
            if should_cancel() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(200));
        }
    })
}

/// Microphone audio as 16 kHz mono s16le. `on_audio` also receives the buffer loudness.
pub fn capture_pcm16_mono(
    on_audio: &dyn Fn(&[u8], f32),
    should_cancel: &dyn Fn() -> bool,
) -> Result<(), SpeechError> {
    #[cfg(target_os = "macos")]
    {
        macos::capture_pcm16_mono(on_audio, should_cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (on_audio, should_cancel);
        Err(SpeechError::new(
            SpeechErrorCode::Unavailable,
            "cloud voice capture is unavailable",
        ))
    }
}

/// Play 16 kHz mono s16le. Returns when the buffer finishes or `should_cancel` is set.
pub fn play_pcm16_mono(pcm: &[u8], should_cancel: &dyn Fn() -> bool) -> Result<(), SpeechError> {
    #[cfg(target_os = "macos")]
    {
        macos_pcm::play_pcm16_mono(pcm, should_cancel)
    }
    #[cfg(windows)]
    {
        windows_pcm::play_pcm16_mono(pcm, should_cancel)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (pcm, should_cancel);
        Err(SpeechError::new(
            SpeechErrorCode::Unavailable,
            "cloud voice playback is unavailable",
        ))
    }
}

/// Like [`play_pcm16_mono`], but starts at the first chunk while later ones are still coming.
/// Playback ends after the sender is dropped and everything received has played.
/// `on_start` runs once the speakers have audio to play.
pub fn play_pcm16_stream(
    chunks: &std::sync::mpsc::Receiver<Vec<u8>>,
    should_cancel: &dyn Fn() -> bool,
    on_start: &dyn Fn(),
) -> Result<(), SpeechError> {
    #[cfg(target_os = "macos")]
    {
        macos_pcm::play_pcm16_stream(chunks, should_cancel, on_start)
    }
    #[cfg(windows)]
    {
        windows_pcm::play_pcm16_stream(chunks, should_cancel, on_start)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (chunks, should_cancel, on_start);
        Err(SpeechError::new(
            SpeechErrorCode::Unavailable,
            "cloud voice playback is unavailable",
        ))
    }
}

pub fn speak(
    text: &str,
    language: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
) -> Result<(), SpeechError> {
    if text.trim().is_empty() {
        return Ok(());
    }
    // The listen engine must release the microphone before echo-cancelled
    // playback can start. Otherwise playback falls back to a path that
    // cannot hear the person.
    let deadline = Instant::now() + Duration::from_millis(300);
    while RECOGNIZER_BUSY.load(Ordering::SeqCst) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(40));
    }
    active_backend().speak(text, language, should_cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_id_is_stable() {
        let id = active_backend().id();
        assert!(!id.is_empty());
    }
}
