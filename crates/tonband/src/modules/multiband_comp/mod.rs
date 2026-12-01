mod stereo_and_process;

use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    dsp::crossover::{Lr4Allpass, Lr4Crossover},
    fast_math::ext::FastMathExt,
    graph::DataValue,
    status::StatusUpdate,
};

/// Zero-allocation stack ASCII lowercase conversion for parameter name lookup.
#[inline]
fn lower_ascii_stack(name: &str) -> Option<([u8; 32], usize)> {
    let bytes = name.as_bytes();
    if bytes.len() > 32 {
        return None;
    }
    let mut buf = [0u8; 32];
    for (dst, &b) in buf.iter_mut().zip(bytes) {
        *dst = b.to_ascii_lowercase();
    }
    Some((buf, bytes.len()))
}

fn parse_band_param(key: &[u8]) -> Option<(usize, &[u8])> {
    const PREFIXES: [(&[u8], usize); 8] = [
        (b"high_mid_", 2),
        (b"hm_", 2),
        (b"low_", 0),
        (b"l_", 0),
        (b"mid_", 1),
        (b"m_", 1),
        (b"high_", 3),
        (b"h_", 3),
    ];
    for (pfx, band_idx) in PREFIXES {
        if let Some(rest) = key.strip_prefix(pfx) {
            return Some((band_idx, rest));
        }
    }
    None
}

/// Dynamics operating modes for individual bands.
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Default,
    audio_engine_macros::ParamEnum,
)]
pub enum DynamicsMode {
    #[default]
    #[param_enum(tag = "compressor", aliases = ["comp", "downward", "down"])]
    Compressor = 0,
    #[param_enum(tag = "upward_compressor", aliases = ["upward", "up", "up_comp"])]
    UpwardCompressor = 1,
    #[param_enum(tag = "upward_expander", aliases = ["up_exp", "expand"])]
    UpwardExpander = 2,
    #[param_enum(tag = "downward_expander", aliases = ["down_exp", "gate"])]
    DownwardExpander = 3,
    #[param_enum(tag = "de_esser", aliases = ["deesser", "sibilance"])]
    DeEsser = 4,
    #[param_enum(tag = "ott", aliases = ["both", "dual", "multiband_ott"])]
    Ott = 5,
}

/// Evaluates static gain transfer curves for UI display and DSP envelope mapping.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DynamicsTransferCurve {
    pub threshold_db: f32,
    pub ratio: f32,
    pub knee_db: f32,
    pub mode: DynamicsMode,
}

impl DynamicsTransferCurve {
    #[must_use]
    pub const fn new(threshold_db: f32, ratio: f32, knee_db: f32, mode: DynamicsMode) -> Self {
        Self {
            threshold_db,
            ratio: if ratio > 1.0 { ratio } else { 1.0 },
            knee_db: if knee_db > 0.0 { knee_db } else { 0.0 },
            mode,
        }
    }

