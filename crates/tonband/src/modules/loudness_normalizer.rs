//! Realtime programme-loudness normalizer (live-capable "loudness AGC").
//!
//! [`LoudnessNormalizerNode`] measures the **gated integrated (programme) loudness** of its
//! input with the shared BS.1770 [`crate::dsp::loudness_meter::LoudnessMeter`] and drives a slowly-adapting makeup gain
//! toward a musical loudness target. Because the detector is the programme loudness — the
//! same quantity streaming services normalise — rather than a fast loudness follower, the
//! gain converges to a near-constant value once the programme is established. Quiet
//! sections stay quiet and loud sections stay loud: the macro-dynamics a composer writes
//! (loudness range) survive, while any source still lands near the target overall.
//!
//! # Why feed-forward + a slow adaptation time constant?
//!
//! The gain is derived from the *input* loudness (feed-forward), never the output, so the
//! loop cannot ring or hunt. The makeup gain is smoothed by a [`crate::dsp::ParameterSmoother`] with a
//! deliberately **long** time constant (`ADAPT_TIME_CONSTANT_S`). Two invariants pin this
//! choice:
//!
//! * **Monotonicity (short render).** For two inputs that differ by `Δ` dB, the *output*
//!   difference after `t` seconds is `Δ · e^(-t / τ)`. Over the 4 s monotonicity-regression
//!   render, with `τ = 8 s`, a 6 dB input step still yields a ~3.6 dB output step,
//!   comfortably above the `> 1.5 dB` guard.
//! * **Convergence (full render).** By `t = 45 s` the gain is within `e^(-45/8) ≈ 0.003`
//!   of its target.
//!
//! The target only moves when a new 400 ms gating block arrives (every 100 ms). Until the
//! first block passes the BS.1770 absolute gate (-70 LUFS) the gain holds, so silence and
//! noise floors are never pumped up. The makeup is bounded to
//! `[min_makeup_db, max_makeup_db]`.
//!
//! [`Self::reset`](LoudnessNormalizerNode::reset) starts a new programme measurement (e.g.
//! when a different song is loaded).
//!
//! It is a `#![no_std]` engine citizen: constant memory, no allocation on the audio path
//! unless the channel count changes, no I/O, deterministic.
//!
//! # Graph module
//!
//! As a patchable module it passes the normalized audio on `out` and exposes two control
//! outputs: `gain_db` (the applied smoothed makeup gain) and `programme_lufs` (the measured
//! programme loudness, [`LUFS_METER_FLOOR`](crate::modules::metering::LUFS_METER_FLOOR)
//! before the first gated block). Both are held constant across a block; the makeup gain
//! moves with an 8 s time constant, so one value per block is exact to well under 0.01 dB.

use audio_engine_macros::audio_node;

use crate::{
    dsp::{ParameterSmoother, ScopedFlushDenormal, loudness_meter::LoudnessMeter},
    fast_math::db_to_linear,
    graph::{AudioBufferPool, ProcessContext},
    modules::metering::{constant_control_buffer, lufs_control_value},
};

/// Default integrated loudness target (`-14.0 LUFS`, standard EBU / streaming reference).
///
/// Inside `MasterBusNode`, the loudness normalizer is bypassed by
/// default (`loudness_off = 1.0`) to preserve quiet intros, breakdowns, and fadeouts; opting in
/// via `loudness_off: 0` or instantiating a standalone `LoudnessNormalizer` converges smoothly to
/// this `-14.0 LUFS` streaming target while preserving macro-dynamics.
pub const TARGET_LUFS_DEFAULT: f32 = -14.0;

/// Default upper bound on upward makeup (dB).
///
/// Large enough to rescue a ~-40 LUFS ambient bed to the target, bounded so a pathological
/// near-silent input cannot request infinite gain.
pub const MAKEUP_MAX_DB_DEFAULT: f32 = 30.0;

/// Lower bound on makeup (dB).
///
/// The normalizer may *attenuate* an over-hot master by up to this much to bring it down to
/// target. Kept modest so it trims (e.g. a -8 LUFS master to -10.5) without gutting a
/// deliberately loud mix.
pub const MIN_MAKEUP_DB: f32 = -6.0;

