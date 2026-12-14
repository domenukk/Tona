pub mod fir_linear_phase;
pub mod polyphase_iir;
pub mod streaming_resampler;

pub use fir_linear_phase::{
    FIR_HALFBAND_ODD_TAPS, LinearPhaseFirDownsampler, LinearPhaseFirUpsampler,
};
pub use polyphase_iir::{
    HIIR_2X_CAUER4_COEFFS_A0, HIIR_2X_CAUER4_COEFFS_A1, HIIR_2X_STAGE_COEFFS_A0,
    HIIR_2X_STAGE_COEFFS_A1, PolyphaseIirDownsampler, PolyphaseIirUpsampler,
};
use serde::{Deserialize, Serialize};
pub use streaming_resampler::{
    SINC_PHASES, SINC_POINTS, SINC_TABLE, SincInterpolator, StreamingLinearResampler,
    offline_resample, offline_resample_interleaved,
};

/// Maximum base-rate frame chunk size for zero-allocation stack oversampling.
pub const MAX_OVERSAMPLE_BLOCK_FRAMES: usize = 512;

/// Phase response mode for multi-stage half-band oversampling.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OversampleMode {
    /// Minimum-phase 2-branch parallel allpass polyphase IIR (HIIR) cascade (`> 95 dB` rejection, low latency).
    #[default]
    MinimumPhaseIir = 0,
    /// Symmetric linear-phase half-band FIR cascade (exact constant group delay for parallel phase-nulling PDC).
    LinearPhaseFir = 1,
}

impl OversampleMode {
    /// Converts an integer or control value (`0` or `1`) into an [`OversampleMode`].
    #[inline]
    #[must_use]
    pub const fn from_u8(val: u8) -> Self {
        match val {
            1 => Self::LinearPhaseFir,
            _ => Self::MinimumPhaseIir,
        }
    }

    /// Returns the integer group-delay latency in base-rate samples for the given oversampling factor (`1, 2, 4, 8`).
    #[inline]
    #[must_use]
    pub const fn latency_samples(self, factor: usize) -> u32 {
        match (self, factor) {
            (Self::MinimumPhaseIir, 2) => 2,
            (Self::MinimumPhaseIir, 4) => 3,
            (Self::MinimumPhaseIir, 8) => 4,
            (Self::LinearPhaseFir, 2) => 8,
            (Self::LinearPhaseFir, 4) => 12,
            (Self::LinearPhaseFir, 8) => 14,
            _ => 0,
        }
    }
}

/// A 2x half-band Upsampler supporting both minimum-phase polyphase allpass IIR and linear-phase FIR modes.
#[derive(Debug, Clone, Copy)]
pub struct Upsampler {
    iir: PolyphaseIirUpsampler,
    fir: LinearPhaseFirUpsampler,
    mode: OversampleMode,
}

impl Default for Upsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Upsampler {
    /// Creates a new 2x `Upsampler` defaulting to [`OversampleMode::MinimumPhaseIir`].
    #[must_use]
    pub const fn new() -> Self {
        Self::new_with_mode(OversampleMode::MinimumPhaseIir)
    }

    /// Creates a new 2x `Upsampler` with the specified [`OversampleMode`].
    #[must_use]
    pub const fn new_with_mode(mode: OversampleMode) -> Self {
        Self {
            iir: PolyphaseIirUpsampler::new(),
            fir: LinearPhaseFirUpsampler::new(),
            mode,
        }
    }

    /// Returns the active [`OversampleMode`].
    #[inline]
    #[must_use]
    pub const fn mode(&self) -> OversampleMode {
        self.mode
    }

    /// Sets the [`OversampleMode`], resetting filter state if the mode changes.
    #[inline]
    pub fn set_mode(&mut self, mode: OversampleMode) {
        if self.mode != mode {
            self.mode = mode;
            self.reset();
        }
    }

    /// Resets the internal filter history to silence.
    #[inline]
    pub const fn reset(&mut self) {
        self.iir.reset();
        self.fir.reset();
    }

    /// Primes internal filter states to exact algebraic DC steady state `dc`.
    #[inline]
    pub fn prime_dc(&mut self, dc: f32) {
        self.iir.prime_dc(dc);
        self.fir.prime_dc(dc);
    }

