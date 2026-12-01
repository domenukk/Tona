use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext};

/// Mid/Side processing mode.
///
/// Controls whether the node encodes stereo to M/S, decodes M/S to stereo,
/// or performs a combined encode → gain → decode pass.
const MODE_ENCODE: i32 = 0;
const MODE_DECODE: i32 = 1;
const MODE_PROCESS: i32 = 2;

/// A stereo mid/side processing node for mastering workflows.
///
/// Provides three modes of operation:
/// - **Encode** (mode=0): Converts L/R stereo to Mid/Side signals.
/// - **Decode** (mode=1): Converts Mid/Side signals back to L/R stereo.
/// - **Process** (mode=2): Encode → apply mid/side gains + width → decode,
///   all in one pass.
///
/// # Mid/Side Mathematics
///
/// - Encode: `M = (L + R) × 0.5`, `S = (L − R) × 0.5`
/// - Decode: `L = M + S`, `R = M − S`
/// - Width: Scales the side signal by the `width` parameter.
///   - `0.0` = mono (side zeroed)
///   - `1.0` = normal stereo
///   - `2.0` = extra wide
///
/// No allocations occur during `process()`. Works in `no_std` environments.
#[audio_node]
#[node(name = "Mid/Side", doc = "docs/modules/mid_side.md")]
#[inputs(
    left(Audio, required, doc = "Left channel input"),
    right(Audio, required, doc = "Right channel input"),
    mid_gain(Control, default = 1.0, min = 0.0, max = 2.0, doc = "Mid channel gain"),
    side_gain(
        Control,
        default = 1.0,
        min = 0.0,
        max = 2.0,
        doc = "Side channel gain"
    ),
    width(
        Control,
        default = 1.0,
        min = 0.0,
        max = 2.0,
        doc = "Stereo width (0=mono, 1=normal, 2=wide)"
    ),
    mode(
        Control,
        default = 2.0,
        min = 0.0,
        max = 2.0,
        doc = "Mode (0=Encode, 1=Decode, 2=Process)"
    )
)]
#[outputs(
    left_out(Audio, required, doc = "Left / Mid output"),
    right_out(Audio, required, doc = "Right / Side output")
)]
#[derive(Debug, Clone)]
pub struct MidSideNode {
    /// Cached mode value.
    pub mode: f32,
    /// Cached mid gain.
    pub mid_gain: f32,
    /// Cached side gain.
    pub side_gain: f32,
    /// Cached stereo width.
    pub width: f32,
    pub smoothed_mid_gain: f32,
    pub smoothed_side_gain: f32,
    pub smoothed_width: f32,
    pub smoother_initialized: bool,
}

impl Default for MidSideNode {
    fn default() -> Self {
        Self {
            mode: 2.0,
            mid_gain: 1.0,
            side_gain: 1.0,
            width: 1.0,
            smoothed_mid_gain: 1.0,
            smoothed_side_gain: 1.0,
            smoothed_width: 1.0,
            smoother_initialized: false,
        }
    }
}

impl MidSideNode {
    pub const fn reset_impl(&mut self) {
        self.smoother_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: MidSideNodeInputs,
        outputs: &mut MidSideNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        self.mode = inputs.mode.base();
        self.mid_gain = inputs.mid_gain.base();
        self.side_gain = inputs.side_gain.base();
        self.width = inputs.width.base();

        let mode = self.mode as i32;
        let target_mid_gain = self.mid_gain;
        let target_side_gain = self.side_gain;
        let target_width = self.width;
        if !self.smoother_initialized {
            self.smoothed_mid_gain = target_mid_gain;
            self.smoothed_side_gain = target_side_gain;
            self.smoothed_width = target_width;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 0.025_f32;

        let has_explicit_right = inputs.right.is_some();
        let left_buf = if let Some(b) = inputs.left {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, 1)
        };
        let right_buf = if let Some(b) = inputs.right {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, 1)
        };

        let mut out_left = pool.get_audio_buffer(frames, 1);
        let mut out_right = pool.get_audio_buffer(frames, 1);

        if frames == 0 {
            outputs.set_left_out(out_left, pool);
            outputs.set_right_out(out_right, pool);
            pool.return_audio_buffer(left_buf);
            pool.return_audio_buffer(right_buf);
            return;
        }

        let l_ch = left_buf.channels().max(1);
        let r_ch = right_buf.channels().max(1);
        let l_gain = left_buf.gain();
        let r_gain = right_buf.gain();
        let l_raw = left_buf.as_raw();
        let r_raw = right_buf.as_raw();
        let ol_raw = out_left.as_raw_mut();
        let or_raw = out_right.as_raw_mut();

        let l_frames = l_raw.len() / l_ch;
        let r_frames = r_raw.len() / r_ch;
        let actual_frames = if !has_explicit_right && l_ch >= 2 {
            frames.min(l_frames)
        } else {
            frames.min(l_frames).min(r_frames)
        };
        if actual_frames < frames {
            ol_raw[actual_frames..frames].fill(0.0);
            or_raw[actual_frames..frames].fill(0.0);
        }

