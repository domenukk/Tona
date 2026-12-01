//! Mastering genre and reference presets (`Default`, `Club`, `Warm`, `Dynamic`, `Cinematic`,
//! `Transparent`) for [`super::MasterBusNode`].

use serde::{Deserialize, Serialize};

use super::{
    super::{
        loudness_normalizer::TARGET_LUFS_DEFAULT,
        true_peak_maximizer::{MAXIMIZER_CEILING_DBTP, MAXIMIZER_DEFAULT_DRIVE_DB},
    },
    MASTER_COMP_ATTACK, MASTER_COMP_KNEE, MASTER_COMP_MAKEUP, MASTER_COMP_RATIO,
    MASTER_COMP_RELEASE, MASTER_COMP_SC_HPF, MASTER_COMP_THRESH, MASTER_EQ_HIGH_FREQ,
    MASTER_EQ_HIGH_GAIN, MASTER_EQ_LOW_FREQ, MASTER_EQ_LOW_GAIN, MASTER_EQ_PEAK1_FREQ,
    MASTER_EQ_PEAK1_GAIN, MASTER_EQ_PEAK1_Q, MASTER_EQ_PEAK2_FREQ, MASTER_EQ_PEAK2_GAIN,
    MASTER_EQ_PEAK2_Q, MASTER_EXCITER_DRIVE, MASTER_EXCITER_FREQ_HZ, MASTER_EXCITER_MIX,
    MASTER_LIMITER_CEILING, MASTER_LIMITER_RELEASE, MASTER_MAXIMIZER_CEILING_DBTP,
    MASTER_MONO_AMOUNT, MASTER_MONO_CROSSOVER_HZ, MASTER_MONO_WIDTH, MASTER_STAGE_BYPASSED,
    MasterBusNode, PresetOverrideState,
};

/// Maximum valid `MasterBus` preset index (`5.0` = [`MasterBusPreset::Transparent`]).
pub const MAX_MASTER_PRESET_ID: f32 = 5.0;
/// Numeric preset ID of [`MasterBusPreset::Transparent`].
pub const PRESET_TRANSPARENT_ID: f32 = 5.0;
/// Flat EQ band gain (`0.0 dB`) used across all four bands in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_EQ_GAIN_DB: f32 = 0.0;
/// Sub-bass mono crossover (`120 Hz`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_MONO_CROSSOVER_HZ: f32 = 120.0;
/// Sub-bass mono blend (`1.0`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_MONO_AMOUNT: f32 = 1.0;
/// Stereo width above crossover (`1.0` = unaltered) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_MONO_WIDTH: f32 = 1.0;
/// Glue compressor threshold (`-14.0 dB`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_COMP_THRESH_DB: f32 = -14.0;
/// Glue compressor ratio (`1.5:1`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_COMP_RATIO: f32 = 1.5;
/// Glue compressor attack (`25.0 ms`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_COMP_ATTACK_MS: f32 = 25.0;
/// Glue compressor release (`160.0 ms`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_COMP_RELEASE_MS: f32 = 160.0;
/// Glue compressor makeup gain (`0.0 dB`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_COMP_MAKEUP_DB: f32 = 0.0;
/// Glue compressor soft knee (`6.0 dB`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_COMP_KNEE_DB: f32 = 6.0;
/// Glue compressor sidechain HPF (`110.0 Hz`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_COMP_SC_HPF_HZ: f32 = 110.0;
/// Unified brickwall + true-peak ceiling (`-1.2 dB`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_CEILING_DB: f32 = -1.2;
/// Maximizer input drive (`0.0 dB`) in [`MasterBusPreset::Transparent`].
pub const TRANSPARENT_MAXIMIZER_DRIVE_DB: f32 = 0.0;
/// Nominal loudness target metadata (`-14.0 LUFS`) while `loudness_off == 1.0` in `Transparent`.
const TRANSPARENT_NOMINAL_LUFS: f32 = -14.0;
/// Default exciter crossover (`3800 Hz`) stored when bypassed in `Transparent`.
const DEFAULT_EXCITER_FREQ_HZ: f32 = 3_800.0;
/// Standard Butterworth shelf Q (`1 / sqrt(2)`).
const SHELF_Q_BUTTERWORTH: f32 = 0.707;
/// Default spectral balancer high-band boost cap (dB).
const DEFAULT_BAL_MAX_HIGH_BOOST_DB: f32 = 4.5;
/// Default spectral balancer mid-band boost cap (dB).
const DEFAULT_BAL_MAX_MID_BOOST_DB: f32 = 2.5;
/// Half-step offset used to round a preset ID to the nearest integer.
const PRESET_ROUNDING_OFFSET: f32 = 0.5;