    /// Returns the `(branch_a0, branch_a1)` allpass states of the underlying [`PolyphaseIirUpsampler`].
    #[inline]
    #[must_use]
    pub const fn iir_states(&self) -> ([f32; 4], [f32; 4]) {
        self.iir.states()
    }

    /// Stores updated `(branch_a0, branch_a1)` allpass states into the underlying [`PolyphaseIirUpsampler`]
    /// and flushes subnormals.
    #[inline]
    pub fn set_iir_states(&mut self, state_a0: [f32; 4], state_a1: [f32; 4]) {
        self.iir = PolyphaseIirUpsampler::from_states(state_a0, state_a1);
        self.iir.flush_denormals();
    }

    /// Upsamples a single input sample into two 2x-rate samples `(even, odd)`.
    #[inline(always)]
    pub fn process_sample(&mut self, sample: f32) -> (f32, f32) {
        match self.mode {
            OversampleMode::MinimumPhaseIir => self.iir.process_sample(sample),
            OversampleMode::LinearPhaseFir => self.fir.process_sample(sample),
        }
    }

    /// Process a block of samples (`input` length: `N`, `output` length: `2 * N`).
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        match self.mode {
            OversampleMode::MinimumPhaseIir => self.iir.process_block(input, output),
            OversampleMode::LinearPhaseFir => self.fir.process_block(input, output),
        }
    }

    /// Upsamples an interleaved stereo block (`2 * frames` floats) directly into `output` (`4 * frames` floats)
    /// when both channels use [`OversampleMode::MinimumPhaseIir`]. Returns `true` if handled directly.
    #[inline]
    pub fn try_process_stereo_interleaved(
        up_l: &mut Self,
        up_r: &mut Self,
        input: &[f32],
        output: &mut [f32],
        frames: usize,
    ) -> bool {
        if up_l.mode == OversampleMode::MinimumPhaseIir
            && up_r.mode == OversampleMode::MinimumPhaseIir
        {
            PolyphaseIirUpsampler::process_stereo_interleaved(
                &mut up_l.iir,
                &mut up_r.iir,
                input,
                output,
                frames,
            );
            true
        } else {
            false
        }
    }
}

/// A 2x half-band Downsampler supporting both minimum-phase polyphase allpass IIR and linear-phase FIR modes.
#[derive(Debug, Clone, Copy)]
pub struct Downsampler {
    iir: PolyphaseIirDownsampler,
    fir: LinearPhaseFirDownsampler,
    mode: OversampleMode,
}

impl Default for Downsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Downsampler {
    /// Creates a new 2x `Downsampler` defaulting to [`OversampleMode::MinimumPhaseIir`].
    #[must_use]
    pub const fn new() -> Self {
        Self::new_with_mode(OversampleMode::MinimumPhaseIir)
    }

    /// Creates a new 2x `Downsampler` with the specified [`OversampleMode`].
    #[must_use]
    pub const fn new_with_mode(mode: OversampleMode) -> Self {
        Self {
            iir: PolyphaseIirDownsampler::new(),
            fir: LinearPhaseFirDownsampler::new(),
            mode,
        }
    }

    /// Returns the active [`OversampleMode`].
    #[inline]
    #[must_use]
    pub const fn mode(&self) -> OversampleMode {
        self.mode
    }

    /// Sets the [`OversampleMode`], resetting filter state if the mode changes.
    #[inline]
    pub fn set_mode(&mut self, mode: OversampleMode) {
        if self.mode != mode {
            self.mode = mode;
            self.reset();
        }
    }

    /// Resets the internal filter history to silence.
    #[inline]
    pub const fn reset(&mut self) {
        self.iir.reset();
        self.fir.reset();
    }

    /// Primes internal filter states to exact algebraic DC steady state `dc`.
    #[inline]
    pub fn prime_dc(&mut self, dc: f32) {
        self.iir.prime_dc(dc);
        self.fir.prime_dc(dc);
    }

    /// Returns the `(branch_a0, branch_a1)` allpass states of the underlying [`PolyphaseIirDownsampler`].
    #[inline]
    #[must_use]
    pub const fn iir_states(&self) -> ([f32; 4], [f32; 4]) {
        self.iir.states()
    }

