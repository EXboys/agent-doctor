//! AEC-aware barge-in detector for live duplex sessions.
//!
//! When hardware echo cancellation (`AVAudioEngine` voice processing) is active,
//! microphone RMS reflects the user's voice with our own playback already
//! removed. When hardware AEC is unavailable, we fall back to [`BleedGate`],
//! which learns speaker bleed during the first 600 ms of playback.

use agent_doctor_voice::{BargeAction, BleedGate};

/// Warmup window after playback starts before hardware-AEC barge detection arms.
pub const AEC_ARM_AFTER_MS: u64 = 250;
/// Sustained cleaned speech required to interrupt playback (~240 ms, <= 300 ms goal).
pub const AEC_SPEECH_HOLD_MS: u64 = 240;
/// Minimum cleaned RMS that counts as human speech after hardware AEC.
pub const AEC_SPEECH_RMS: f32 = 0.022;

#[derive(Debug, Clone)]
pub struct LiveBargeDetector {
    aec_active: bool,
    speaking_ms: u64,
    held_ms: u64,
    bleed: BleedGate,
}

impl LiveBargeDetector {
    pub fn new(aec_active: bool) -> Self {
        Self {
            aec_active,
            speaking_ms: 0,
            held_ms: 0,
            bleed: BleedGate::new(),
        }
    }

    pub fn reset_for_playback(&mut self) {
        self.speaking_ms = 0;
        self.held_ms = 0;
        self.bleed = BleedGate::new();
    }

    pub fn observe_while_speaking(&mut self, rms: f32, frame_ms: u64) -> BargeAction {
        let dt = frame_ms.max(1);
        if !self.aec_active {
            return self.bleed.push(rms, dt);
        }
        self.speaking_ms = self.speaking_ms.saturating_add(dt);
        if self.speaking_ms < AEC_ARM_AFTER_MS {
            self.held_ms = 0;
            return BargeAction::Continue;
        }
        if rms >= AEC_SPEECH_RMS {
            self.held_ms = self.held_ms.saturating_add(dt);
        } else {
            self.held_ms = self.held_ms.saturating_sub(dt / 2);
        }
        if self.held_ms >= AEC_SPEECH_HOLD_MS {
            self.held_ms = 0;
            BargeAction::Interrupt
        } else {
            BargeAction::Continue
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_aec_ignores_warmup_and_interrupts_within_300ms() {
        let mut gate = LiveBargeDetector::new(true);
        // Warmup frames do not trigger even if loud.
        for _ in 0..12 {
            assert_eq!(gate.observe_while_speaking(0.1, 20), BargeAction::Continue);
        }
        // Quiet room stays silent.
        for _ in 0..10 {
            assert_eq!(
                gate.observe_while_speaking(0.005, 20),
                BargeAction::Continue
            );
        }
        // 12 * 20 ms = 240 ms of speech triggers interrupt.
        let mut triggered_at = None;
        for step in 1..=15 {
            if gate.observe_while_speaking(0.06, 20) == BargeAction::Interrupt {
                triggered_at = Some(step * 20);
                break;
            }
        }
        assert_eq!(triggered_at, Some(240));
    }

    #[test]
    fn fallback_bleed_gate_ignores_steady_speaker_bleed_and_catches_louder_voice() {
        let mut gate = LiveBargeDetector::new(false);
        // 600 ms speaker bleed learning at RMS 0.02
        for _ in 0..35 {
            assert_eq!(gate.observe_while_speaking(0.02, 20), BargeAction::Continue);
        }
        // Clearly louder user voice interrupts.
        let mut interrupted = false;
        for _ in 0..20 {
            if gate.observe_while_speaking(0.12, 20) == BargeAction::Interrupt {
                interrupted = true;
                break;
            }
        }
        assert!(interrupted);
    }
}
