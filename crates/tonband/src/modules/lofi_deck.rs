use alloc::boxed::Box;
use core::f32::consts::TAU;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::ext::MissingFloatExt,
    graph::{GraphParameterSmoother, ProcessContext},
};

/// Maximum azimuth delay buffer in samples (~2 ms at 96 kHz).
const MAX_AZIMUTH_DELAY: usize = 256;
const AZIMUTH_MASK: usize = MAX_AZIMUTH_DELAY - 1;

/// Simple fast PRNG for stochastic cassette dropouts and vinyl pops.
#[inline]
fn lofi_prng(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32) * (1.0 / 4_294_967_295.0)
}

/// 2nd-order Peaking EQ Biquad Filter for 55 Hz head-bump resonance.
#[derive(Debug, Clone, Default)]
pub struct HeadBumpFilter {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
    pub x1: [f32; 2],
    pub x2: [f32; 2],
    pub y1: [f32; 2],
    pub y2: [f32; 2],
}

impl HeadBumpFilter {
    pub fn update(&mut self, boost_amount: f32, sample_rate: f32) {
        let gain_db = boost_amount.clamp(0.0, 1.0) * 4.5;
        let a_gain = MissingFloatExt::powf(10.0f32, gain_db / 40.0);
        let w0 = TAU * 55.0 / sample_rate.max(1.0);
        let alpha = (libm::sinf(w0) * 0.5) / 1.6; // Q = 1.6

        let b0 = 1.0 + alpha * a_gain;
        let b1 = -2.0 * libm::cosf(w0);
        let b2 = 1.0 - alpha * a_gain;
        let a0 = 1.0 + alpha / a_gain;
        let a1 = -2.0 * libm::cosf(w0);
        let a2 = 1.0 - alpha / a_gain;

        let inv_a0 = 1.0 / a0;
        self.b0 = b0 * inv_a0;
        self.b1 = b1 * inv_a0;
        self.b2 = b2 * inv_a0;
        self.a1 = a1 * inv_a0;
        self.a2 = a2 * inv_a0;
    }

    #[inline]
    pub fn process_sample(&mut self, x: f32, ch: usize) -> f32 {
        let ch_idx = ch.min(1);
        let x = if x.is_finite() { x } else { 0.0 };
        let raw_y = self.b0 * x + self.b1 * self.x1[ch_idx] + self.b2 * self.x2[ch_idx]
            - self.a1 * self.y1[ch_idx]
            - self.a2 * self.y2[ch_idx];
        if !raw_y.is_finite() {
            self.x1[ch_idx] = 0.0;
            self.x2[ch_idx] = 0.0;
            self.y1[ch_idx] = 0.0;
            self.y2[ch_idx] = 0.0;
            return 0.0;
        }
        self.x2[ch_idx] = self.x1[ch_idx];
        self.x1[ch_idx] = x;
        self.y2[ch_idx] = self.y1[ch_idx];
        self.y1[ch_idx] = raw_y;
        raw_y
    }
}

/// Analog Lo-Fi Cassette and Vinyl Degradation Suite.
/// Models 55 Hz head-bump resonance, azimuth high-frequency comb filtering,
/// stochastic Poisson tape dropouts, vinyl crackle/hiss, and dust impulse pops.
#[derive(Debug)]
#[audio_node]
#[node(name = "LoFiDeck", doc = "docs/modules/lofi_deck.md", effect)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    head_bump(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "55 Hz head-bump resonance boost"
    ),
    azimuth(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Tape head azimuth alignment phase lag"
    ),
    dropouts(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Tape oxide dropout probability rate"
    ),
    crackle(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Vinyl surface crackle and hiss level"
    ),
    pops(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Vinyl dust pops and impulse click rate"
    ),
    wear(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "High frequency roll-off and magnetic wear"
    )
)]
#[outputs(out(Audio, required, doc = "Degraded Lo-Fi Output"))]
pub struct LoFiDeckNode {
    pub head_bump_smoother: GraphParameterSmoother,
    pub head_filter: HeadBumpFilter,
    pub azimuth_buffer: Box<[f32; MAX_AZIMUTH_DELAY]>,
    pub azimuth_write_idx: usize,
    pub dropout_gain: f32,
    pub dropout_target: f32,
    pub dropout_speed: f32,
    pub wear_lp: [f32; 2],
    pub crackle_filter: f32,
    pub pop_env: f32,
    pub rng_state: u32,
    pub sample_rate: f32,
}

const INITIAL_LOFI_RNG_SEED: u32 = 0xA5A5_A5A5;
const INITIAL_DROPOUT_SPEED: f32 = 0.01;