    /// Stores updated `(branch_a0, branch_a1)` allpass states into the underlying [`PolyphaseIirDownsampler`]
    /// and flushes subnormals.
    #[inline]
    pub fn set_iir_states(&mut self, state_a0: [f32; 4], state_a1: [f32; 4]) {
        self.iir = PolyphaseIirDownsampler::from_states(state_a0, state_a1);
        self.iir.flush_denormals();
    }

    /// Downsamples a pair of 2x-rate samples `(in_even, in_odd)` into one base-rate sample.
    #[inline(always)]
    pub fn process_pair(&mut self, in_even: f32, in_odd: f32) -> f32 {
        match self.mode {
            OversampleMode::MinimumPhaseIir => self.iir.process_pair(in_even, in_odd),
            OversampleMode::LinearPhaseFir => self.fir.process_pair(in_even, in_odd),
        }
    }

    /// Process a block (`input` length: `2 * N`, `output` length: `N`).
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        match self.mode {
            OversampleMode::MinimumPhaseIir => self.iir.process_block(input, output),
            OversampleMode::LinearPhaseFir => self.fir.process_block(input, output),
        }
    }

    /// Downsamples an interleaved 2x stereo block (`4 * frames` floats) directly into `output` (`2 * frames` floats)
    /// when both channels use [`OversampleMode::MinimumPhaseIir`]. Returns `true` if handled directly.
    #[inline]
    pub fn try_process_stereo_interleaved(
        down_l: &mut Self,
        down_r: &mut Self,
        input: &[f32],
        output: &mut [f32],
        frames: usize,
    ) -> bool {
        if down_l.mode == OversampleMode::MinimumPhaseIir
            && down_r.mode == OversampleMode::MinimumPhaseIir
        {
            PolyphaseIirDownsampler::process_stereo_interleaved(
                &mut down_l.iir,
                &mut down_r.iir,
                input,
                output,
                frames,
            );
            true
        } else {
            false
        }
    }

    /// Fused in-place 2x stereo oversampling (`Upsampler` -> `f(l, r)` -> `Downsampler`) when both
    /// channels use [`OversampleMode::MinimumPhaseIir`]. Eliminates all intermediate 2x buffer traffic.
    #[inline(always)]
    pub fn try_process_stereo_interleaved_fused_in_place(
        (up_l, up_r): (&mut Upsampler, &mut Upsampler),
        (down_l, down_r): (&mut Self, &mut Self),
        data: &mut [f32],
        frames: usize,
        f: impl FnMut(f32, f32) -> (f32, f32),
    ) -> bool {
        if up_l.mode == OversampleMode::MinimumPhaseIir
            && up_r.mode == OversampleMode::MinimumPhaseIir
            && down_l.mode == OversampleMode::MinimumPhaseIir
            && down_r.mode == OversampleMode::MinimumPhaseIir
        {
            polyphase_iir::process_stereo_interleaved_fused_in_place(
                (&mut up_l.iir, &mut up_r.iir),
                (&mut down_l.iir, &mut down_r.iir),
                data,
                frames,
                f,
            );
            true
        } else {
            false
        }
    }
}

/// A combined 2x Upsampler and Downsampler.
#[derive(Debug, Clone, Default)]
pub struct Oversampler2x {
    up: Upsampler,
    down: Downsampler,
}

impl Oversampler2x {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            up: Upsampler::new(),
            down: Downsampler::new(),
        }
    }

    #[must_use]
    pub const fn new_with_mode(mode: OversampleMode) -> Self {
        Self {
            up: Upsampler::new_with_mode(mode),
            down: Downsampler::new_with_mode(mode),
        }
    }

    /// Resets the internal up/down filter history to silence.
    pub const fn reset(&mut self) {
        self.up.reset();
        self.down.reset();
    }

    pub fn set_mode(&mut self, mode: OversampleMode) {
        self.up.set_mode(mode);
        self.down.set_mode(mode);
    }

    pub fn upsample(&mut self, input: &[f32], output: &mut [f32]) {
        self.up.process_block(input, output);
    }

    pub fn downsample(&mut self, input: &[f32], output: &mut [f32]) {
        self.down.process_block(input, output);
    }
}

