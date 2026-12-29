//! macOS full-duplex audio engine built on one shared `AVAudioEngine`.
//!
//! Enabling voice processing (`setVoiceProcessingEnabled: true`) on both
//! `inputNode` and `outputNode` turns on Apple's hardware Acoustic Echo
//! Cancellation (AEC) so the microphone tap receives speech with our own
//! `AVAudioPlayerNode` playback already subtracted.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use block2::StackBlock;
use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_foundation::NSString;

use super::duplex::{
    DuplexAudio, DuplexConfig, DuplexFrame, DuplexPlaybackCmd, FramePacer, DUPLEX_INPUT_SAMPLE_RATE,
};
use super::macos::{
    guard_audio_call, ignore_audio_exception, install_input_tap, on_main, require_class,
};
use super::types::{SpeechError, SpeechErrorCode};

const CHECK_EVERY: Duration = Duration::from_millis(500);
/// A running engine whose microphone says nothing at all for this long is
/// stuck on a device that went away.
const MIC_STALLED: Duration = Duration::from_secs(3);

struct Downsample {
    phase: f64,
    ratio: f64,
}

struct EngineHandle {
    engine: usize,
    player: usize,
    input: usize,
    out_format: usize,
    out_rate: f64,
    aec_active: bool,
}

pub(crate) fn start_duplex_audio(config: DuplexConfig) -> Result<DuplexAudio, SpeechError> {
    let (frame_tx, frame_rx) = mpsc::sync_channel::<DuplexFrame>(128);
    let (cmd_tx, cmd_rx) = mpsc::channel::<DuplexPlaybackCmd>();

    let beats = Arc::new(AtomicU64::new(0));
    let first = start_engine(config, frame_tx.clone(), beats.clone())?;
    let aec_active = Arc::new(AtomicBool::new(first.aec_active));
    let aec_now = aec_active.clone();

    thread::Builder::new()
        .name("voice-duplex-audio".into())
        .spawn(move || {
            let mut engine = Some(first);
            let mut checked = Instant::now();
            let mut last_beats = 0;
            let mut last_beat_at = Instant::now();
            loop {
                match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(DuplexPlaybackCmd::PlayPcm { pcm16, sample_rate }) => {
                        if let Some(handle) = &engine {
                            schedule_pcm16(handle, &pcm16, sample_rate);
                        }
                    }
                    Ok(DuplexPlaybackCmd::Flush) => {
                        if let Some(handle) = &engine {
                            flush_player(handle);
                        }
                    }
                    Ok(DuplexPlaybackCmd::Stop) | Err(RecvTimeoutError::Disconnected) => {
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }

                if checked.elapsed() < CHECK_EVERY {
                    continue;
                }
                checked = Instant::now();
                let now = beats.load(Ordering::Relaxed);
                if now != last_beats {
                    last_beats = now;
                    last_beat_at = Instant::now();
                }
                let healthy = engine.as_ref().is_some_and(engine_running)
                    && last_beat_at.elapsed() < MIC_STALLED;
                if healthy {
                    continue;
                }
                // Plugging in or removing a headset stops the engine for good,
                // so build a new one on whatever device is current now.
                if let Some(old) = engine.take() {
                    eprintln!("[duplex] audio device changed, restarting");
                    stop_engine(&old);
                }
                match start_engine(config, frame_tx.clone(), beats.clone()) {
                    Ok(handle) => {
                        aec_now.store(handle.aec_active, Ordering::Relaxed);
                        engine = Some(handle);
                    }
                    Err(err) => eprintln!("[duplex] restart failed: {}", err.detail),
                }
                last_beat_at = Instant::now();
            }
            if let Some(handle) = &engine {
                stop_engine(handle);
            }
        })
        .map_err(|err| {
            SpeechError::new(
                SpeechErrorCode::Failed,
                format!("failed to spawn duplex audio thread: {err}"),
            )
        })?;

    Ok(DuplexAudio::new(aec_active, frame_rx, cmd_tx))
}

fn start_engine(
    config: DuplexConfig,
    frame_tx: mpsc::SyncSender<DuplexFrame>,
    beats: Arc<AtomicU64>,
) -> Result<EngineHandle, SpeechError> {
    match start_engine_once(config, frame_tx.clone(), beats.clone()) {
        Ok(handle) => Ok(handle),
        Err(err) if config.aec_enabled => {
            // Voice processing can turn on, then fail to start because the
            // microphone and speaker formats do not match. The call should
            // still open; echo cancel is optional.
            eprintln!(
                "[duplex] echo cancel start failed, retrying without: {}",
                err.detail
            );
            start_engine_once(
                DuplexConfig {
                    aec_enabled: false,
                    ..config
                },
                frame_tx,
                beats,
            )
        }
        Err(err) => Err(err),
    }
}