    /// Evaluates input dB against threshold and ratio to compute target output dB.
    #[must_use]
    pub fn evaluate_curve_db(&self, in_db: f32) -> f32 {
        let delta = in_db - self.threshold_db;

        match self.mode {
            DynamicsMode::Compressor | DynamicsMode::DeEsser => {
                if delta <= -self.knee_db * 0.5 {
                    in_db
                } else if delta >= self.knee_db * 0.5 {
                    self.threshold_db + delta / self.ratio
                } else {
                    let knee_delta = delta + self.knee_db * 0.5;
                    let compressed_delta = delta
                        + (1.0 / self.ratio - 1.0) * (knee_delta * knee_delta)
                            / (2.0 * self.knee_db);
                    self.threshold_db + compressed_delta
                }
            }
            DynamicsMode::UpwardCompressor => {
                if delta >= self.knee_db * 0.5 {
                    in_db
                } else if delta <= -self.knee_db * 0.5 {
                    self.threshold_db + delta / self.ratio
                } else {
                    let knee_delta = delta - self.knee_db * 0.5;
                    let compressed_delta = delta
                        + (1.0 / self.ratio - 1.0) * (knee_delta * knee_delta)
                            / (2.0 * self.knee_db);
                    self.threshold_db + compressed_delta
                }
            }
            DynamicsMode::Ott => {
                // Dual-stage OTT dynamics: downward compression above threshold_db,
                // upward compression below (threshold_db - 10.0 dB) down to -60 dB noise floor.
                let low_thresh = self.threshold_db - 10.0;
                if delta > 0.0 {
                    self.threshold_db + delta / self.ratio
                } else if in_db < low_thresh && in_db > -60.0 {
                    let low_delta = in_db - low_thresh;
                    low_thresh + low_delta / self.ratio.min(3.0)
                } else {
                    in_db
                }
            }
            DynamicsMode::UpwardExpander => {
                if delta <= 0.0 {
                    in_db
                } else {
                    self.threshold_db + delta * self.ratio
                }
            }
            DynamicsMode::DownwardExpander => {
                if delta >= 0.0 {
                    in_db
                } else {
                    self.threshold_db + delta * self.ratio
                }
            }
        }
    }
}

/// 4-band zero-latency Linkwitz-Riley crossover splitter with allpass phase delay compensation.
#[derive(Debug, Clone, Default)]
pub struct Lr4FourWayCrossover {
    stage_low_mid: Lr4Crossover,
    stage_mid_high: Lr4Crossover,
    stage_high: Lr4Crossover,
    b0_ap_mid: Lr4Allpass,
    b0_ap_high: Lr4Allpass,
    b1_ap_high: Lr4Allpass,
}

impl Lr4FourWayCrossover {
    pub fn set_freqs(&mut self, f1: f32, f2: f32, f3: f32, sample_rate: f32) {
        let low_mid = f1.max(20.0);
        let mid_high = f2.max(low_mid + 1.0);
        let high = f3.max(mid_high + 1.0);

        self.stage_low_mid.set_freq(low_mid, sample_rate);
        self.stage_mid_high.set_freq(mid_high, sample_rate);
        self.stage_high.set_freq(high, sample_rate);

        self.b0_ap_mid.set_freq(mid_high, sample_rate);
        self.b0_ap_high.set_freq(high, sample_rate);
        self.b1_ap_high.set_freq(high, sample_rate);
    }

    pub const fn reset(&mut self) {
        self.stage_low_mid.reset();
        self.stage_mid_high.reset();
        self.stage_high.reset();
        self.b0_ap_mid.reset();
        self.b0_ap_high.reset();
        self.b1_ap_high.reset();
    }

    pub fn process(&mut self, in_sample: f32) -> (f32, f32, f32, f32) {
        let (low_raw, remainder1) = self.stage_low_mid.process(in_sample);
        let (low_mid_raw, remainder2) = self.stage_mid_high.process(remainder1);
        let (high_mid, high) = self.stage_high.process(remainder2);

        let low = self.b0_ap_high.process(self.b0_ap_mid.process(low_raw));
        let low_mid = self.b1_ap_high.process(low_mid_raw);

        (low, low_mid, high_mid, high)
    }
}

/// Single dynamics band envelope detector and gain computer.
#[derive(Debug, Clone)]
pub struct DynamicsBand {
    pub transfer: DynamicsTransferCurve,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    pub use_sidechain: bool,
    pub envelope: f32,
    pub current_gr_db: f32,
}

impl Default for DynamicsBand {
    fn default() -> Self {
        Self {
            transfer: DynamicsTransferCurve::new(-12.0, 3.0, 3.0, DynamicsMode::Compressor),
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            use_sidechain: false,
            envelope: 0.0,
            current_gr_db: 0.0,
        }
    }
}