impl Default for LoFiDeckNode {
    fn default() -> Self {
        Self {
            head_bump: 0.5,
            azimuth: 0.0,
            dropouts: 0.0,
            crackle: 0.0,
            pops: 0.0,
            wear: 0.0,
            head_bump_smoother: GraphParameterSmoother::new(0.5),
            head_filter: HeadBumpFilter::default(),
            azimuth_buffer: Box::new([0.0; MAX_AZIMUTH_DELAY]),
            azimuth_write_idx: 0,
            dropout_gain: 1.0,
            dropout_target: 1.0,
            dropout_speed: INITIAL_DROPOUT_SPEED,
            wear_lp: [0.0; 2],
            crackle_filter: 0.0,
            pop_env: 0.0,
            rng_state: INITIAL_LOFI_RNG_SEED,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl LoFiDeckNode {
    pub fn reset_impl(&mut self) {
        self.head_bump_smoother.reset(self.head_bump);
        self.head_filter = HeadBumpFilter::default();
        self.head_filter
            .update(self.head_bump, self.sample_rate.max(1.0));
        self.azimuth_buffer.fill(0.0);
        self.azimuth_write_idx = 0;
        self.dropout_gain = 1.0;
        self.dropout_target = 1.0;
        self.dropout_speed = INITIAL_DROPOUT_SPEED;
        self.wear_lp = [0.0; 2];
        self.crackle_filter = 0.0;
        self.pop_env = 0.0;
        self.rng_state = INITIAL_LOFI_RNG_SEED;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.head_bump_smoother.set_sample_rate(self.sample_rate);
        self.head_filter.update(self.head_bump, self.sample_rate);
    }

    pub(crate) fn process(
        &mut self,
        inputs: LoFiDeckNodeInputs,
        outputs: &mut LoFiDeckNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let in_buf = inputs.r#in;
        let channels = in_buf
            .as_ref()
            .map_or_else(|| context.channels.max(1), |b| b.channels());
        if context.sample_rate > 0.0 && (self.sample_rate - context.sample_rate as f32).abs() > 0.1
        {
            self.sample_rate = context.sample_rate as f32;
        }
        let sr = self.sample_rate.max(1000.0);
        let inv_sr = 1.0 / sr;

        let hb_val = inputs.head_bump.base().clamp(0.0, 1.0);
        self.head_filter.update(hb_val, sr);

        let azimuth_amount = inputs.azimuth.base().clamp(0.0, 1.0);
        let dropout_rate = inputs.dropouts.base().clamp(0.0, 1.0);
        let crackle_amount = inputs.crackle.base().clamp(0.0, 1.0);
        let pops_amount = inputs.pops.base().clamp(0.0, 1.0);
        let wear_amount = inputs.wear.base().clamp(0.0, 1.0);

        // Wear cutoff (18 kHz down to 3.5 kHz)
        let wear_cutoff = 18000.0 - wear_amount * 14500.0;
        let wear_alpha = (TAU * wear_cutoff * inv_sr).clamp(0.01, 1.0);

        // Delay in samples for right channel azimuth phase lag (0.05ms to 0.35ms -> ~2 to 15 samples at 44.1kHz)
        let azimuth_delay_samples = azimuth_amount * 0.00035 * sr;

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        if let Some(mut in_audio) = in_buf {
            in_audio.bake_gain();
            let raw_in = in_audio.as_raw();
            let in_chans = in_audio.channels().max(1);

            let ref_sr_scale = (44_100.0 * inv_sr).clamp(0.05, 8.0);
            let pop_decay_per_sample = libm::powf(0.85, ref_sr_scale);
            let crackle_alpha = 1.0 - libm::powf(1.0 - 0.35, ref_sr_scale);

            for i in 0..frames {
                // 1. Poisson dropout update
                if dropout_rate > 0.0 {
                    let rand_val = lofi_prng(&mut self.rng_state);
                    // Probability of triggering a dropout per sample (normalized to 44.1 kHz baseline)
                    let trigger_prob = dropout_rate * 0.00025 * ref_sr_scale;
                    if rand_val < trigger_prob && self.dropout_target >= 0.95 {
                        // Dip of -6 dB to -24 dB (gain 0.5 down to 0.06)
                        let depth_rand = lofi_prng(&mut self.rng_state);
                        self.dropout_target = 0.5 - depth_rand * 0.44;
                        // Duration 5ms to 40ms
                        let dur_ms = 0.005 + lofi_prng(&mut self.rng_state) * 0.035;
                        self.dropout_speed = (inv_sr / dur_ms).clamp(0.001, 0.2);
                    }

                    // Move dropout gain towards target
                    if self.dropout_gain > self.dropout_target {
                        self.dropout_gain -= self.dropout_speed;
                        if self.dropout_gain <= self.dropout_target {
                            self.dropout_target = 1.0;
                        }
                    } else if self.dropout_gain < self.dropout_target {
                        self.dropout_gain += self.dropout_speed * 0.5;
                        if self.dropout_gain >= 1.0 {
                            self.dropout_gain = 1.0;
                        }
                    }
                } else {
                    self.dropout_gain = 1.0;
                }

                // 2. Vinyl Pops impulse generator
                if pops_amount > 0.0 {
                    let rand_pop = lofi_prng(&mut self.rng_state);
                    let pop_prob = pops_amount * 0.0003 * ref_sr_scale;
                    if rand_pop < pop_prob && self.pop_env < 0.05 {
                        let pop_amp = 0.2 + lofi_prng(&mut self.rng_state) * 0.6;
                        self.pop_env = pop_amp;
                    }
                    self.pop_env *= pop_decay_per_sample;
                } else {
                    self.pop_env = 0.0;
                }

                // 3. Vinyl Surface Crackle & Hiss
                let crackle_sample = if crackle_amount > 0.0 {
                    let noise = lofi_prng(&mut self.rng_state) * 2.0 - 1.0;
                    self.crackle_filter += crackle_alpha * (noise - self.crackle_filter);
                    self.crackle_filter * crackle_amount * 0.08
                } else {
                    0.0f32
                };

                for ch in 0..channels {
                    let in_ch = ch.min(in_chans - 1);
                    let raw_s = raw_in.get(i * in_chans + in_ch).copied().unwrap_or(0.0);
                    let mut sample = if raw_s.is_finite() { raw_s } else { 0.0 };

                    // Head-bump bass EQ
                    sample = self.head_filter.process_sample(sample, ch);

                    // Magnetic tape wear lowpass
                    let wear_ch = ch.min(1);
                    let next_wear =
                        self.wear_lp[wear_ch] + wear_alpha * (sample - self.wear_lp[wear_ch]);
                    self.wear_lp[wear_ch] = if next_wear.is_finite() {
                        next_wear
                    } else {
                        0.0
                    };
                    sample = self.wear_lp[wear_ch];

                    // Azimuth phase delay on Right channel (channel 1)
                    if ch == 1 && azimuth_delay_samples > 0.0 {
                        self.azimuth_buffer[self.azimuth_write_idx] = sample;
                        let read_pos = (self.azimuth_write_idx as f32 - azimuth_delay_samples
                            + MAX_AZIMUTH_DELAY as f32)
                            % MAX_AZIMUTH_DELAY as f32;
                        let idx0 = libm::floorf(read_pos) as usize & AZIMUTH_MASK;
                        let idx1 = (idx0 + 1) & AZIMUTH_MASK;
                        let frac = read_pos - libm::floorf(read_pos);
                        sample = self.azimuth_buffer[idx0] * (1.0 - frac)
                            + self.azimuth_buffer[idx1] * frac;
                        self.azimuth_write_idx = (self.azimuth_write_idx + 1) & AZIMUTH_MASK;
                    }

                    // Apply dropouts, vinyl pops and surface crackle
                    sample = sample * self.dropout_gain
                        + crackle_sample
                        + (if ch == 0 {
                            self.pop_env
                        } else {
                            -self.pop_env * 0.8
                        });

                    raw_out[i * channels + ch] = sample.clamp(-1.5, 1.5);
                }
            }
            pool.return_audio_buffer(in_audio);
        }

        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_lofi_deck_head_bump_bass_boost() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = LoFiDeckNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        // Feed a 55 Hz sine wave
        let frames = 2048;
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let phase = (i as f32 * 55.0 * TAU / sr as f32).sin();
            in_buf.as_raw_mut()[i] = phase * 0.5;
        }

        let inputs = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // head_bump = 1.0 (+4.5 dB)
            DataValue::Control(0.0), // azimuth
            DataValue::Control(0.0), // dropouts
            DataValue::Control(0.0), // crackle
            DataValue::Control(0.0), // pops
            DataValue::Control(0.0), // wear
        ]);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let DataValue::Audio(out_buf) = &outputs[0] else {
            panic!("Expected audio output");
        };

        let in_amp = 0.5;
        let out_peak = out_buf.as_raw()[1000..]
            .iter()
            .map(|s| s.abs())
            .fold(0.0f32, f32::max);
        let boost_ratio = out_peak / in_amp;
        let gain_db = 20.0 * boost_ratio.log10();

        // Expect ~4.0 to 4.5 dB boost at 55 Hz
        assert!(
            (3.5..=5.0).contains(&gain_db),
            "55 Hz Head bump gain should be ~4.5 dB, got {gain_db} dB"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_lofi_deck_dropouts_generate_amplitude_dips() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = LoFiDeckNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        let mut dip_count = 0;
        let block_size = 1024;
        let total_blocks = 200; // ~4.6 seconds of audio

        for _ in 0..total_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            for i in 0..block_size {
                in_buf.as_raw_mut()[i] = 1.0; // constant DC unit signal
            }

            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.0), // head_bump
                DataValue::Control(0.0), // azimuth
                DataValue::Control(0.8), // dropouts = 0.8
                DataValue::Control(0.0), // crackle
                DataValue::Control(0.0), // pops
                DataValue::Control(0.0), // wear
            ]);

            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("Expected audio output");
            };

            for &s in out_buf.as_raw() {
                assert!(s.is_finite(), "Output must be finite");
                if s <= 0.5 {
                    // <= 0.5 means >= 6 dB dip from 1.0
                    dip_count += 1;
                }
            }
        }

        assert!(
            dip_count >= 3,
            "Should detect multiple dropout dip samples over 4.6s, got {dip_count}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