fn start_engine_once(
    config: DuplexConfig,
    frame_tx: mpsc::SyncSender<DuplexFrame>,
    beats: Arc<AtomicU64>,
) -> Result<EngineHandle, SpeechError> {
    on_main(move || unsafe {
        let engine_class = require_class(c"AVAudioEngine")?;
        let engine: *mut AnyObject = msg_send![engine_class, new];
        if engine.is_null() {
            return Err(SpeechError::new(
                SpeechErrorCode::Unavailable,
                "AVAudioEngine unavailable",
            ));
        }

        let input: *mut AnyObject = msg_send![engine, inputNode];
        let output: *mut AnyObject = msg_send![engine, outputNode];
        if input.is_null() || output.is_null() {
            let _: () = msg_send![engine, release];
            return Err(SpeechError::new(
                SpeechErrorCode::Unavailable,
                "audio input/output node unavailable",
            ));
        }

        // Request hardware voice processing (AEC + NS) on the shared engine.
        // If the active device rejects VP, fall back to standard capture so the
        // session still opens and reports `aec_active = false`.
        let mut aec_active = false;
        if config.aec_enabled {
            let mut vp_err: *mut AnyObject = std::ptr::null_mut();
            let in_ok: bool = msg_send![input, setVoiceProcessingEnabled: true, error: &mut vp_err];
            if in_ok {
                let mut vp_out_err: *mut AnyObject = std::ptr::null_mut();
                let out_ok: bool =
                    msg_send![output, setVoiceProcessingEnabled: true, error: &mut vp_out_err];
                if !out_ok {
                    eprintln!(
                        "[duplex] output voice processing warning: {}",
                        error_text(vp_out_err)
                    );
                }
                aec_active = true;
            } else {
                eprintln!(
                    "[duplex] hardware AEC unavailable, falling back: {}",
                    error_text(vp_err)
                );
            }
        }

        let player_class = require_class(c"AVAudioPlayerNode")?;
        let player: *mut AnyObject = msg_send![player_class, new];
        if player.is_null() {
            let _: () = msg_send![engine, release];
            return Err(SpeechError::new(
                SpeechErrorCode::Unavailable,
                "AVAudioPlayerNode unavailable",
            ));
        }
        let _: () = msg_send![engine, attachNode: player];

        // Voice processing only starts when every node uses the microphone
        // format. Prefer that format whenever echo cancel is on.
        let mut out_format: *mut AnyObject = if aec_active {
            msg_send![input, outputFormatForBus: 0usize]
        } else {
            msg_send![output, inputFormatForBus: 0usize]
        };
        let mut out_rate: f64 = if out_format.is_null() {
            0.0
        } else {
            msg_send![out_format, sampleRate]
        };
        if out_format.is_null() || out_rate < 1.0 {
            out_format = if aec_active {
                msg_send![output, inputFormatForBus: 0usize]
            } else {
                msg_send![input, outputFormatForBus: 0usize]
            };
            out_rate = if out_format.is_null() {
                0.0
            } else {
                msg_send![out_format, sampleRate]
            };
        }
        if out_format.is_null() || out_rate < 1.0 {
            let _: () = msg_send![player, release];
            let _: () = msg_send![engine, release];
            return Err(SpeechError::new(
                SpeechErrorCode::Failed,
                "audio hardware format unavailable",
            ));
        }
        let _: *mut AnyObject = msg_send![out_format, retain];

        let mixer: *mut AnyObject = msg_send![engine, mainMixerNode];
        if let Err(err) = guard_audio_call(AssertUnwindSafe(|| {
            let _: () = msg_send![engine, connect: player, to: mixer, format: out_format];
        })) {
            let _: () = msg_send![out_format, release];
            let _: () = msg_send![player, release];
            let _: () = msg_send![engine, release];
            return Err(err);
        }

        let in_format: *mut AnyObject = msg_send![input, outputFormatForBus: 0usize];
        let in_rate: f64 = if in_format.is_null() {
            0.0
        } else {
            msg_send![in_format, sampleRate]
        };
        if in_rate < 1.0 {
            let _: () = msg_send![out_format, release];
            let _: () = msg_send![player, release];
            let _: () = msg_send![engine, release];
            return Err(SpeechError::new(
                SpeechErrorCode::Failed,
                "microphone sample rate unavailable",
            ));
        }

        let state = Arc::new(Mutex::new((
            Downsample {
                phase: 0.0,
                ratio: in_rate / DUPLEX_INPUT_SAMPLE_RATE as f64,
            },
            FramePacer::new(config.frame_bytes),
        )));
        let tap_state = state.clone();
        let tap = StackBlock::new(move |buffer: *mut AnyObject, _when: *mut AnyObject| {
            if buffer.is_null() {
                return;
            }
            let frames: usize = msg_send![buffer, frameLength];
            if frames == 0 {
                return;
            }
            beats.fetch_add(1, Ordering::Relaxed);
            let mut mono = Vec::with_capacity(frames);
            let float_channels: *mut *mut f32 = msg_send![buffer, floatChannelData];
            if !float_channels.is_null() && !(*float_channels).is_null() {
                let samples = std::slice::from_raw_parts(*float_channels, frames);
                mono.extend_from_slice(samples);
            } else {
                let int_channels: *mut *mut i16 = msg_send![buffer, int16ChannelData];
                if int_channels.is_null() || (*int_channels).is_null() {
                    return;
                }
                let samples = std::slice::from_raw_parts(*int_channels, frames);
                mono.extend(samples.iter().map(|s| *s as f32 / 32768.0));
            }
            let mut guard = tap_state.lock().unwrap_or_else(|e| e.into_inner());
            let (down, pacer) = &mut *guard;
            let mut pcm =
                Vec::with_capacity((mono.len() as f64 / down.ratio.max(1.0)) as usize * 2 + 4);
            let mut cursor = down.phase;
            let ratio = down.ratio.max(1.0);
            while cursor < mono.len() as f64 {
                let sample = mono[cursor as usize].clamp(-1.0, 1.0);
                pcm.extend_from_slice(&((sample * 32767.0) as i16).to_le_bytes());
                cursor += ratio;
            }
            down.phase = cursor - mono.len() as f64;
            let ready = pacer.push(&pcm);
            drop(guard);
            for frame in ready {
                let _ = frame_tx.try_send(frame);
            }
        });
        let tap = tap.copy();
        if let Err(err) = install_input_tap(input, &tap) {
            let _: () = msg_send![out_format, release];
            let _: () = msg_send![player, release];
            let _: () = msg_send![engine, release];
            return Err(err);
        }
        std::mem::forget(tap);

        let mut start_err: *mut AnyObject = std::ptr::null_mut();
        let started: bool = msg_send![engine, startAndReturnError: &mut start_err];
        if !started {
            let detail = error_text(start_err);
            eprintln!("[duplex] audio start failed: {detail}");
            ignore_audio_exception(AssertUnwindSafe(|| {
                let _: () = msg_send![input, removeTapOnBus: 0usize];
            }));
            let _: () = msg_send![out_format, release];
            let _: () = msg_send![player, release];
            let _: () = msg_send![engine, release];
            let denied = detail.to_ascii_lowercase().contains("permission")
                || detail.contains("授权")
                || detail.contains("权限");
            return Err(SpeechError::new(
                if denied {
                    SpeechErrorCode::PermissionDenied
                } else {
                    SpeechErrorCode::Failed
                },
                format!("duplex audio start failed: {detail}"),
            ));
        }

        let _: () = msg_send![player, play];

        Ok(EngineHandle {
            engine: engine as usize,
            player: player as usize,
            input: input as usize,
            out_format: out_format as usize,
            out_rate,
            aec_active,
        })
    })
}