/// Per-channel 2× oversampler for per-sample waveshaping nonlinearities.
///
/// Holds one [`Oversampler2x`] (an [`Upsampler`]/[`Downsampler`] pair) per
/// channel plus a shared scratch buffer sized for the 2× rate signal.
/// Per-sample waveshaping modules (distortion, overdrive, saturation,
/// wavefolder) use it to apply a pointwise nonlinearity at twice the sample
/// rate, which reduces the aliasing that the non-linearity would otherwise
/// introduce.
///
/// The abstraction is deliberately limited to *pointwise* maps (`FnMut(f32) ->
/// f32`) applied at the fixed 2× polyphase-FIR factor, matching the shared
/// up → map → down structure those modules had duplicated.
#[derive(Debug, Clone, Default)]
pub struct ChannelOversampler {
    /// One 2× up/down filter pair per channel; state persists across blocks.
    channels: alloc::vec::Vec<Oversampler2x>,
    /// Scratch buffer holding the upsampled (2× length) signal, reused per channel.
    scratch: alloc::vec::Vec<f32>,
}

impl ChannelOversampler {
    /// Creates an oversampler pre-allocated for `max_channels` channels and
    /// blocks of up to `max_block` frames at the base sample rate.
    #[must_use]
    pub fn new(max_channels: usize, max_block: usize) -> Self {
        Self {
            channels: alloc::vec![Oversampler2x::new(); max_channels],
            scratch: alloc::vec![0.0; max_block * 2 * max_channels.clamp(1, 2)],
        }
    }

    /// Resets all per-channel filter history and clears the scratch buffer.
    pub fn reset(&mut self) {
        for os in &mut self.channels {
            os.reset();
        }
        self.scratch.fill(0.0);
    }

    /// Ensures capacity for `channels` channels and a block of `frames` frames.
    ///
    /// Grows the per-channel filter bank and the 2× scratch buffer as needed and
    /// never shrinks them, so steady-state processing performs no allocations.
    pub fn ensure(&mut self, channels: usize, frames: usize) {
        if self.channels.len() < channels {
            self.channels.resize(channels, Oversampler2x::new());
        }
        let required = frames * 2 * channels.clamp(1, 2);
        if self.scratch.len() < required {
            self.scratch.resize(required, 0.0);
        }
    }

    /// Applies a pointwise nonlinearity to one channel at 2× oversampling,
    /// in place.
    ///
    /// Upsamples `data` to twice the rate into internal scratch, applies `f` to
    /// every oversampled sample, then downsamples back into `data`. Call
    /// [`Self::ensure`] first so `ch` and `data.len()` fit the pre-allocated
    /// capacity.
    pub fn process_channel(&mut self, ch: usize, data: &mut [f32], mut f: impl FnMut(f32) -> f32) {
        if ch >= self.channels.len() {
            return;
        }
        let ch_os = &mut self.channels[ch];
        if ch_os.up.mode == OversampleMode::MinimumPhaseIir
            && ch_os.down.mode == OversampleMode::MinimumPhaseIir
        {
            polyphase_iir::process_mono_fused_in_place(
                &mut ch_os.up.iir,
                &mut ch_os.down.iir,
                data,
                f,
            );
            return;
        }
        let os_len = data.len() * 2;
        if self.scratch.len() < os_len {
            return;
        }
        let os_buf = &mut self.scratch[..os_len];

        // Upsample to 2× rate.
        ch_os.upsample(data, os_buf);

        // Apply the pointwise nonlinearity at the higher rate.
        for sample in os_buf.iter_mut() {
            *sample = f(*sample);
        }

        // Downsample back to the base rate.
        ch_os.downsample(os_buf, data);
    }