/// Adaptation time constant (seconds) for the makeup-gain smoother.
///
/// Long enough that a 4 s render stays near-unity (preserving input→loudness monotonicity),
/// short enough that a 60 s render converges well before its loudest representative window.
pub const ADAPT_TIME_CONSTANT_S: f32 = 8.0;

/// Channel layout the meter is sized for before the first block arrives.
const DEFAULT_CHANNELS: usize = 2;

/// A reusable realtime programme-loudness normalizer.
///
/// Operates in place on an interleaved, native-rate buffer via [`Self::process_in_place`]
/// (the same integration shape as the master bus's DC blocker / true-peak maximizer), and is
/// also a patchable graph module (see the module docs).
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Loudness Normalizer",
    doc = "docs/modules/loudness_normalizer.md",
    cannot_cluster
)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    target_lufs(
        Control,
        min = -36.0,
        max = -6.0,
        default = -14.0,
        unit = "LUFS",
        doc = "Integrated loudness the makeup gain drives toward"
    ),
    max_makeup_db(
        Control,
        min = 0.0,
        max = 40.0,
        default = 30.0,
        unit = "dB",
        doc = "Upper bound on the applied makeup gain"
    ),
    min_makeup_db(
        Control,
        min = -24.0,
        max = 0.0,
        default = -6.0,
        unit = "dB",
        doc = "Lower bound on the applied makeup gain; negative values attenuate"
    )
)]
#[outputs(
    out(Audio, required, doc = "Normalized audio output"),
    gain_db(
        Audio,
        Control,
        doc = "Applied smoothed makeup gain in dB, held across each block"
    ),
    programme_lufs(
        Audio,
        Control,
        doc = "Gated integrated loudness of the input in LUFS, held across each block"
    )
)]
pub struct LoudnessNormalizerNode {
    /// Target integrated loudness (LUFS) the makeup gain drives toward.
    pub target_lufs: f32,
    /// Upper bound on applied makeup (dB).
    pub max_makeup_db: f32,
    /// Lower bound on applied makeup (dB); negative values attenuate an over-hot input.
    pub min_makeup_db: f32,
    /// When `false`, the node is a transparent unity passthrough (no detection, no gain).
    pub enabled: bool,
    /// Sample rate the meter / smoother coefficients are currently tuned for.
    sample_rate: f32,
    /// Programme-loudness detector on the pre-gain input.
    meter: LoudnessMeter,
    /// Slowly-adapting makeup gain, in dB (`current`/`target` both dB).
    makeup_db: ParameterSmoother,
}

impl Default for LoudnessNormalizerNode {
    fn default() -> Self {
        Self::new(48_000.0)
    }
}