fn engine_running(handle: &EngineHandle) -> bool {
    let engine_bits = handle.engine;
    on_main(move || unsafe { msg_send![engine_bits as *mut AnyObject, isRunning] })
}

fn schedule_pcm16(handle: &EngineHandle, pcm16: &[u8], sample_rate: u32) {
    if pcm16.len() < 2 {
        return;
    }
    let samples: Vec<f32> = pcm16
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
        .collect();
    let resampled = resample(&samples, sample_rate as f64, handle.out_rate);
    let player_bits = handle.player;
    let format_bits = handle.out_format;
    on_main(move || unsafe {
        let player = player_bits as *mut AnyObject;
        let format = format_bits as *mut AnyObject;
        if let Some(buf) = write_mono(format, &resampled) {
            ignore_audio_exception(AssertUnwindSafe(|| {
                let _: () = msg_send![player, scheduleBuffer: buf, completionHandler: std::ptr::null::<AnyObject>()];
                let playing: bool = msg_send![player, isPlaying];
                if !playing {
                    let _: () = msg_send![player, play];
                }
            }));
            let _: () = msg_send![buf, release];
        } else {
            eprintln!("[duplex] playback buffer rejected");
        }
    });
}

fn flush_player(handle: &EngineHandle) {
    let player_bits = handle.player;
    on_main(move || unsafe {
        let player = player_bits as *mut AnyObject;
        ignore_audio_exception(AssertUnwindSafe(|| {
            let _: () = msg_send![player, stop];
            let _: () = msg_send![player, play];
        }));
    });
}

