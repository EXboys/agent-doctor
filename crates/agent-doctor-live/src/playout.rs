//! Playback pacing for models that decide turn-taking themselves.
//!
//! Such a model streams audio 2-3 seconds ahead of real time and never says
//! "I was interrupted". Handing everything to the speaker at once would keep
//! the old sentence playing for seconds after the user cut in, so only about
//! 250 ms is handed over at a time and the rest waits here.
//!
//! A short "uh-huh" must not stop the model, so mic speech never cuts playback.
//! After a longer stretch of speech we skip the waiting audio and continue from
//! the newest, which is where the model itself has already yielded.

use std::collections::VecDeque;

use agent_doctor_voice::pcm16_rms;

use crate::barge::AEC_SPEECH_RMS;

const DEVICE_AHEAD_MS: u64 = 250;
const SLICE_MS: u64 = 40;
const SILENT_RMS: f32 = 0.002;
/// Quiet this long means the model finished speaking.
const TURN_END_MS: u64 = 600;
/// While this much is waiting, long pauses are shortened to catch up.
const CATCH_UP_MS: u64 = 1_000;
const MIN_PAUSE_MS: u64 = 120;
/// Longer than an "uh-huh": the user is really talking.
const USER_TALKING_MS: u64 = 700;
const USER_QUIET_MS: u64 = 500;

struct Slice {
    pcm16: Vec<u8>,
    ms: u64,
    silent: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PlayoutStep {
    pub pcm16: Vec<u8>,
    pub finished: bool,
}

pub struct Playout {
    slice_bytes: usize,
    bytes_per_ms: usize,
    queue: VecDeque<Slice>,
    waiting_ms: u64,
    /// When the speaker runs out of what it was given.
    device_until_ms: u64,
    speaking: bool,
    pause_ms: u64,
    user_talk_ms: u64,
    user_quiet_ms: u64,
    skipped: bool,
}

impl Playout {
    pub fn new(sample_rate: u32) -> Self {
        let bytes_per_ms = sample_rate as usize * 2 / 1000;
        Self {
            slice_bytes: bytes_per_ms * SLICE_MS as usize,
            bytes_per_ms,
            queue: VecDeque::new(),
            waiting_ms: 0,
            device_until_ms: 0,
            speaking: false,
            pause_ms: 0,
            user_talk_ms: 0,
            user_quiet_ms: 0,
            skipped: false,
        }
    }

    pub fn push(&mut self, pcm16: &[u8]) {
        for part in pcm16.chunks(self.slice_bytes) {
            let ms = (part.len() / self.bytes_per_ms) as u64;
            self.waiting_ms += ms;
            self.queue.push_back(Slice {
                pcm16: part.to_vec(),
                ms,
                silent: pcm16_rms(part) < SILENT_RMS,
            });
        }
    }

    /// Forget what is waiting, because the user cut in.
    pub fn skip(&mut self) {
        self.queue.clear();
        self.waiting_ms = 0;
    }

    /// Observe one echo-cancelled mic frame.
    pub fn observe_user(&mut self, rms: f32, ms: u64) {
        if rms >= AEC_SPEECH_RMS {
            self.user_talk_ms += ms;
            self.user_quiet_ms = 0;
        } else {
            self.user_quiet_ms += ms;
            if self.user_quiet_ms >= USER_QUIET_MS {
                self.user_talk_ms = 0;
                self.skipped = false;
            }
        }
        if self.user_talk_ms >= USER_TALKING_MS && !self.skipped {
            self.skipped = true;
            self.skip();
        }
    }

    /// Audio the speaker should get now.
    pub fn poll(&mut self, now_ms: u64) -> PlayoutStep {
        let mut step = PlayoutStep::default();
        let idle_ms = now_ms.saturating_sub(self.device_until_ms);
        let mut until_ms = self.device_until_ms.max(now_ms);

        while until_ms - now_ms < DEVICE_AHEAD_MS {
            let Some(slice) = self.queue.pop_front() else {
                break;
            };
            self.waiting_ms -= slice.ms;
            if slice.silent {
                if !self.speaking {
                    continue;
                }
                self.pause_ms += slice.ms;
                if self.pause_ms >= TURN_END_MS {
                    self.speaking = false;
                    step.finished = true;
                    continue;
                }
                if self.waiting_ms > CATCH_UP_MS && self.pause_ms > MIN_PAUSE_MS {
                    continue;
                }
            } else {
                self.speaking = true;
                self.pause_ms = 0;
                step.finished = false;
            }
            until_ms += slice.ms;
            self.device_until_ms = until_ms;
            step.pcm16.extend_from_slice(&slice.pcm16);
        }

        if self.speaking && step.pcm16.is_empty() && idle_ms >= TURN_END_MS {
            self.speaking = false;
            step.finished = true;
        }
        if step.finished {
            self.pause_ms = 0;
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 24_000;

    fn speech(ms: usize) -> Vec<u8> {
        3_000i16.to_le_bytes().repeat(ms * 24)
    }

    fn silence(ms: usize) -> Vec<u8> {
        vec![0; ms * 48]
    }

    fn ms_of(step: &PlayoutStep) -> usize {
        step.pcm16.len() / 48
    }

    #[test]
    fn hands_the_speaker_about_250_ms_and_loses_no_speech() {
        let mut playout = Playout::new(RATE);
        playout.push(&speech(3_000));
        assert_eq!(ms_of(&playout.poll(0)), 280);
        assert_eq!(ms_of(&playout.poll(10)), 0);
        let mut total = 280;
        for now in (30..4_000).step_by(30) {
            total += ms_of(&playout.poll(now));
        }
        assert_eq!(total, 3_000);
    }

    #[test]
    fn short_acknowledgement_keeps_playing_but_real_speech_skips_ahead() {
        let mut playout = Playout::new(RATE);
        playout.push(&speech(3_000));
        playout.poll(0);
        for _ in 0..20 {
            playout.observe_user(0.08, 20);
        }
        assert!(ms_of(&playout.poll(200)) > 0, "400 ms is only an uh-huh");
        for _ in 0..20 {
            playout.observe_user(0.08, 20);
        }
        assert_eq!(ms_of(&playout.poll(500)), 0, "stale audio is skipped");

        playout.push(&speech(400));
        playout.observe_user(0.08, 20);
        assert!(ms_of(&playout.poll(520)) > 0, "newest audio still plays");
    }

    #[test]
    fn endless_silence_ends_the_turn_once() {
        let mut playout = Playout::new(RATE);
        playout.push(&speech(200));
        playout.push(&silence(5_000));
        let mut finished = 0;
        let mut played = 0;
        for now in (0..6_000).step_by(20) {
            let step = playout.poll(now);
            finished += usize::from(step.finished);
            played += ms_of(&step);
        }
        assert_eq!(finished, 1);
        assert!(played < 200 + TURN_END_MS as usize);
    }

    #[test]
    fn a_stream_that_just_stops_also_ends_the_turn() {
        let mut playout = Playout::new(RATE);
        playout.push(&speech(200));
        playout.poll(0);
        assert!(!playout.poll(500).finished);
        let finished = (520..1_500)
            .step_by(20)
            .filter(|now| playout.poll(*now).finished)
            .count();
        assert_eq!(finished, 1);
    }
}