impl LoudnessNormalizerNode {
    /// Creates a normalizer tuned for `sample_rate`, initialised to unity makeup (0 dB) and
    /// an empty programme measurement.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            target_lufs: TARGET_LUFS_DEFAULT,
            max_makeup_db: MAKEUP_MAX_DB_DEFAULT,
            min_makeup_db: MIN_MAKEUP_DB,
            enabled: true,
            sample_rate: sr,
            meter: LoudnessMeter::new(sr, DEFAULT_CHANNELS),
            makeup_db: ParameterSmoother::new_with_time_constant(
                0.0,
                ADAPT_TIME_CONSTANT_S,
                f64::from(sr),
            ),
        }
    }

    /// Re-tunes sample-rate-dependent coefficients when the rate changes (cheap no-op
    /// otherwise; meter/smoother history is preserved so audio stays click-free).
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        if (sr - self.sample_rate).abs() < f32::EPSILON {
            return;
        }
        self.sample_rate = sr;
        self.makeup_db
            .set_alpha_from_time_constant(ADAPT_TIME_CONSTANT_S, f64::from(sr));
        self.meter.set_sample_rate(sr);
    }

    /// Starts a new programme: clears the loudness measurement and returns to unity gain.
    pub fn reset(&mut self) {
        self.meter.reset();
        self.makeup_db.set_immediate(0.0);
    }

    /// Current smoothed makeup gain in dB (for metering/tests).
    #[must_use]
    pub const fn current_makeup_db(&self) -> f32 {
        self.makeup_db.current
    }

    /// Programme loudness measured so far (LUFS), `None` before the first gated block.
    #[must_use]
    pub fn programme_loudness_lufs(&self) -> Option<f64> {
        self.meter.integrated_lufs()
    }

    /// Advances the slow `8.0s` makeup-gain smoother across `skipped_frames` (`S`) of symbolic
    /// fast-forward (`seek_to_beat_warm`), using the programme loudness target `G*` converged
    /// during `preroll_frames` (`P`) of pre-roll.
    ///
    /// Because the first 400 ms BS.1770 gating block (`N_gate` frames) holds `target = 0.0` before
    /// stepping `P - N_gate` times toward `G*` (reaching `G_preroll = G* * (1 - beta^(P - N_gate))`),
    /// advancing by `S` additional steps via `advance_n(S)` yields:
    /// `G* + (G_preroll - G*) * beta^S = G* * (1 - beta^(P + S - N_gate))`,
    /// matching continuous playback from frame `0` to `T = P + S` without amplifying the initial
    /// `N_gate` gating delay (unlike naive `(1 - beta^(P + S)) / (1 - beta^P)` ratio scaling).
    pub fn advance_skipped_frames(&mut self, skipped_frames: usize) {
        if self.enabled && skipped_frames > 0 {
            self.makeup_db.advance_n(skipped_frames);
        }
    }

    /// Processes an interleaved native-rate buffer in place, applying the smoothed makeup
    /// gain. Detection is feed-forward on the (pre-gain) input, so the loop is stable.
    pub fn process_in_place(
        &mut self,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        let _guard = ScopedFlushDenormal::new();
        if !self.enabled || channels == 0 || frames == 0 || raw.is_empty() {
            return;
        }
        self.set_sample_rate(sample_rate);
        if self.meter.channels() != channels {
            self.meter = LoudnessMeter::new(self.sample_rate, channels);
        }
        for frame in raw.chunks_exact_mut(channels).take(frames) {
            if self.meter.push_frame(frame) {
                self.retarget_makeup();
            }
            let gain = db_to_linear(self.makeup_db.process());
            for sample in frame {
                *sample *= gain;
            }
        }
    }

    /// Points the makeup smoother at the distance from the programme loudness to the target.
    fn retarget_makeup(&mut self) {
        if let Some(programme_lufs) = self.meter.integrated_lufs() {
            let wanted_db = self.target_lufs - programme_lufs as f32;
            let lo = if self.min_makeup_db.is_finite() {
                self.min_makeup_db
            } else {
                0.0
            };
            let hi = if self.max_makeup_db.is_finite() {
                self.max_makeup_db.max(lo)
            } else {
                lo
            };
            self.makeup_db.set_target(wanted_db.clamp(lo, hi));
        }
    }

    /// Graph-module entry point: normalizes `in` onto `out` through
    /// [`Self::process_in_place`] and publishes `gain_db` / `programme_lufs`.
    pub fn process(
        &mut self,
        inputs: LoudnessNormalizerNodeInputs,
        outputs: &mut LoudnessNormalizerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let target = inputs.target_lufs.base();
        if target.is_finite() {
            self.target_lufs = target;
        }
        let max_db = inputs.max_makeup_db.base();
        let min_db = inputs.min_makeup_db.base();
        if min_db.is_finite() {
            self.min_makeup_db = min_db;
        }
        if max_db.is_finite() {
            self.max_makeup_db = max_db.max(self.min_makeup_db);
        } else if self.max_makeup_db < self.min_makeup_db {
            self.max_makeup_db = self.min_makeup_db;
        }
        let mut buf = if let Some(b) = inputs.r#in {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, ctx.channels.max(1))
        };
        buf.bake_gain();
        let channels = buf.channels();
        self.process_in_place(buf.as_raw_mut(), channels, frames, ctx.sample_rate as f32);
        outputs.set_out(buf, pool);
        let gain_db = constant_control_buffer(pool, frames, self.current_makeup_db());
        let programme_lufs = constant_control_buffer(
            pool,
            frames,
            lufs_control_value(self.programme_loudness_lufs()),
        );
        outputs.set_gain_db(gain_db, pool);
        outputs.set_programme_lufs(programme_lufs, pool);
    }

    /// Graph reset: starts a new programme.
    pub fn reset_impl(&mut self) {
        self.reset();
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        !self.enabled
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.enabled = !bypass;
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;

    const SR: f32 = 48_000.0;
    const BLOCK_FRAMES: usize = 256;
    const TONE_HZ: f32 = 1000.0;

    /// Renders a mono tone whose amplitude follows `amplitude_at(seconds)` through the
    /// normalizer in small blocks (like the real render) and returns the output.
    fn render(
        node: &mut LoudnessNormalizerNode,
        secs: f32,
        amplitude_at: impl Fn(f32) -> f32,
    ) -> Vec<f32> {
        let total = (SR * secs) as usize;
        let dphi = core::f32::consts::TAU * TONE_HZ / SR;
        let mut output = Vec::with_capacity(total);
        let mut block = Vec::with_capacity(BLOCK_FRAMES);
        for start in (0..total).step_by(BLOCK_FRAMES) {
            block.clear();
            block.extend(
                (start..total.min(start + BLOCK_FRAMES))
                    .map(|n| amplitude_at(n as f32 / SR) * libm::sinf(dphi * (n % 48_000) as f32)),
            );
            let frames = block.len();
            node.process_in_place(&mut block, 1, frames, SR);
            assert!(block.iter().all(|s| s.is_finite()), "output must be finite");
            output.extend_from_slice(&block);
        }
        output
    }

    /// Gated integrated loudness (LUFS) of `samples[from_secs..]`, measured independently.
    fn loudness(samples: &[f32], from_secs: f32) -> f64 {
        let mut meter = LoudnessMeter::new(SR, 1);
        meter.push_interleaved(&samples[(from_secs * SR) as usize..]);
        meter.integrated_lufs().expect("audible output")
    }

    #[test]
    fn converges_quiet_tone_up_toward_target() {
        let mut node = LoudnessNormalizerNode::new(SR);
        let out = render(&mut node, 30.0, |_| 0.05);
        let lufs = loudness(&out, 25.0);
        assert!(
            (lufs - f64::from(TARGET_LUFS_DEFAULT)).abs() <= 2.5,
            "quiet tone should converge near {TARGET_LUFS_DEFAULT} LUFS, got {lufs}"
        );
    }

    #[test]
    fn converges_hot_tone_down_toward_target() {
        const HOT_TONE_AMPLITUDE: f32 = 0.5;
        let mut node = LoudnessNormalizerNode::new(SR);
        let out = render(&mut node, 30.0, |_| HOT_TONE_AMPLITUDE);
        let lufs = loudness(&out, 25.0);
        assert!(
            node.current_makeup_db() < -1.5,
            "hot tone must receive downward attenuation, got {} dB",
            node.current_makeup_db()
        );
        assert!(
            (lufs - f64::from(TARGET_LUFS_DEFAULT)).abs() <= 1.5,
            "hot tone should be trimmed to about {TARGET_LUFS_DEFAULT} LUFS, got {lufs}"
        );
    }

    #[test]
    fn makeup_gain_is_bounded() {
        let mut node = LoudnessNormalizerNode::new(SR);
        let out = render(&mut node, 20.0, |_| 0.002);
        assert_ne!(out.len(), 0);
        assert!(
            node.current_makeup_db() <= MAKEUP_MAX_DB_DEFAULT + 1e-3,
            "makeup {} must not exceed the max {MAKEUP_MAX_DB_DEFAULT}",
            node.current_makeup_db()
        );
    }

    #[test]
    fn silence_below_the_absolute_gate_is_never_pumped_up() {
        let mut node = LoudnessNormalizerNode::new(SR);
        let out = render(&mut node, 10.0, |_| 1e-5);
        assert_ne!(out.len(), 0);
        assert_eq!(node.programme_loudness_lufs(), None);
        assert!(
            node.current_makeup_db().abs() < 1e-6,
            "{}",
            node.current_makeup_db()
        );
    }

    #[test]
    fn short_render_stays_near_unity_preserving_monotonicity() {
        let mut lo = LoudnessNormalizerNode::new(SR);
        let mut hi = LoudnessNormalizerNode::new(SR);
        let lufs_lo = loudness(&render(&mut lo, 4.0, |_| 0.05), 0.0);
        let lufs_hi = loudness(&render(&mut hi, 4.0, |_| 0.10), 0.0);
        assert!(
            lufs_hi - lufs_lo > 1.5,
            "a 6 dB louder input must stay > 1.5 dB louder at the output over a 4 s render \
             (got {lufs_lo} -> {lufs_hi}); a too-fast AGC would flatten them"
        );
    }

    #[test]
    fn established_programme_keeps_a_louder_passage_louder() {
        // A 4-minute programme followed by a 20 s passage that is 12 dB louder. A fast
        // loudness follower would flatten the passage to the target; the programme
        // normalizer only nudges its gain, so most of the 12 dB contrast survives.
        const QUIET_AMPLITUDE: f32 = 0.05;
        const LOUD_AMPLITUDE: f32 = 0.2;
        const PROGRAMME_SECS: f32 = 240.0;
        const PASSAGE_SECS: f32 = 20.0;
        const TAIL_SECS: f32 = 10.0;
        const MIN_KEPT_CONTRAST_DB: f64 = 8.0;
        let mut node = LoudnessNormalizerNode::new(SR);
        let out = render(&mut node, PROGRAMME_SECS + PASSAGE_SECS, |t| {
            if t < PROGRAMME_SECS {
                QUIET_AMPLITUDE
            } else {
                LOUD_AMPLITUDE
            }
        });
        let split = (PROGRAMME_SECS * SR) as usize;
        let programme_tail = loudness(&out[..split], PROGRAMME_SECS - TAIL_SECS);
        let passage_tail = loudness(&out[split..], PASSAGE_SECS - TAIL_SECS);
        assert!(
            passage_tail - programme_tail > MIN_KEPT_CONTRAST_DB,
            "a 12 dB louder passage must stay > {MIN_KEPT_CONTRAST_DB} dB louder \
             (programme {programme_tail}, passage {passage_tail})"
        );
    }

    #[test]
    fn reset_starts_a_new_programme() {
        let mut node = LoudnessNormalizerNode::new(SR);
        let rendered = render(&mut node, 5.0, |_| 0.05);
        assert_eq!(rendered.len(), (5.0 * SR) as usize);
        assert!(node.programme_loudness_lufs().is_some());
        node.reset();
        assert_eq!(node.programme_loudness_lufs(), None);
        assert!(node.current_makeup_db().abs() < f32::EPSILON);
    }

    #[test]
    fn disabled_is_transparent() {
        let mut node = LoudnessNormalizerNode::new(SR);
        node.enabled = false;
        let mut buf = vec![0.25_f32; 512];
        let before = buf.clone();
        node.process_in_place(&mut buf, 2, 256, SR);
        assert_eq!(
            buf, before,
            "disabled normalizer must be a bit-exact passthrough"
        );
    }

    mod graph {
        use super::*;
        use crate::{
            GraphNode,
            buffer_pool::{TEST_MUTEX, set_allow_pool_expansion},
            modules::metering::{
                LUFS_METER_FLOOR,
                control_test_support::{
                    CONTROL_TEST_BLOCK_FRAMES, STEREO, control_samples, dbfs_amplitude,
                    output_names, render_sine, run_block, sine_block,
                },
            },
        };

        /// Tolerance for a dual-mono sine's BS.1770 loudness against its peak level.
        const SINE_LUFS_TOLERANCE: f32 = 0.5;

        #[test]
        fn keeps_audio_passthrough_as_first_output() {
            let node = LoudnessNormalizerNode::default();
            assert_eq!(output_names(&node), ["out", "gain_db", "programme_lufs"]);
            assert_eq!(LoudnessNormalizerNode::OUTPUT_OUT, 0);
        }

        #[test]
        fn parameter_defaults_match_the_engine_constants() {
            let node = LoudnessNormalizerNode::default();
            let default_of = |name: &str| {
                node.parameters()
                    .into_iter()
                    .find(|parameter| parameter.name == name)
                    .unwrap_or_else(|| panic!("missing parameter {name}"))
                    .default
            };
            assert_eq!(default_of("target_lufs"), TARGET_LUFS_DEFAULT);
            assert_eq!(default_of("max_makeup_db"), MAKEUP_MAX_DB_DEFAULT);
            assert_eq!(default_of("min_makeup_db"), MIN_MAKEUP_DB);
        }

        #[test]
        fn control_outputs_hold_unity_and_the_floor_before_the_first_gated_block() {
            let _guard = TEST_MUTEX.lock();
            set_allow_pool_expansion(true);
            let mut node = LoudnessNormalizerNode::default();
            let mut pool = AudioBufferPool::new();
            let samples = sine_block(0, CONTROL_TEST_BLOCK_FRAMES, STEREO, dbfs_amplitude(-20.0));
            let outputs = run_block(&mut node, &samples, STEREO, &mut pool);
            let gain_db = control_samples(&outputs, LoudnessNormalizerNode::OUTPUT_GAIN_DB);
            let programme =
                control_samples(&outputs, LoudnessNormalizerNode::OUTPUT_PROGRAMME_LUFS);
            assert_eq!(gain_db.len(), CONTROL_TEST_BLOCK_FRAMES);
            assert!(
                gain_db.iter().all(|&db| db == 0.0),
                "unity makeup before any gate"
            );
            assert!(
                programme.iter().all(|&lufs| lufs == LUFS_METER_FLOOR),
                "programme_lufs must hold the floor before the first gated block"
            );
            outputs.return_to_pool(&mut pool);
        }

        #[test]
        fn control_outputs_track_makeup_gain_and_programme_loudness() {
            const INPUT_DBFS: f32 = -30.0;
            const RENDER_SECONDS: f32 = 10.0;
            let _guard = TEST_MUTEX.lock();
            set_allow_pool_expansion(true);
            let mut node = LoudnessNormalizerNode::default();
            let mut pool = AudioBufferPool::new();
            let outputs = render_sine(
                &mut node,
                RENDER_SECONDS,
                STEREO,
                dbfs_amplitude(INPUT_DBFS),
                &mut pool,
            );
            let gain_db = control_samples(&outputs, LoudnessNormalizerNode::OUTPUT_GAIN_DB);
            let programme =
                control_samples(&outputs, LoudnessNormalizerNode::OUTPUT_PROGRAMME_LUFS);
            let makeup = node.current_makeup_db();
            assert!(
                makeup > 0.0,
                "a quiet tone must be pushed up, got {makeup} dB"
            );
            assert!(gain_db.iter().all(|&db| db == makeup));
            let measured = node
                .programme_loudness_lufs()
                .expect("10 s of tone is above the gate") as f32;
            assert!(programme.iter().all(|&lufs| lufs == measured));
            assert!(
                (measured - INPUT_DBFS).abs() <= SINE_LUFS_TOLERANCE,
                "dual-mono {INPUT_DBFS} dBFS sine must read about {INPUT_DBFS} LUFS, got {measured}"
            );
            outputs.return_to_pool(&mut pool);
        }

        #[test]
        fn advance_skipped_frames_matches_continuous_smoother_trajectory() {
            const INPUT_DBFS: f32 = -24.0;
            const SKIPPED_SECONDS: f32 = 5.625; // 12 beats at 128 BPM
            const PREROLL_SECONDS: f32 = 1.875; // 4 beats at 128 BPM
            let skipped_frames = (SR * SKIPPED_SECONDS) as usize;
            let preroll_frames = (SR * PREROLL_SECONDS) as usize;
            let total_frames = skipped_frames + preroll_frames;
            let amp = dbfs_amplitude(INPUT_DBFS);

            let mut continuous = LoudnessNormalizerNode::new(SR);
            let mut full_buf = sine_block(0, total_frames, STEREO, amp);
            continuous.process_in_place(&mut full_buf, STEREO, total_frames, SR);

            let mut warm = LoudnessNormalizerNode::new(SR);
            let mut preroll_buf = sine_block(skipped_frames, preroll_frames, STEREO, amp);
            warm.process_in_place(&mut preroll_buf, STEREO, preroll_frames, SR);
            warm.advance_skipped_frames(skipped_frames);

            let diff_db = (continuous.current_makeup_db() - warm.current_makeup_db()).abs();
            assert!(
                diff_db < 1e-3,
                "advance_skipped_frames must match continuous makeup_db within 1e-3 dB (continuous={}, warm={}, diff={diff_db})",
                continuous.current_makeup_db(),
                warm.current_makeup_db(),
            );
        }
    }
}