fn stop_engine(handle: &EngineHandle) {
    let engine_bits = handle.engine;
    let player_bits = handle.player;
    let input_bits = handle.input;
    let format_bits = handle.out_format;
    on_main(move || unsafe {
        let engine = engine_bits as *mut AnyObject;
        let player = player_bits as *mut AnyObject;
        let input = input_bits as *mut AnyObject;
        let format = format_bits as *mut AnyObject;
        ignore_audio_exception(AssertUnwindSafe(|| {
            let _: () = msg_send![input, removeTapOnBus: 0usize];
        }));
        ignore_audio_exception(AssertUnwindSafe(|| {
            let _: () = msg_send![player, stop];
        }));
        ignore_audio_exception(AssertUnwindSafe(|| {
            let _: () = msg_send![engine, stop];
        }));
        let _: () = msg_send![format, release];
        let _: () = msg_send![player, release];
        let _: () = msg_send![engine, release];
    });
}

unsafe fn write_mono(format: *mut AnyObject, samples: &[f32]) -> Option<*mut AnyObject> {
    if samples.is_empty() {
        return None;
    }
    let class = require_class(c"AVAudioPCMBuffer").ok()?;
    let buffer: *mut AnyObject = msg_send![class, alloc];
    let buffer: *mut AnyObject =
        msg_send![buffer, initWithPCMFormat: format, frameCapacity: samples.len() as u32];
    if buffer.is_null() {
        return None;
    }
    let _: () = msg_send![buffer, setFrameLength: samples.len() as u32];
    let channels: u32 = msg_send![format, channelCount];
    let common: usize = msg_send![format, commonFormat];
    if common == 1 {
        let data: *mut *mut f32 = msg_send![buffer, floatChannelData];
        if data.is_null() {
            let _: () = msg_send![buffer, release];
            return None;
        }
        for channel in 0..channels.max(1) as usize {
            let dst = *data.add(channel);
            if dst.is_null() {
                continue;
            }
            std::ptr::copy_nonoverlapping(samples.as_ptr(), dst, samples.len());
        }
        return Some(buffer);
    }
    if common == 3 {
        let data: *mut *mut i16 = msg_send![buffer, int16ChannelData];
        if data.is_null() {
            let _: () = msg_send![buffer, release];
            return None;
        }
        for channel in 0..channels.max(1) as usize {
            let dst = *data.add(channel);
            if dst.is_null() {
                continue;
            }
            for (index, sample) in samples.iter().enumerate() {
                *dst.add(index) = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
            }
        }
        return Some(buffer);
    }
    let _: () = msg_send![buffer, release];
    None
}

fn resample(input: &[f32], in_rate: f64, out_rate: f64) -> Vec<f32> {
    if input.is_empty() {
        return Vec::new();
    }
    if in_rate < 1.0 || out_rate < 1.0 || (in_rate - out_rate).abs() < 1.0 {
        return input.to_vec();
    }
    let out_len = ((input.len() as f64) * out_rate / in_rate).round().max(1.0) as usize;
    let mut output = Vec::with_capacity(out_len);
    let last = input.len() - 1;
    for index in 0..out_len {
        let position = index as f64 * in_rate / out_rate;
        let left = (position.floor() as usize).min(last);
        let right = (left + 1).min(last);
        let frac = (position - left as f64) as f32;
        output.push(input[left] + (input[right] - input[left]) * frac);
    }
    output
}

unsafe fn error_text(err: *mut AnyObject) -> String {
    if err.is_null() {
        return "unknown error".into();
    }
    let desc: *const NSString = msg_send![err, localizedDescription];
    if desc.is_null() {
        return "unknown error".into();
    }
    (*desc).to_string()
}