        let read_lr = |i: usize| -> (f32, f32) {
            if !has_explicit_right && l_ch >= 2 {
                (l_raw[i * l_ch] * l_gain, l_raw[i * l_ch + 1] * l_gain)
            } else {
                (l_raw[i * l_ch] * l_gain, r_raw[i * r_ch] * r_gain)
            }
        };

        match mode {
            MODE_ENCODE => {
                // L/R → M/S
                for i in 0..actual_frames {
                    let (l, r) = read_lr(i);
                    ol_raw[i] = f32::midpoint(l, r); // Mid
                    or_raw[i] = (l - r) * 0.5; // Side
                }
            }
            MODE_DECODE => {
                // M/S → L/R  (inputs are mid/side)
                for i in 0..actual_frames {
                    let (m, s) = read_lr(i);
                    ol_raw[i] = m + s; // Left
                    or_raw[i] = m - s; // Right
                }
            }
            MODE_PROCESS => {
                // Encode → apply gains & width → decode
                for i in 0..actual_frames {
                    self.smoothed_mid_gain +=
                        smooth_alpha * (target_mid_gain - self.smoothed_mid_gain);
                    self.smoothed_side_gain +=
                        smooth_alpha * (target_side_gain - self.smoothed_side_gain);
                    self.smoothed_width += smooth_alpha * (target_width - self.smoothed_width);
                    let mid_gain = self.smoothed_mid_gain;
                    let side_gain = self.smoothed_side_gain;
                    let width = self.smoothed_width;
                    let (l, r) = read_lr(i);

                    // Encode
                    let mid = f32::midpoint(l, r);
                    let side = (l - r) * 0.5;

                    // Apply gains and width
                    let mid_processed = mid * mid_gain;
                    let side_processed = side * side_gain * width;

                    // Decode back to L/R
                    ol_raw[i] = mid_processed + side_processed;
                    or_raw[i] = mid_processed - side_processed;
                }
            }
            _ => {
                // Default: pass through
                for i in 0..actual_frames {
                    let (l, r) = read_lr(i);
                    ol_raw[i] = l;
                    or_raw[i] = r;
                }
            }
        }

        pool.return_audio_buffer(left_buf);
        pool.return_audio_buffer(right_buf);
        outputs.set_left_out(out_left, pool);
        outputs.set_right_out(out_right, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    /// Helper: run the mid/side node with given L/R input and parameters.
    fn run_mid_side(
        left: &[f32],
        right: &[f32],
        mid_gain: f32,
        side_gain: f32,
        width: f32,
        mode: f32,
    ) -> (Vec<f32>, Vec<f32>) {
        let frames = left.len();
        let mut node = MidSideNode::default();
        let mut pool = AudioBufferPool::new();
        pool.set_expansion_policy(true);
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let mut l_buf = pool.get_audio_buffer(frames, 1);
        l_buf.as_raw_mut()[..frames].copy_from_slice(left);

        let mut r_buf = pool.get_audio_buffer(frames, 1);
        r_buf.as_raw_mut()[..frames].copy_from_slice(right);

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(l_buf),
            DataValue::Audio(r_buf),
            DataValue::Control(mid_gain),
            DataValue::Control(side_gain),
            DataValue::Control(width),
            DataValue::Control(mode),
        ]);