impl DynamicsBand {
    #[inline]
    pub fn compute_gain_with_coeffs(
        &mut self,
        abs_sample: f32,
        attack_coef: f32,
        release_coef: f32,
    ) -> f32 {
        if abs_sample > self.envelope {
            self.envelope = attack_coef * self.envelope + (1.0 - attack_coef) * abs_sample;
        } else {
            self.envelope = release_coef * self.envelope + (1.0 - release_coef) * abs_sample;
        }

        let env_db = if self.envelope < 1e-6 {
            -120.0
        } else {
            20.0 * self.envelope.fast_log10()
        };
        let target_db = self.transfer.evaluate_curve_db(env_db);
        let gr_db = target_db - env_db;
        self.current_gr_db = gr_db;

        let total_db = gr_db + self.makeup_db;
        if total_db.abs() < 1e-6 {
            1.0
        } else {
            crate::fast_math::db_to_linear(total_db)
        }
    }

    #[inline(always)]
    fn eval_gain_from_envelope(&mut self, bypass_below_lin: f32, makeup_lin: f32) -> f32 {
        if bypass_below_lin >= 0.0 && self.envelope <= bypass_below_lin {
            self.current_gr_db = 0.0;
            return makeup_lin;
        }
        let env_db = if self.envelope < 1e-6 {
            -120.0
        } else {
            20.0 * self.envelope.fast_log10()
        };
        let target_db = self.transfer.evaluate_curve_db(env_db);
        let gr_db = target_db - env_db;
        self.current_gr_db = gr_db;
        if gr_db.abs() < 1e-6 {
            makeup_lin
        } else {
            crate::fast_math::db_to_linear(gr_db + self.makeup_db)
        }
    }

    pub fn process_sample(
        &mut self,
        audio_sample: f32,
        sidechain_sample: f32,
        sample_rate: f32,
    ) -> f32 {
        let detector_sample = if self.use_sidechain {
            sidechain_sample
        } else {
            audio_sample
        };
        let attack_coef = crate::fast_math::fast_exp(-1.0 / (self.attack_ms * 0.001 * sample_rate));
        let release_coef =
            crate::fast_math::fast_exp(-1.0 / (self.release_ms * 0.001 * sample_rate));
        let gain = self.compute_gain_with_coeffs(detector_sample.abs(), attack_coef, release_coef);
        audio_sample * gain
    }
}

/// Studio-grade 4-Band Multiband Dynamics Processor (Compressor/Expander + Sidechain + Visual Transfer Curve).
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Multiband Comp",
    doc = "docs/modules/multiband_compressor.md",
    manual_process,
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    sidechain(Audio, doc = "Sidechain Input"),
    crossover_f1(Control, doc = "Low/Mid Crossover Frequency (Hz)"),
    crossover_f2(Control, doc = "Mid/High-Mid Crossover Frequency (Hz)"),
    crossover_f3(Control, doc = "High-Mid/High Crossover Frequency (Hz)"),
    low_thresh(Control, doc = "Low Threshold (dB)"),
    low_ratio(Control, doc = "Low Ratio"),
    low_attack(Control, doc = "Low Attack (ms)"),
    low_release(Control, doc = "Low Release (ms)"),
    low_makeup(Control, doc = "Low Makeup Gain (dB)"),
    mid_thresh(Control, doc = "Mid Threshold (dB)"),
    mid_ratio(Control, doc = "Mid Ratio"),
    mid_attack(Control, doc = "Mid Attack (ms)"),
    mid_release(Control, doc = "Mid Release (ms)"),
    mid_makeup(Control, doc = "Mid Makeup Gain (dB)"),
    high_mid_thresh(Control, doc = "High-Mid Threshold (dB)"),
    high_mid_ratio(Control, doc = "High-Mid Ratio"),
    high_mid_attack(Control, doc = "High-Mid Attack (ms)"),
    high_mid_release(Control, doc = "High-Mid Release (ms)"),
    high_mid_makeup(Control, doc = "High-Mid Makeup Gain (dB)"),
    high_thresh(Control, doc = "High Threshold (dB)"),
    high_ratio(Control, doc = "High Ratio"),
    high_attack(Control, doc = "High Attack (ms)"),
    high_release(Control, doc = "High Release (ms)"),
    high_makeup(Control, doc = "High Makeup Gain (dB)"),
    mode(
        Control,
        enum_type = DynamicsMode,
        default = 0.0,
        doc = "Dynamics Mode (0=Comp, 1=UpwardComp/OTT, 2=UpwardExp, 3=DownwardExp, 4=DeEsser)"
    ),
    threshold(Control, doc = "Master Threshold (dB)"),
    ratio(Control, doc = "Master Ratio"),
    makeup(Control, doc = "Master Makeup Gain (dB)")
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct MultibandCompNode {
    pub crossover_f1: f32, // Low / Low-Mid
    pub crossover_f2: f32, // Low-Mid / High-Mid
    pub crossover_f3: f32, // High-Mid / High
    pub mode: f32,
    pub bands: [DynamicsBand; 4],
    crossovers: Vec<Lr4FourWayCrossover>,
    crossovers_sc: Vec<Lr4FourWayCrossover>,
    last_f1: f32,
    last_f2: f32,
    last_f3: f32,
    last_sr: f32,
    last_channels: usize,
    last_sc_channels: usize,
}