/// Strongly-typed mastering preset selector for [`MasterBusNode`].
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    audio_engine_macros::ParamEnum,
)]
pub enum MasterBusPreset {
    /// Spectrally neutral, dynamics-preserving zero-config default (`0.0`, `#default`).
    #[default]
    #[param_enum(tag = "default", aliases = ["standard", "balanced"])]
    Default = 0,
    /// Punchy club / electronic mastering profile (`1.0`, `#club`).
    #[param_enum(tag = "club", aliases = ["edm", "dance", "electronic"])]
    Club = 1,
    /// Smooth warm / vintage analog mastering profile (`2.0`, `#warm`).
    #[param_enum(tag = "warm", aliases = ["analog", "vintage", "retro"])]
    Warm = 2,
    /// Open high-crest dynamic / acoustic mastering profile (`3.0`, `#dynamic`).
    #[param_enum(tag = "dynamic", aliases = ["acoustic", "classical", "jazz", "folk"])]
    Dynamic = 3,
    /// Wide cinematic / orchestral mastering profile (`4.0`, `#cinematic`).
    #[param_enum(tag = "cinematic", aliases = ["wide", "ambient", "soundtrack"])]
    Cinematic = 4,
    /// Flat reference mastering profile (`5.0`, `#transparent`).
    ///
    /// Sets `0 dB` EQ, bypasses exciter/balancer/loudness, keeps `120 Hz` sub-mono,
    /// gentle `1.5:1` glue, and a unified `-1.2 dB` ceiling.
    #[param_enum(tag = "transparent", aliases = ["flat", "clean", "reference", "neutral"])]
    Transparent = 5,
}

impl From<f32> for MasterBusPreset {
    #[inline]
    fn from(value: f32) -> Self {
        <Self as crate::graph::ParamEnum>::from_param(value)
    }
}

impl MasterBusNode {
    fn apply_eq_curve(&mut self, bands: [(f32, f32, f32); 4]) {
        let [
            (low_f, low_g, _),
            (p1_f, p1_g, p1_q),
            (p2_f, p2_g, p2_q),
            (high_f, high_g, _),
        ] = bands;
        self.eq_node.low_freq = low_f;
        self.eq_node.low_gain = low_g;
        self.eq_node.peak1_freq = p1_f;
        self.eq_node.peak1_gain = p1_g;
        self.eq_node.peak1_q = p1_q;
        self.eq_node.peak2_freq = p2_f;
        self.eq_node.peak2_gain = p2_g;
        self.eq_node.peak2_q = p2_q;
        self.eq_node.high_freq = high_f;
        self.eq_node.high_gain = high_g;
        self.eq_node.low_freq_smoother.reset(low_f);
        self.eq_node.low_gain_smoother.reset(low_g);
        self.eq_node.peak1_freq_smoother.reset(p1_f);
        self.eq_node.peak1_gain_smoother.reset(p1_g);
        self.eq_node.peak1_q_smoother.reset(p1_q);
        self.eq_node.peak2_freq_smoother.reset(p2_f);
        self.eq_node.peak2_gain_smoother.reset(p2_g);
        self.eq_node.peak2_q_smoother.reset(p2_q);
        self.eq_node.high_freq_smoother.reset(high_f);
        self.eq_node.high_gain_smoother.reset(high_g);
    }

    fn apply_comp_curve(
        &mut self,
        [thresh, ratio, attack, release, makeup, knee, sc_hpf]: [f32; 7],
    ) {
        self.comp_node.thresh = thresh;
        self.comp_node.ratio = ratio;
        self.comp_node.attack = attack;
        self.comp_node.release = release;
        self.comp_node.makeup = makeup;
        self.comp_node.knee = knee;
        self.comp_node.sidechain_hpf = sc_hpf;
        self.comp_node.makeup_smoother.set_immediate(makeup);
    }

