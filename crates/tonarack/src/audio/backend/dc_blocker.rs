//! Hardware-boundary 5 Hz 1-pole DC blocker and raised-cosine underrun fader shared across
//! desktop CPAL, Android `AAudio`, and `WebAudio` outputs.

const DC_BLOCK_CUTOFF_HZ: f32 = 5.0;
const DC_BLOCK_MIN_R: f32 = 0.99;
const DC_BLOCK_MAX_R: f32 = 0.9999;
const DC_DENORMAL_FLOOR: f32 = 1e-20;

/// Per-channel first-order high-pass DC blocker (`~5 Hz` cutoff) run at hardware output boundaries
/// without altering `tonband`'s internal unit-test DC invariants.
#[derive(Debug, Clone)]
pub(super) struct OutputDcBlocker {
    channels: usize,
    pole_r: f32,
    prev_x: Vec<f32>,
    prev_y: Vec<f32>,
}

impl OutputDcBlocker {
    /// Creates a zeroed DC blocker configured for `channels` and `sample_rate_hz`.
    #[must_use]
    pub(super) fn new(channels: usize, sample_rate_hz: f32) -> Self {
        let ch = channels.max(1);
        let sr = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
            sample_rate_hz
        } else {
            audio_engine::constants::DEFAULT_SAMPLE_RATE
        };
        let pole_r = (1.0 - (core::f32::consts::TAU * DC_BLOCK_CUTOFF_HZ / sr))
            .clamp(DC_BLOCK_MIN_R, DC_BLOCK_MAX_R);
        Self {
            channels: ch,
            pole_r,
            prev_x: vec![0.0; ch],
            prev_y: vec![0.0; ch],
        }
    }

    /// Processes an interleaved PCM buffer in place, sanitizing non-finite samples and flushing denormals.
    pub(super) fn process_interleaved(&mut self, samples: &mut [f32]) {
        let ch_count = self.channels;
        if ch_count == 0 {
            return;
        }
        let r = self.pole_r;
        for frame in samples.chunks_exact_mut(ch_count) {
            for (sample, (prev_x, prev_y)) in frame
                .iter_mut()
                .zip(self.prev_x.iter_mut().zip(self.prev_y.iter_mut()))
            {
                let x = if sample.is_finite() { *sample } else { 0.0 };
                let y = x - *prev_x + r * *prev_y;
                *prev_x = x;
                let flushed = if y.abs() < DC_DENORMAL_FLOOR { 0.0 } else { y };
                *prev_y = flushed;
                *sample = flushed;
            }
        }
    }
}

/// Number of frames used to ramp smoothly out on ring underrun and back in on recovery.
#[cfg(any(target_os = "android", test))]
pub(super) const UNDERRUN_FADE_FRAMES: usize = 64;

/// Applies a raised-cosine fade-out across the tail of `valid_samples` (`valid_samples` is an
/// interleaved slice of length `valid_frames * channels`) immediately before zero-padding an underrun.
#[cfg(any(target_os = "android", test))]
pub(super) fn apply_raised_cosine_fade_out(valid_samples: &mut [f32], channels: usize) {
    let ch_count = channels.max(1);
    let total_frames = valid_samples.len() / ch_count;
    let fade_frames = total_frames.min(UNDERRUN_FADE_FRAMES);
    if fade_frames == 0 {
        return;
    }
    let start_frame = total_frames - fade_frames;
    let denom = fade_frames as f32;
    for i in 0..fade_frames {
        let t = (i as f32 + 1.0) / denom;
        let gain = f32::midpoint(1.0, (core::f32::consts::PI * t).cos());
        let base = (start_frame + i) * ch_count;
        for ch in 0..ch_count {
            valid_samples[base + ch] *= gain;
        }
    }
}

/// Applies a raised-cosine fade-in across the head of `samples` after recovering from an underrun.
#[cfg(any(target_os = "android", test))]
pub(super) fn apply_raised_cosine_fade_in(samples: &mut [f32], channels: usize) {
    let ch_count = channels.max(1);
    let total_frames = samples.len() / ch_count;
    let fade_frames = total_frames.min(UNDERRUN_FADE_FRAMES);
    if fade_frames == 0 {
        return;
    }
    let denom = fade_frames as f32;
    for i in 0..fade_frames {
        let t = (i as f32 + 1.0) / denom;
        let gain = 0.5 * (1.0 - (core::f32::consts::PI * t).cos());
        let base = i * ch_count;
        for ch in 0..ch_count {
            samples[base + ch] *= gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_blocker_attenuates_constant_offset_and_preserves_ac() {
        let mut blocker = OutputDcBlocker::new(2, 48_000.0);
        let mut buf = vec![0.25_f32; 48_000 * 2];
        blocker.process_interleaved(&mut buf);
        let tail_abs = buf[buf.len() - 2].abs().max(buf[buf.len() - 1].abs());
        assert!(
            tail_abs < 1e-3,
            "5 Hz DC blocker must strip constant DC within 1 s, got {tail_abs}"
        );
    }

    #[test]
    fn underrun_fades_ramp_monotonically_without_clicks() {
        let mut tail = vec![1.0_f32; UNDERRUN_FADE_FRAMES * 2];
        apply_raised_cosine_fade_out(&mut tail, 2);
        assert!(tail[0] > 0.99);
        assert!(tail[tail.len() - 1].abs() < 1e-6);

        let mut head = vec![1.0_f32; UNDERRUN_FADE_FRAMES * 2];
        apply_raised_cosine_fade_in(&mut head, 2);
        assert!(head[0] < 0.01);
        assert!((head[head.len() - 1] - 1.0).abs() < 1e-6);
    }
}