impl Default for MultibandCompNode {
    fn default() -> Self {
        Self {
            crossover_f1: 120.0,
            crossover_f2: 1200.0,
            crossover_f3: 6000.0,
            mode: 0.0,
            bands: core::array::from_fn(|_| DynamicsBand::default()),
            crossovers: (0..8).map(|_| Lr4FourWayCrossover::default()).collect(),
            crossovers_sc: (0..8).map(|_| Lr4FourWayCrossover::default()).collect(),
            last_f1: -1.0,
            last_f2: -1.0,
            last_f3: -1.0,
            last_sr: -1.0,
            last_channels: 0,
            last_sc_channels: 0,
        }
    }
}

impl MultibandCompNode {
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let max_channels = 8;
        if self.crossovers.len() < max_channels {
            self.crossovers
                .resize_with(max_channels, Lr4FourWayCrossover::default);
            self.crossovers_sc
                .resize_with(max_channels, Lr4FourWayCrossover::default);
        }
        if sample_rate > 0.0 {
            self.ensure_crossovers(2, sample_rate as f32, false);
        }
    }
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_crossovers(&mut self, channels: usize, sample_rate: f32, any_sc: bool) {
        if self.crossovers.len() < channels {
            self.crossovers
                .resize_with(channels, Lr4FourWayCrossover::default);
            self.crossovers_sc
                .resize_with(channels, Lr4FourWayCrossover::default);
        }
        let freqs_changed = (self.crossover_f1 - self.last_f1).abs() > 1e-3
            || (self.crossover_f2 - self.last_f2).abs() > 1e-3
            || (self.crossover_f3 - self.last_f3).abs() > 1e-3
            || (sample_rate - self.last_sr).abs() > 1e-2;

        if freqs_changed {
            for xover in self.crossovers.iter_mut().take(channels) {
                xover.set_freqs(
                    self.crossover_f1,
                    self.crossover_f2,
                    self.crossover_f3,
                    sample_rate,
                );
            }
            self.last_f1 = self.crossover_f1;
            self.last_f2 = self.crossover_f2;
            self.last_f3 = self.crossover_f3;
            self.last_sr = sample_rate;
            self.last_channels = channels;
            self.last_sc_channels = 0;
        } else if channels > self.last_channels {
            for xover in &mut self.crossovers[self.last_channels..channels] {
                xover.set_freqs(
                    self.crossover_f1,
                    self.crossover_f2,
                    self.crossover_f3,
                    sample_rate,
                );
            }
            self.last_channels = channels;
        }

        if any_sc && channels > self.last_sc_channels {
            for xover in &mut self.crossovers_sc[self.last_sc_channels..channels] {
                xover.set_freqs(
                    self.crossover_f1,
                    self.crossover_f2,
                    self.crossover_f3,
                    sample_rate,
                );
            }
            self.last_sc_channels = channels;
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        let Some((buf, len)) = lower_ascii_stack(name) else {
            return;
        };
        let key = &buf[..len];
        if let Some((b_idx, suffix)) = parse_band_param(key) {
            match suffix {
                b"thresh" | b"threshold" => self.bands[b_idx].transfer.threshold_db = v,
                b"ratio" => self.bands[b_idx].transfer.ratio = v.max(1.0),
                b"attack" => self.bands[b_idx].attack_ms = v.max(0.1),
                b"release" => self.bands[b_idx].release_ms = v.max(1.0),
                b"makeup" => self.bands[b_idx].makeup_db = v,
                _ => {}
            }
            return;
        }
        match key {
            b"crossover_f1" | b"f1" | b"crossover1" => self.crossover_f1 = v,
            b"crossover_f2" | b"f2" | b"crossover2" => self.crossover_f2 = v,
            b"crossover_f3" | b"f3" | b"crossover3" => self.crossover_f3 = v,
            b"mode" => {
                self.mode = v.clamp(0.0, 5.0);
                let mode = self.mode_enum();
                for b in &mut self.bands {
                    b.transfer.mode = mode;
                }
            }
            b"threshold" | b"thresh" => {
                for b in &mut self.bands {
                    b.transfer.threshold_db = v;
                }
            }
            b"ratio" => {
                for b in &mut self.bands {
                    b.transfer.ratio = v.max(1.0);
                }
            }
            b"makeup" | b"gain" => {
                for b in &mut self.bands {
                    b.makeup_db = v;
                }
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let (buf, len) = lower_ascii_stack(name)?;
        let key = &buf[..len];
        if let Some((b_idx, suffix)) = parse_band_param(key) {
            let val = match suffix {
                b"thresh" | b"threshold" => self.bands[b_idx].transfer.threshold_db,
                b"ratio" => self.bands[b_idx].transfer.ratio,
                b"attack" => self.bands[b_idx].attack_ms,
                b"release" => self.bands[b_idx].release_ms,
                b"makeup" => self.bands[b_idx].makeup_db,
                _ => return None,
            };
            return Some(DataValue::Control(val));
        }
        match key {
            b"crossover_f1" | b"f1" | b"crossover1" => Some(DataValue::Control(self.crossover_f1)),
            b"crossover_f2" | b"f2" | b"crossover2" => Some(DataValue::Control(self.crossover_f2)),
            b"crossover_f3" | b"f3" | b"crossover3" => Some(DataValue::Control(self.crossover_f3)),
            b"threshold" | b"thresh" => {
                Some(DataValue::Control(self.bands[0].transfer.threshold_db))
            }
            b"ratio" => Some(DataValue::Control(self.bands[0].transfer.ratio)),
            b"makeup" | b"gain" => Some(DataValue::Control(self.bands[0].makeup_db)),
            b"mode" => Some(DataValue::Control(self.bands[0].transfer.mode as u8 as f32)),
            _ => None,
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<StatusUpdate> {
        let gr_meters = [
            self.bands[0].current_gr_db,
            self.bands[1].current_gr_db,
            self.bands[2].current_gr_db,
            self.bands[3].current_gr_db,
        ];
        Some(StatusUpdate::CompressorMeters(gr_meters))
    }

    pub fn reset_impl(&mut self) {
        for x in &mut self.crossovers {
            x.reset();
        }
        for x in &mut self.crossovers_sc {
            x.reset();
        }
        for b in &mut self.bands {
            b.envelope = 0.0;
            b.current_gr_db = 0.0;
        }
        self.last_sr = -1.0;
        self.last_channels = 0;
        self.last_sc_channels = 0;
    }
}

#[cfg(test)]
mod tests;