    fn apply_preset_bundle(
        &mut self,
        mono: [f32; 3],
        eq: [(f32, f32, f32); 4],
        comp: [f32; 7],
        lim_lufs: [f32; 3],
        exc: [f32; 4],
    ) {
        [
            self.mono_maker.crossover,
            self.mono_maker.mono_amount,
            self.mono_maker.stereo_width,
        ] = mono;
        self.apply_eq_curve(eq);
        self.apply_comp_curve(comp);
        self.limiter_node.ceiling = lim_lufs[0];
        self.limiter_node.release = lim_lufs[1];
        self.loudness_node.target_lufs = lim_lufs[2];
        [
            self.exciter_node.freq,
            self.exciter_node.drive,
            self.exciter_node.mix,
            self.exciter_node.bypass,
        ] = exc;
    }

    /// Applies a mastering preset (`0..=5`) and resets override tracking.
    ///
    /// Presets: `0` Default, `1` Club, `2` Warm, `3` Dynamic, `4` Cinematic, `5` Transparent.
    pub fn apply_preset(&mut self, preset_id: f32) {
        self.preset = preset_id;
        self.override_state = PresetOverrideState::Unmodified;
        let id = if preset_id < 0.0 {
            (preset_id - PRESET_ROUNDING_OFFSET) as i32
        } else {
            (preset_id + PRESET_ROUNDING_OFFSET) as i32
        };
        self.balancer_node.enabled = true;
        self.balancer_node.max_high_boost_db = DEFAULT_BAL_MAX_HIGH_BOOST_DB;
        self.balancer_node.max_mid_boost_db = DEFAULT_BAL_MAX_MID_BOOST_DB;
        self.loudness_node.enabled = true;
        self.mono_maker.enabled = true;
        self.maximizer_node.ceiling = MAXIMIZER_CEILING_DBTP;
        self.maximizer_node.drive = MAXIMIZER_DEFAULT_DRIVE_DB;
        match id {
            1 => self.apply_preset_bundle(
                [135.0, 1.0, 1.15],
                [
                    (65.0, 1.5, SHELF_Q_BUTTERWORTH),
                    (280.0, -3.0, 1.2),
                    (4500.0, 3.5, 0.85),
                    (10000.0, 3.5, SHELF_Q_BUTTERWORTH),
                ],
                [-13.0, 1.70, 25.0, 110.0, 3.2, 4.0, 85.0],
                [-0.8, 80.0, -9.5],
                [4200.0, 0.18, 0.08, 0.0],
            ),
            2 => self.apply_preset_bundle(
                [110.0, 1.0, 0.95],
                [
                    (100.0, 1.0, SHELF_Q_BUTTERWORTH),
                    (350.0, -1.5, 0.9),
                    (3200.0, 1.8, 0.8),
                    (8000.0, 1.5, SHELF_Q_BUTTERWORTH),
                ],
                [-12.0, 1.50, 45.0, 240.0, 2.0, 8.0, 60.0],
                [-1.2, 160.0, -11.5],
                [4500.0, 0.20, 0.08, 0.0],
            ),
            3 => self.apply_preset_bundle(
                [95.0, 0.85, 1.0],
                [
                    (80.0, 0.0, SHELF_Q_BUTTERWORTH),
                    (400.0, -1.0, 0.8),
                    (3500.0, 1.2, 0.7),
                    (11000.0, 2.0, SHELF_Q_BUTTERWORTH),
                ],
                [-9.0, 1.25, 55.0, 220.0, 1.5, 10.0, 70.0],
                [-1.5, 180.0, -14.0],
                [5000.0, 0.15, 0.0, 1.0],
            ),
            4 => self.apply_preset_bundle(
                [110.0, 1.0, 1.30],
                [
                    (70.0, 0.8, SHELF_Q_BUTTERWORTH),
                    (300.0, -2.0, 1.0),
                    (4200.0, 2.8, 0.9),
                    (12000.0, 4.0, SHELF_Q_BUTTERWORTH),
                ],
                [-11.5, 1.40, 40.0, 200.0, 2.2, 6.0, 80.0],
                [-1.0, 140.0, -12.5],
                [DEFAULT_EXCITER_FREQ_HZ, 0.30, 0.20, 0.0],
            ),
            5 => self.apply_transparent_preset(),
            _ => self.apply_default_preset(),
        }
    }