        let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);

        let out_left = match out.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw()[..frames].to_vec(),
            _ => panic!("Expected left audio output"),
        };
        let out_right = match out.get(1) {
            Some(DataValue::Audio(b)) => b.as_raw()[..frames].to_vec(),
            _ => panic!("Expected right audio output"),
        };

        (out_left, out_right)
    }

    /// A mono signal (L == R) should produce zero side channel when encoded.
    #[test]
    fn test_mono_signal_zero_side() {
        let signal = [0.5, -0.3, 0.7, 0.0];
        let (mid, side) = run_mid_side(&signal, &signal, 1.0, 1.0, 1.0, 0.0); // encode

        for (i, &s) in side.iter().enumerate() {
            assert!(
                s.abs() < 1e-6,
                "Side channel should be zero for mono signal at sample {i}: got {s}"
            );
        }
        // Mid should be the original signal
        for (i, (&m, &orig)) in mid.iter().zip(signal.iter()).enumerate() {
            assert!(
                (m - orig).abs() < 1e-6,
                "Mid should equal input for mono at sample {i}: got {m}, expected {orig}"
            );
        }
    }

    /// A hard-panned left signal should have equal magnitude mid and side.
    #[test]
    fn test_hard_panned_equal_mid_side() {
        let left = [1.0, 1.0, 1.0, 1.0];
        let right = [0.0, 0.0, 0.0, 0.0];
        let (mid, side) = run_mid_side(&left, &right, 1.0, 1.0, 1.0, 0.0); // encode

        for i in 0..left.len() {
            assert!(
                (mid[i] - 0.5).abs() < 1e-6,
                "Mid should be 0.5 for hard-panned left at sample {i}: got {}",
                mid[i]
            );
            assert!(
                (side[i] - 0.5).abs() < 1e-6,
                "Side should be 0.5 for hard-panned left at sample {i}: got {}",
                side[i]
            );
        }
    }

    /// Encode then decode should reconstruct the original signal.
    #[test]
    fn test_encode_decode_roundtrip() {
        let left = [0.3, -0.5, 0.8, 0.0];
        let right = [0.7, 0.2, -0.1, 0.4];

        // Encode L/R → M/S
        let (mid, side) = run_mid_side(&left, &right, 1.0, 1.0, 1.0, 0.0);

        // Decode M/S → L/R
        let (rec_left, rec_right) = run_mid_side(&mid, &side, 1.0, 1.0, 1.0, 1.0);

        for i in 0..left.len() {
            assert!(
                (rec_left[i] - left[i]).abs() < 1e-5,
                "Left roundtrip mismatch at {i}: got {}, expected {}",
                rec_left[i],
                left[i]
            );
            assert!(
                (rec_right[i] - right[i]).abs() < 1e-5,
                "Right roundtrip mismatch at {i}: got {}, expected {}",
                rec_right[i],
                right[i]
            );
        }
    }

    /// Width=0 in process mode should produce a mono signal (L == R).
    #[test]
    fn test_width_zero_produces_mono() {
        let left = [0.8, -0.3, 0.5, 0.0];
        let right = [-0.2, 0.6, 0.1, 0.9];

        let (out_l, out_r) = run_mid_side(&left, &right, 1.0, 1.0, 0.0, 2.0); // process, width=0

        for i in 0..left.len() {
            assert!(
                (out_l[i] - out_r[i]).abs() < 1e-6,
                "Width=0 should produce mono at sample {i}: L={}, R={}",
                out_l[i],
                out_r[i]
            );
        }
    }

    /// Width=1, gains=1 in process mode should reconstruct the original signal.
    #[test]
    fn test_process_unity_preserves_signal() {
        let left = [0.3, -0.5, 0.8, 0.0];
        let right = [0.7, 0.2, -0.1, 0.4];

        let (out_l, out_r) = run_mid_side(&left, &right, 1.0, 1.0, 1.0, 2.0);

        for i in 0..left.len() {
            assert!(
                (out_l[i] - left[i]).abs() < 1e-5,
                "Process unity left mismatch at {i}: got {}, expected {}",
                out_l[i],
                left[i]
            );
            assert!(
                (out_r[i] - right[i]).abs() < 1e-5,
                "Process unity right mismatch at {i}: got {}, expected {}",
                out_r[i],
                right[i]
            );
        }
    }

    /// Mid gain of 0 in process mode should cancel the mid channel.
    #[test]
    fn test_mid_gain_zero_cancels_mid() {
        let signal = [1.0, 1.0, 1.0, 1.0];
        // Mono signal: mid = signal, side = 0
        // With mid_gain=0, output should be silence
        let (out_l, out_r) = run_mid_side(&signal, &signal, 0.0, 1.0, 1.0, 2.0);

        for i in 0..signal.len() {
            assert!(
                out_l[i].abs() < 1e-6,
                "Mid gain 0 should silence mono signal at sample {i}: L={}",
                out_l[i]
            );
            assert!(
                out_r[i].abs() < 1e-6,
                "Mid gain 0 should silence mono signal at sample {i}: R={}",
                out_r[i]
            );
        }
    }

    /// Width=2 should widen the stereo image (side is scaled by 2).
    #[test]
    fn test_width_two_widens_stereo() {
        let left = [1.0, 1.0];
        let right = [0.0, 0.0];
        // mid=0.5, side=0.5; width=2 → side_out=1.0 → L=1.5, R=-0.5
        let (out_l, out_r) = run_mid_side(&left, &right, 1.0, 1.0, 2.0, 2.0);

        for i in 0..left.len() {
            assert!(
                (out_l[i] - 1.5).abs() < 1e-5,
                "Width=2 left at {i}: got {}, expected 1.5",
                out_l[i]
            );
            assert!(
                (out_r[i] - (-0.5)).abs() < 1e-5,
                "Width=2 right at {i}: got {}, expected -0.5",
                out_r[i]
            );
        }
    }

    /// Zero-frame processing should not panic.
    #[test]
    fn test_zero_frames_no_panic() {
        let mut node = MidSideNode::default();
        let mut pool = AudioBufferPool::new();
        pool.set_expansion_policy(true);
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(pool.get_audio_buffer(0, 1)),
            DataValue::Audio(pool.get_audio_buffer(0, 1)),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(2.0),
        ]);

        let out = node.process_buffer(input_batch, 0, &mut pool, &ctx);
        assert_eq!(out.len(), 2);
    }
}