    /// Applies a pointwise nonlinearity `f` to two planar stereo channel buffers
    /// (`data_l` and `data_r`) in lockstep at 2× oversampling with zero intermediate
    /// scratch buffer traffic when using [`OversampleMode::MinimumPhaseIir`].
    pub fn try_process_stereo_planar(
        &mut self,
        data_l: &mut [f32],
        data_r: &mut [f32],
        f: impl FnMut(f32) -> f32,
    ) -> bool {
        let [ch_l, ch_r, ..] = self.channels.as_mut_slice() else {
            return false;
        };
        if ch_l.up.mode == OversampleMode::MinimumPhaseIir
            && ch_r.up.mode == OversampleMode::MinimumPhaseIir
            && ch_l.down.mode == OversampleMode::MinimumPhaseIir
            && ch_r.down.mode == OversampleMode::MinimumPhaseIir
        {
            polyphase_iir::process_stereo_planar_fused_in_place(
                &mut ch_l.up.iir,
                &mut ch_r.up.iir,
                &mut ch_l.down.iir,
                &mut ch_r.down.iir,
                data_l,
                data_r,
                f,
            );
            true
        } else {
            false
        }
    }

    /// Applies a stereo pointwise nonlinearity (`(l, r) -> (l_wet, r_wet)`) at 2×
    /// oversampling directly on an interleaved stereo slice (`2 * frames` floats),
    /// avoiding per-channel de-interleaving/re-interleaving copies and intermediate
    /// 2× scratch buffer traffic when using [`OversampleMode::MinimumPhaseIir`].
    pub fn try_process_stereo_interleaved(
        &mut self,
        interleaved_in: &[f32],
        interleaved_out: &mut [f32],
        frames: usize,
        f: impl FnMut(f32, f32) -> (f32, f32),
    ) -> bool {
        let os_len = frames * 4;
        if self.channels.len() < 2 || self.scratch.len() < os_len {
            return false;
        }
        let [ch_l, ch_r, ..] = self.channels.as_mut_slice() else {
            return false;
        };
        if ch_l.up.mode == OversampleMode::MinimumPhaseIir
            && ch_r.up.mode == OversampleMode::MinimumPhaseIir
            && ch_l.down.mode == OversampleMode::MinimumPhaseIir
            && ch_r.down.mode == OversampleMode::MinimumPhaseIir
        {
            polyphase_iir::process_stereo_interleaved_fused(
                (&mut ch_l.up.iir, &mut ch_r.up.iir),
                (&mut ch_l.down.iir, &mut ch_r.down.iir),
                interleaved_in,
                interleaved_out,
                frames,
                f,
            );
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn test_streaming_linear_resampler_and_offline_resample() {
        let source_rate = 44_100;
        let target_rate = 48_000;
        let frames = 1000;
        let mut input = vec![0.0f32; frames];
        for (i, sample) in input.iter_mut().enumerate() {
            let phase = 2.0 * core::f32::consts::PI * 440.0 * (i as f32) / (source_rate as f32);
            *sample = libm::sinf(phase);
        }

        let resampled = offline_resample(&input, source_rate as f32, target_rate as f32);
        let expected_len =
            (frames as f64 * f64::from(target_rate) / f64::from(source_rate)) as usize;
        assert!(
            resampled.len().abs_diff(expected_len) <= 4,
            "Expected ~{expected_len} frames, got {}",
            resampled.len()
        );
        let peak = resampled
            .iter()
            .copied()
            .fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            (peak - 1.0).abs() < 0.05,
            "Resampled sine wave peak should be near 1.0, got {peak}"
        );

        let mut upsampler = Upsampler::new();
        let mut downsampler = Downsampler::new();
        let mut energy = 0.0_f32;
        for &s in &input[..256] {
            let (even, odd) = upsampler.process_sample(s);
            let out = downsampler.process_pair(even, odd);
            energy += out * out;
        }
        assert!(
            energy > 10.0,
            "Upsampler/Downsampler roundtrip should preserve signal energy, got {energy}"
        );
    }

    #[test]
    fn test_quantitative_sinc_interpolation_thd_n() {
        let mut samples = [0.0; SINC_POINTS];
        for (i, sample) in samples.iter_mut().enumerate().take(SINC_POINTS) {
            *sample = libm::sinf((i as f32) * 0.1);
        }

        let mid = SINC_POINTS / 2;
        let exact_zero_frac = SincInterpolator::interpolate(&samples, 0.0);
        assert!(
            (exact_zero_frac - samples[mid - 1]).abs() < 1e-2,
            "Sinc interpolation at frac=0.0 should reconstruct center tap {}, got {exact_zero_frac}",
            samples[mid - 1]
        );

        let interpolated = SincInterpolator::interpolate(&samples, 0.5);
        assert!(interpolated.is_finite());
        let expected_mid = libm::sinf(((mid as f32) - 0.5) * 0.1);
        assert!(
            (interpolated - expected_mid).abs() < 0.05,
            "Sinc interpolation at frac=0.5 should approximate {expected_mid}, got {interpolated}"
        );
    }

    #[test]
    fn test_try_process_stereo_interleaved_no_audio_thread_realloc() {
        let mut os = ChannelOversampler::new(2, 512);
        let init_cap_512 = os.scratch.capacity();
        let init_ptr_512 = os.scratch.as_ptr();
        assert!(
            os.scratch.len() >= 512 * 4,
            "new(2, 512) must pre-allocate stereo 2x scratch (2048 floats), got {}",
            os.scratch.len()
        );

        let in_512: Vec<f32> = (0..512 * 2)
            .map(|i| libm::sinf(i as f32 * 0.05) * 0.5)
            .collect();
        let mut out_512 = vec![0.0_f32; 512 * 2];
        let ok_512 = os.try_process_stereo_interleaved(&in_512, &mut out_512, 512, |l, r| {
            (l / (1.0 + l.abs()), r / (1.0 + r.abs()))
        });
        assert!(ok_512, "512-frame stereo block must succeed");
        assert_eq!(os.scratch.capacity(), init_cap_512);
        assert_eq!(os.scratch.as_ptr(), init_ptr_512);
        assert!(out_512.iter().all(|s| s.is_finite()));
        assert!(out_512.iter().any(|s| s.abs() > 0.05));

        // Without calling ensure(2, 4096), a 4096-frame block must return false instead of reallocating on the audio thread.
        let in_4096: Vec<f32> = (0..4096 * 2)
            .map(|i| libm::sinf(i as f32 * 0.03) * 0.5)
            .collect();
        let mut out_4096 = vec![0.0_f32; 4096 * 2];
        let ok_unensured =
            os.try_process_stereo_interleaved(&in_4096, &mut out_4096, 4096, |l, r| (l, r));
        assert!(
            !ok_unensured,
            "try_process_stereo_interleaved must return false rather than resizing on audio thread"
        );
        assert_eq!(os.scratch.capacity(), init_cap_512);
        assert_eq!(os.scratch.as_ptr(), init_ptr_512);

        // After ensure(2, 4096), 4096 frames must succeed with zero audio-thread reallocation.
        os.ensure(2, 4096);
        let cap_4096 = os.scratch.capacity();
        let ptr_4096 = os.scratch.as_ptr();
        assert!(os.scratch.len() >= 4096 * 4);
        let ok_4096 = os.try_process_stereo_interleaved(&in_4096, &mut out_4096, 4096, |l, r| {
            (l / (1.0 + l.abs()), r / (1.0 + r.abs()))
        });
        assert!(ok_4096, "4096-frame stereo block must succeed after ensure");
        assert_eq!(os.scratch.capacity(), cap_4096);
        assert_eq!(os.scratch.as_ptr(), ptr_4096);
        assert!(out_4096.iter().all(|s| s.is_finite()));
        assert!(out_4096.iter().any(|s| s.abs() > 0.05));
    }

    #[test]
    fn test_upsampler_and_downsampler_prime_dc_exact_steady_state() {
        for mode in [
            OversampleMode::MinimumPhaseIir,
            OversampleMode::LinearPhaseFir,
        ] {
            let mut up = Upsampler::new_with_mode(mode);
            let mut down = Downsampler::new_with_mode(mode);
            up.prime_dc(0.5);
            down.prime_dc(0.5);
            for _ in 0..8 {
                let (even, odd) = up.process_sample(0.5);
                assert!(
                    (even - 0.5).abs() < 1e-6 && (odd - 0.5).abs() < 1e-6,
                    "{mode:?} upsampler prime_dc(0.5) ringed on first samples: ({even}, {odd})"
                );
                let dec = down.process_pair(even, odd);
                assert!(
                    (dec - 0.5).abs() < 1e-6,
                    "{mode:?} downsampler prime_dc(0.5) ringed on first sample: {dec}"
                );
            }
        }
    }
}