    fn apply_transparent_preset(&mut self) {
        self.apply_preset_bundle(
            [
                TRANSPARENT_MONO_CROSSOVER_HZ,
                TRANSPARENT_MONO_AMOUNT,
                TRANSPARENT_MONO_WIDTH,
            ],
            [
                (
                    MASTER_EQ_LOW_FREQ,
                    TRANSPARENT_EQ_GAIN_DB,
                    SHELF_Q_BUTTERWORTH,
                ),
                (
                    MASTER_EQ_PEAK1_FREQ,
                    TRANSPARENT_EQ_GAIN_DB,
                    MASTER_EQ_PEAK1_Q,
                ),
                (
                    MASTER_EQ_PEAK2_FREQ,
                    TRANSPARENT_EQ_GAIN_DB,
                    MASTER_EQ_PEAK2_Q,
                ),
                (
                    MASTER_EQ_HIGH_FREQ,
                    TRANSPARENT_EQ_GAIN_DB,
                    SHELF_Q_BUTTERWORTH,
                ),
            ],
            [
                TRANSPARENT_COMP_THRESH_DB,
                TRANSPARENT_COMP_RATIO,
                TRANSPARENT_COMP_ATTACK_MS,
                TRANSPARENT_COMP_RELEASE_MS,
                TRANSPARENT_COMP_MAKEUP_DB,
                TRANSPARENT_COMP_KNEE_DB,
                TRANSPARENT_COMP_SC_HPF_HZ,
            ],
            [
                TRANSPARENT_CEILING_DB,
                MASTER_LIMITER_RELEASE,
                TRANSPARENT_NOMINAL_LUFS,
            ],
            [DEFAULT_EXCITER_FREQ_HZ, 0.0, 0.0, 1.0],
        );
        self.balancer_node.enabled = false;
        self.loudness_node.enabled = false;
        self.mono_maker.enabled = true;
        self.maximizer_node.ceiling = TRANSPARENT_CEILING_DB;
        self.maximizer_node.drive = TRANSPARENT_MAXIMIZER_DRIVE_DB;
    }

    fn apply_default_preset(&mut self) {
        self.apply_preset_bundle(
            [
                MASTER_MONO_CROSSOVER_HZ,
                MASTER_MONO_AMOUNT,
                MASTER_MONO_WIDTH,
            ],
            [
                (MASTER_EQ_LOW_FREQ, MASTER_EQ_LOW_GAIN, SHELF_Q_BUTTERWORTH),
                (
                    MASTER_EQ_PEAK1_FREQ,
                    MASTER_EQ_PEAK1_GAIN,
                    MASTER_EQ_PEAK1_Q,
                ),
                (
                    MASTER_EQ_PEAK2_FREQ,
                    MASTER_EQ_PEAK2_GAIN,
                    MASTER_EQ_PEAK2_Q,
                ),
                (
                    MASTER_EQ_HIGH_FREQ,
                    MASTER_EQ_HIGH_GAIN,
                    SHELF_Q_BUTTERWORTH,
                ),
            ],
            [
                MASTER_COMP_THRESH,
                MASTER_COMP_RATIO,
                MASTER_COMP_ATTACK,
                MASTER_COMP_RELEASE,
                MASTER_COMP_MAKEUP,
                MASTER_COMP_KNEE,
                MASTER_COMP_SC_HPF,
            ],
            [
                MASTER_LIMITER_CEILING,
                MASTER_LIMITER_RELEASE,
                TARGET_LUFS_DEFAULT,
            ],
            [
                MASTER_EXCITER_FREQ_HZ,
                MASTER_EXCITER_DRIVE,
                MASTER_EXCITER_MIX,
                MASTER_STAGE_BYPASSED,
            ],
        );
        self.balancer_node.enabled = false;
        self.loudness_node.enabled = false;
        self.mono_maker.enabled = true;
        self.maximizer_node.ceiling = MASTER_MAXIMIZER_CEILING_DBTP;
        self.maximizer_node.drive = TRANSPARENT_MAXIMIZER_DRIVE_DB;
    }

    /// Applies a genre or reference mastering preset by name (e.g., `"club"`, `"warm"`,
    /// `"dynamic"`, `"cinematic"`, `"transparent"`).
    pub fn apply_named_preset(&mut self, name: &str) {
        match name.to_ascii_lowercase().as_str() {
            "club" | "edm" | "dance" | "electronic" => self.apply_preset(1.0),
            "warm" | "analog" | "vintage" | "retro" => self.apply_preset(2.0),
            "dynamic" | "acoustic" | "classical" | "jazz" | "folk" => self.apply_preset(3.0),
            "cinematic" | "wide" | "ambient" | "soundtrack" => self.apply_preset(4.0),
            "transparent" | "flat" | "clean" | "reference" | "neutral" => {
                self.apply_preset(PRESET_TRANSPARENT_ID);
            }
            _ => self.apply_preset(0.0),
        }
    }
}
