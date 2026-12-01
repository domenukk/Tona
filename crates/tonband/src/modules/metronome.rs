// Sample-accurate transport clock readout, synthesized metronome click generator,
// and pre-roll count-in (`M1.7`).

use alloc::{format, string::String};
use core::f32::consts::{FRAC_PI_2, TAU};

use serde::{Deserialize, Serialize};

/// Accented bar downbeat carrier frequency in Hz (`1200 Hz`).
pub const METRONOME_DOWNBEAT_FREQ_HZ: f32 = 1200.0;

/// Normal beat click carrier frequency in Hz (`800 Hz`).
pub const METRONOME_BEAT_FREQ_HZ: f32 = 800.0;

/// Initial pitch-drop transient offset above [`METRONOME_DOWNBEAT_FREQ_HZ`] on bar downbeats (`+360 Hz`).
pub const METRONOME_DOWNBEAT_PITCH_DROP_HZ: f32 = 360.0;

/// Time constant in seconds for the fast downbeat pitch-drop transient (`0.8 ms`).
const DOWNBEAT_PITCH_TAU_SECS: f32 = 0.0008;

/// Exponential amplitude decay time constant in seconds for accented bar downbeats (`18 ms`).
const DOWNBEAT_AMP_TAU_SECS: f32 = 0.018;

/// Exponential amplitude decay time constant in seconds for normal beat clicks (`14 ms`).
const BEAT_AMP_TAU_SECS: f32 = 0.014;

/// Maximum duration in seconds of a downbeat click envelope (`75 ms`).
const DOWNBEAT_MAX_DURATION_SECS: f32 = 0.075;

/// Maximum duration in seconds of a normal beat click envelope (`60 ms`).
const BEAT_MAX_DURATION_SECS: f32 = 0.060;

/// Relative linear peak amplitude of a normal beat click compared to an accented bar downbeat (`0.75`).
pub const METRONOME_BEAT_RELATIVE_GAIN: f32 = 0.75;

/// Supported pre-roll count-in bar lengths (`0`, `1`, `2`, or `4` bars).
pub const VALID_COUNT_IN_BARS: [u8; 4] = [0, 1, 2, 4];

/// Maximum number of click events recorded per rendered audio block without heap allocation.
pub const MAX_EVENTS_PER_BLOCK: usize = 16;

/// Converts decibels (`dB`) to a linear amplitude multiplier (`10^(db / 20)`).
#[inline]
#[must_use]
pub fn db_to_linear_gain(gain_db: f32) -> f32 {
    if gain_db <= -120.0 {
        0.0
    } else {
        libm::powf(10.0, gain_db / 20.0)
    }
}

/// Immutable readout of the sample-accurate transport clock at a specific hardware sample position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransportClockSnapshot {
    /// Monotonic hardware sample position (`0` at transport start).
    pub sample_pos: u64,
    /// Audio hardware sample rate in Hz.
    pub sample_rate: f32,
    /// Active tempo in quarter-note beats per minute.
    pub bpm: f64,
    /// Active time signature numerator (beats per bar, e.g. `4` or `7`).
    pub meter_numerator: u8,
    /// Active time signature denominator (beat unit, e.g. `4` or `8`).
    pub meter_denominator: u8,
    /// Continuous 0-based quarter-note beat position (`(sample_pos / sample_rate) * (bpm / 60.0)`).
    pub current_beat: f64,
    /// 1-based `(bar, beat, sixteenth)` musical position tuple (e.g. `(11, 4, 2)`).
    pub bar_beat_sixteenth: (u32, u32, u32),
    /// Elapsed wall-clock playback time in milliseconds (`(sample_pos / sample_rate) * 1000.0`).
    pub elapsed_time_ms: f64,
}

impl TransportClockSnapshot {
    /// Formats `bar_beat_sixteenth` as `"bar.beat.sixteenth"` (e.g. `"11.4.2"`).
    #[must_use]
    pub fn format_bar_beat_sixteenth(&self) -> String {
        SampleTransportClock::format_bars_beats_sixteenths(self.bar_beat_sixteenth)
    }

    /// Formats `elapsed_time_ms` as `"mm:ss.ms"` with 3-digit milliseconds (e.g. `"01:30.250"`).
    #[must_use]
    pub fn format_mm_ss_ms(&self) -> String {
        SampleTransportClock::format_time_mm_ss_ms(self.elapsed_time_ms)
    }
}

/// Sample-accurate transport clock (`M1.7`).
///
/// Derives `current_beat`, 1-based `bar_beat_sixteenth`, and `elapsed_time_ms` (`mm:ss.ms`)
/// directly from the hardware sample counter `sample_pos: u64`, `sample_rate: f32`, and `bpm: f64`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SampleTransportClock {
    sample_pos: u64,
    sample_rate: f32,
    bpm: f64,
    meter_numerator: u8,
    meter_denominator: u8,
}

impl SampleTransportClock {
    /// Creates a new [`SampleTransportClock`] at `sample_pos = 0`.
    #[inline]
    #[must_use]
    pub const fn new(
        sample_rate: f32,
        bpm: f64,
        meter_numerator: u8,
        meter_denominator: u8,
    ) -> Self {
        let valid_sr = if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        };
        let valid_bpm = if bpm > 0.0 { bpm } else { 120.0 };
        let valid_num = if meter_numerator > 0 {
            meter_numerator
        } else {
            4
        };
        let valid_den = if meter_denominator > 0 {
            meter_denominator
        } else {
            4
        };
        Self {
            sample_pos: 0,
            sample_rate: valid_sr,
            bpm: valid_bpm,
            meter_numerator: valid_num,
            meter_denominator: valid_den,
        }
    }

    /// Creates a new [`SampleTransportClock`] in `4/4` time at `sample_pos = 0`.
    #[inline]
    #[must_use]
    pub const fn with_4_4(sample_rate: f32, bpm: f64) -> Self {
        Self::new(sample_rate, bpm, 4, 4)
    }

    /// Returns the current hardware sample counter.
    #[inline]
    #[must_use]
    pub const fn sample_pos(&self) -> u64 {
        self.sample_pos
    }

    /// Returns the configured sample rate in Hz.
    #[inline]
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns the active tempo in quarter-note beats per minute.
    #[inline]
    #[must_use]
    pub const fn bpm(&self) -> f64 {
        self.bpm
    }

    /// Returns the active time signature `(numerator, denominator)`.
    #[inline]
    #[must_use]
    pub const fn meter(&self) -> (u8, u8) {
        (self.meter_numerator, self.meter_denominator)
    }

    /// Updates the sample rate in Hz.
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate > 0.0 {
            self.sample_rate = sample_rate;
        }
    }

    /// Updates the tempo in BPM.
    #[inline]
    pub fn set_bpm(&mut self, bpm: f64) {
        if bpm > 0.0 {
            self.bpm = bpm;
        }
    }

    /// Updates the active time signature `(numerator, denominator)`.
    #[inline]
    pub const fn set_meter(&mut self, numerator: u8, denominator: u8) {
        if numerator > 0 && denominator > 0 {
            self.meter_numerator = numerator;
            self.meter_denominator = denominator;
        }
    }

    /// Sets the hardware sample position directly and returns the updated [`TransportClockSnapshot`].
    #[inline]
    pub fn seek_sample(&mut self, sample_pos: u64) -> TransportClockSnapshot {
        self.sample_pos = sample_pos;
        self.snapshot()
    }

    /// Seeks to a 0-based quarter-note beat position and returns the updated [`TransportClockSnapshot`].
    #[inline]
    pub fn seek_beat(&mut self, beat: f64) -> TransportClockSnapshot {
        let clamped_beat = beat.max(0.0);
        let spb = Self::samples_per_quarter_beat(self.sample_rate, self.bpm);
        self.sample_pos = libm::floor(clamped_beat * spb + 0.5) as u64;
        self.snapshot()
    }

    /// Advances the hardware sample counter by `frames` samples and returns the new [`TransportClockSnapshot`].
    #[inline]
    pub fn advance_samples(&mut self, frames: u64) -> TransportClockSnapshot {
        self.sample_pos = self.sample_pos.saturating_add(frames);
        self.snapshot()
    }

    /// Computes a [`TransportClockSnapshot`] for the clock's current `sample_pos`.
    #[inline]
    #[must_use]
    pub fn snapshot(&self) -> TransportClockSnapshot {
        self.evaluate_at_sample(self.sample_pos)
    }

    /// Evaluates the transport clock at an arbitrary `sample_pos` without mutating `self`.
    #[inline]
    #[must_use]
    pub fn evaluate_at_sample(&self, sample_pos: u64) -> TransportClockSnapshot {
        let current_beat = Self::compute_current_beat(sample_pos, self.sample_rate, self.bpm);
        let bar_beat_sixteenth = Self::compute_bar_beat_sixteenth(
            sample_pos,
            self.sample_rate,
            self.bpm,
            self.meter_numerator,
            self.meter_denominator,
        );
        let elapsed_time_ms = Self::compute_elapsed_time_ms(sample_pos, self.sample_rate);
        TransportClockSnapshot {
            sample_pos,
            sample_rate: self.sample_rate,
            bpm: self.bpm,
            meter_numerator: self.meter_numerator,
            meter_denominator: self.meter_denominator,
            current_beat,
            bar_beat_sixteenth,
            elapsed_time_ms,
        }
    }

    /// Returns the continuous 0-based quarter-note beat position at `self.sample_pos`.
    #[inline]
    #[must_use]
    pub fn current_beat(&self) -> f64 {
        Self::compute_current_beat(self.sample_pos, self.sample_rate, self.bpm)
    }

    /// Returns the 1-based `(bar, beat, sixteenth)` position at `self.sample_pos`.
    #[inline]
    #[must_use]
    pub fn bar_beat_sixteenth(&self) -> (u32, u32, u32) {
        Self::compute_bar_beat_sixteenth(
            self.sample_pos,
            self.sample_rate,
            self.bpm,
            self.meter_numerator,
            self.meter_denominator,
        )
    }

    /// Returns the elapsed playback time in milliseconds at `self.sample_pos`.
    #[inline]
    #[must_use]
    pub fn elapsed_time_ms(&self) -> f64 {
        Self::compute_elapsed_time_ms(self.sample_pos, self.sample_rate)
    }

    /// Formats the current 1-based bar, beat, and sixteenth as `"bar.beat.sixteenth"` (e.g. `"11.4.2"`).
    #[must_use]
    pub fn format_bar_beat_sixteenth(&self) -> String {
        Self::format_bars_beats_sixteenths(self.bar_beat_sixteenth())
    }

    /// Formats the current elapsed time as `"mm:ss.ms"` (e.g. `"00:00.500"`).
    #[must_use]
    pub fn format_mm_ss_ms(&self) -> String {
        Self::format_time_mm_ss_ms(self.elapsed_time_ms())
    }

    /// Computes the number of audio samples per quarter-note beat (`sample_rate * 60.0 / bpm`).
    #[inline]
    #[must_use]
    pub fn samples_per_quarter_beat(sample_rate: f32, bpm: f64) -> f64 {
        let sr = f64::from(if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        });
        let safe_bpm = if bpm > 0.0 { bpm } else { 120.0 };
        sr * (60.0 / safe_bpm)
    }

    /// Computes the number of audio samples per meter beat (`samples_per_quarter_beat * (4.0 / meter_denominator)`).
    #[inline]
    #[must_use]
    pub fn samples_per_meter_beat(sample_rate: f32, bpm: f64, meter_denominator: u8) -> f64 {
        let den = f64::from(meter_denominator.max(1));
        Self::samples_per_quarter_beat(sample_rate, bpm) * (4.0 / den)
    }

    /// Computes the number of audio samples per bar (`samples_per_meter_beat * meter_numerator`).
    #[inline]
    #[must_use]
    pub fn samples_per_bar(
        sample_rate: f32,
        bpm: f64,
        meter_numerator: u8,
        meter_denominator: u8,
    ) -> f64 {
        let num = f64::from(meter_numerator.max(1));
        Self::samples_per_meter_beat(sample_rate, bpm, meter_denominator) * num
    }

    /// Computes continuous 0-based quarter-note beats from `sample_pos`, `sample_rate`, and `bpm`.
    #[inline]
    #[must_use]
    pub fn compute_current_beat(sample_pos: u64, sample_rate: f32, bpm: f64) -> f64 {
        let sr = f64::from(if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        });
        let safe_bpm = if bpm > 0.0 { bpm } else { 120.0 };
        ((sample_pos as f64) / sr) * (safe_bpm / 60.0)
    }

    /// Computes 1-based `(bar, beat, sixteenth)` from `sample_pos`, `sample_rate`, `bpm`, and meter.
    ///
    /// * In `4/4`, each bar has 4 quarter-note beats (`1..=4`) and each beat has 4 sixteenths (`1..=4`).
    /// * In `7/8`, each bar has 7 eighth-note beats (`1..=7`) and each eighth-note beat has 2 sixteenths (`1..=2`).
    #[inline]
    #[must_use]
    pub fn compute_bar_beat_sixteenth(
        sample_pos: u64,
        sample_rate: f32,
        bpm: f64,
        meter_numerator: u8,
        meter_denominator: u8,
    ) -> (u32, u32, u32) {
        let num = u32::from(meter_numerator.max(1));
        let den = u32::from(meter_denominator.max(1));
        let current_beat = Self::compute_current_beat(sample_pos, sample_rate, bpm);

        // Length of 1 meter beat in quarter notes (1.0 for x/4, 0.5 for x/8, 2.0 for x/2).
        let beat_unit_quarters = 4.0 / f64::from(den);
        let total_meter_beats = (current_beat / beat_unit_quarters) + 1.0e-9;

        let bar_0 = libm::floor(total_meter_beats / f64::from(num)) as u32;
        let beat_in_bar_f = total_meter_beats - f64::from(bar_0) * f64::from(num);
        let beat_0 = (libm::floor(beat_in_bar_f) as u32).min(num - 1);

        let completed_meter_beats = f64::from(bar_0 * num + beat_0);
        let rem_quarters = (current_beat - completed_meter_beats * beat_unit_quarters).max(0.0);
        let sixteenths_per_beat = (16 / den).max(1);
        let sixteenth_0 =
            (libm::floor(rem_quarters / 0.25 + 1.0e-9) as u32).min(sixteenths_per_beat - 1);

        (bar_0 + 1, beat_0 + 1, sixteenth_0 + 1)
    }

    /// Computes elapsed playback time in milliseconds (`(sample_pos / sample_rate) * 1000.0`).
    #[inline]
    #[must_use]
    pub fn compute_elapsed_time_ms(sample_pos: u64, sample_rate: f32) -> f64 {
        let sr = f64::from(if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        });
        ((sample_pos as f64) * 1000.0) / sr
    }

    /// Formats `elapsed_time_ms` as `"mm:ss.ms"` with 2-digit minutes, 2-digit seconds, and 3-digit milliseconds.
    #[must_use]
    pub fn format_time_mm_ss_ms(elapsed_time_ms: f64) -> String {
        let clamped_ms = elapsed_time_ms.max(0.0);
        let total_ms = libm::floor(clamped_ms + 0.5) as u64;
        let minutes = total_ms / 60_000;
        let seconds = (total_ms % 60_000) / 1_000;
        let millis = total_ms % 1_000;
        format!("{minutes:02}:{seconds:02}.{millis:03}")
    }

    /// Formats a 1-based `(bar, beat, sixteenth)` tuple as `"bar.beat.sixteenth"`.
    #[must_use]
    pub fn format_bars_beats_sixteenths(bar_beat_sixteenth: (u32, u32, u32)) -> String {
        let (bar, beat, sixteenth) = bar_beat_sixteenth;
        format!("{bar}.{beat}.{sixteenth}")
    }
}

/// Metadata describing a single sample-accurate metronome click onset within a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MetronomeClickEvent {
    /// Exact global sample index where this click was triggered.
    pub sample_pos: u64,
    /// Zero-based sample offset inside the rendered block (`0..frames`).
    pub block_frame_offset: usize,
    /// `true` if this is an accented bar downbeat (`1200 Hz`), `false` if a normal beat (`800 Hz`).
    pub is_downbeat: bool,
    /// `true` if this click occurred during the pre-roll count-in phase prior to bar 1.
    pub is_count_in: bool,
    /// 1-based bar index (within count-in if `is_count_in`, otherwise within the song).
    pub bar: u32,
    /// 1-based beat index within the bar (`1..=meter_numerator`).
    pub beat: u32,
}

/// Real-time sample-accurate synthesized metronome click generator (`M1.7`).
///
/// Generates accented bar downbeat clicks (`1200 Hz` sine with fast exponential amplitude +
/// pitch-drop transient envelope) and normal beat clicks (`800 Hz` sine with exponential decay)
/// aligned to exact bar/beat sample boundaries, with independent `gain_db`, `enabled` (`Click`
/// toggle), and configurable `count_in_bars` (`0`, `1`, `2`, or `4` bars of pre-roll count-in).
#[derive(Debug, Clone)]
pub struct MetronomeClickGenerator {
    sample_rate: f32,
    bpm: f64,
    meter_numerator: u8,
    meter_denominator: u8,
    gain_db: f32,
    linear_gain: f32,
    enabled: bool,
    count_in_bars: u8,
    sample_pos: u64,
    active_click: bool,
    active_is_downbeat: bool,
    active_click_age_samples: u64,
    phase: f32,
    last_events: [MetronomeClickEvent; MAX_EVENTS_PER_BLOCK],
    last_event_count: usize,
}

impl MetronomeClickGenerator {
    /// Creates a new enabled [`MetronomeClickGenerator`] in `4/4` time at `0.0 dB` gain and `0` count-in bars.
    #[must_use]
    pub fn new(sample_rate: f32, bpm: f64) -> Self {
        Self::with_config(sample_rate, bpm, 4, 4, 0.0, true, 0)
    }

    /// Creates a [`MetronomeClickGenerator`] with full initial configuration.
    #[must_use]
    pub fn with_config(
        sample_rate: f32,
        bpm: f64,
        meter_numerator: u8,
        meter_denominator: u8,
        gain_db: f32,
        enabled: bool,
        count_in_bars: u8,
    ) -> Self {
        let valid_sr = if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        };
        let valid_bpm = if bpm > 0.0 { bpm } else { 120.0 };
        let valid_num = meter_numerator.max(1);
        let valid_den = meter_denominator.max(1);
        let sanitized_count_in = Self::sanitize_count_in_bars(count_in_bars);
        Self {
            sample_rate: valid_sr,
            bpm: valid_bpm,
            meter_numerator: valid_num,
            meter_denominator: valid_den,
            gain_db,
            linear_gain: db_to_linear_gain(gain_db),
            enabled,
            count_in_bars: sanitized_count_in,
            sample_pos: 0,
            active_click: false,
            active_is_downbeat: false,
            active_click_age_samples: 0,
            phase: FRAC_PI_2,
            last_events: [MetronomeClickEvent::default(); MAX_EVENTS_PER_BLOCK],
            last_event_count: 0,
        }
    }

    /// Normalizes a requested count-in bar count to the valid set `{0, 1, 2, 4}`.
    #[inline]
    #[must_use]
    pub const fn sanitize_count_in_bars(bars: u8) -> u8 {
        match bars {
            0 => 0,
            1 => 1,
            2 => 2,
            3.. => 4,
        }
    }

    /// Returns whether the metronome `Click` toggle is enabled.
    #[inline]
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Sets the metronome `Click` toggle (`enabled`).
    #[inline]
    pub const fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.active_click = false;
        }
    }

    /// Returns the independent metronome gain in dB.
    #[inline]
    #[must_use]
    pub const fn gain_db(&self) -> f32 {
        self.gain_db
    }

    /// Returns the cached linear gain multiplier corresponding to [`Self::gain_db`].
    #[inline]
    #[must_use]
    pub const fn linear_gain(&self) -> f32 {
        self.linear_gain
    }

    /// Sets the independent metronome gain in dB (`-120.0..=+12.0`).
    #[inline]
    pub fn set_gain_db(&mut self, gain_db: f32) {
        self.gain_db = gain_db;
        self.linear_gain = db_to_linear_gain(gain_db);
    }

    /// Returns the configured sample rate in Hz.
    #[inline]
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Sets the audio sample rate in Hz.
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate > 0.0 {
            self.sample_rate = sample_rate;
        }
    }

    /// Returns the active tempo in quarter-note beats per minute.
    #[inline]
    #[must_use]
    pub const fn bpm(&self) -> f64 {
        self.bpm
    }

    /// Updates the active tempo in quarter-note beats per minute.
    #[inline]
    pub fn set_bpm(&mut self, bpm: f64) {
        if bpm > 0.0 {
            self.bpm = bpm;
        }
    }

    /// Returns the active time signature `(numerator, denominator)`.
    #[inline]
    #[must_use]
    pub const fn meter(&self) -> (u8, u8) {
        (self.meter_numerator, self.meter_denominator)
    }

    /// Updates the active time signature `(numerator, denominator)`.
    #[inline]
    pub const fn set_meter(&mut self, numerator: u8, denominator: u8) {
        if numerator > 0 && denominator > 0 {
            self.meter_numerator = numerator;
            self.meter_denominator = denominator;
        }
    }

    /// Returns the configured pre-roll count-in length in bars (`0`, `1`, `2`, or `4`).
    #[inline]
    #[must_use]
    pub const fn count_in_bars(&self) -> u8 {
        self.count_in_bars
    }

    /// Sets the pre-roll count-in length in bars (`0`, `1`, `2`, or `4`).
    ///
    /// Returns `true` if `bars` was an exact member of [`VALID_COUNT_IN_BARS`], or `false`
    /// if it was clamped to the nearest valid bar count.
    #[inline]
    pub const fn set_count_in_bars(&mut self, bars: u8) -> bool {
        let is_exact = matches!(bars, 0 | 1 | 2 | 4);
        self.count_in_bars = Self::sanitize_count_in_bars(bars);
        is_exact
    }

    /// Returns the total number of meter beats in the configured pre-roll count-in.
    #[inline]
    #[must_use]
    pub const fn count_in_beats(&self) -> u32 {
        (self.count_in_bars as u32) * (self.meter_numerator as u32)
    }

    /// Returns the total duration of the configured pre-roll count-in in quarter-note beats.
    #[inline]
    #[must_use]
    pub fn count_in_duration_quarter_beats(&self) -> f64 {
        let beat_unit_quarters = 4.0 / f64::from(self.meter_denominator.max(1));
        f64::from(self.count_in_beats()) * beat_unit_quarters
    }

    /// Returns the exact sample duration of the configured pre-roll count-in before bar 1.
    #[inline]
    #[must_use]
    pub fn count_in_duration_samples(&self) -> u64 {
        if self.count_in_bars == 0 {
            return 0;
        }
        let spb = SampleTransportClock::samples_per_meter_beat(
            self.sample_rate,
            self.bpm,
            self.meter_denominator,
        );
        libm::floor(f64::from(self.count_in_beats()) * spb + 0.5) as u64
    }

    /// Returns `true` if `total_elapsed_samples` is still within the pre-roll count-in window before bar 1.
    #[inline]
    #[must_use]
    pub fn is_in_count_in(&self, total_elapsed_samples: u64) -> bool {
        total_elapsed_samples < self.count_in_duration_samples()
    }

    /// Converts `total_elapsed_samples` into a signed song sample position.
    ///
    /// Values `< 0` indicate pre-roll count-in and `0` corresponds to Bar 1, Beat 1.
    #[inline]
    #[must_use]
    pub fn song_sample_pos(&self, total_elapsed_samples: u64) -> i64 {
        (total_elapsed_samples as i64) - (self.count_in_duration_samples() as i64)
    }

    /// Evaluates the [`TransportClockSnapshot`] for the song timeline after subtracting any pre-roll count-in.
    ///
    /// During count-in (`total_elapsed_samples < count_in_duration_samples()`), returns `None`.
    /// Once count-in completes (`total_elapsed_samples >= count_in_duration_samples()`), returns `Some`
    /// with `sample_pos = 0` at Bar 1, Beat 1.
    #[inline]
    #[must_use]
    pub fn song_clock_snapshot(
        &self,
        total_elapsed_samples: u64,
    ) -> Option<TransportClockSnapshot> {
        let count_in_samples = self.count_in_duration_samples();
        if total_elapsed_samples < count_in_samples {
            return None;
        }
        let song_samples = total_elapsed_samples - count_in_samples;
        let clock = SampleTransportClock::new(
            self.sample_rate,
            self.bpm,
            self.meter_numerator,
            self.meter_denominator,
        );
        Some(clock.evaluate_at_sample(song_samples))
    }

    /// Returns the slice of click onset events triggered during the most recent `render_block` call.
    #[inline]
    #[must_use]
    pub fn last_block_events(&self) -> &[MetronomeClickEvent] {
        &self.last_events[..self.last_event_count]
    }

    /// Resets the internal sample position and oscillator/envelope state.
    #[inline]
    pub const fn reset(&mut self) {
        self.sample_pos = 0;
        self.active_click = false;
        self.active_is_downbeat = false;
        self.active_click_age_samples = 0;
        self.phase = FRAC_PI_2;
        self.last_event_count = 0;
    }

    /// Seeks the internal sample counter to `sample_pos`.
    #[inline]
    pub const fn seek_sample(&mut self, sample_pos: u64) {
        self.sample_pos = sample_pos;
        self.active_click = false;
        self.active_click_age_samples = 0;
    }

    /// Renders a block of `out_mono.len()` samples starting at `self.sample_pos` and advances `self.sample_pos`.
    ///
    /// Returns the number of click onsets triggered in this block. Performs **zero heap allocations**.
    #[inline]
    pub fn render_next_block(&mut self, out_mono: &mut [f32]) -> usize {
        let start = self.sample_pos;
        let count = self.render_block(start, out_mono);
        self.sample_pos = start.saturating_add(out_mono.len() as u64);
        count
    }

    /// Renders `out_mono.len()` samples of the metronome click track starting at `start_sample`.
    ///
    /// Returns the number of click onsets triggered during this block.
    /// Performs **zero heap allocations** on the real-time audio thread.
    pub fn render_block(&mut self, start_sample: u64, out_mono: &mut [f32]) -> usize {
        self.last_event_count = 0;

        if !self.enabled || self.linear_gain <= 0.0 {
            out_mono.fill(0.0);
            return 0;
        }

        let spb = SampleTransportClock::samples_per_meter_beat(
            self.sample_rate,
            self.bpm,
            self.meter_denominator,
        );
        let num = u64::from(self.meter_numerator.max(1));
        let count_in_beats = u64::from(self.count_in_beats());

        // If `render_block` was called after a seek or fresh start mid-click, synchronize active click state
        if start_sample == 0 {
            self.active_click = false;
        }

        for (frame_offset, out_slot) in out_mono.iter_mut().enumerate() {
            let s = start_sample + (frame_offset as u64);

            // Determine nearest beat index `k` and its exact rounded trigger sample boundary
            let k = libm::floor(((s as f64) + 0.5) / spb) as u64;
            let trigger_sample = libm::floor((k as f64) * spb + 0.5) as u64;

            if trigger_sample == s {
                let is_downbeat = k.is_multiple_of(num);
                let is_count_in = k < count_in_beats;
                let (bar, beat) = if is_count_in {
                    (((k / num) as u32) + 1, ((k % num) as u32) + 1)
                } else {
                    let song_beat_k = k - count_in_beats;
                    (
                        ((song_beat_k / num) as u32) + 1,
                        ((song_beat_k % num) as u32) + 1,
                    )
                };

                self.active_click = true;
                self.active_is_downbeat = is_downbeat;
                self.active_click_age_samples = 0;
                // Start at cosine peak phase (`PI / 2`) so the exact boundary sample `trigger_sample` has immediate peak attack
                self.phase = FRAC_PI_2;

                if self.last_event_count < MAX_EVENTS_PER_BLOCK {
                    self.last_events[self.last_event_count] = MetronomeClickEvent {
                        sample_pos: s,
                        block_frame_offset: frame_offset,
                        is_downbeat,
                        is_count_in,
                        bar,
                        beat,
                    };
                    self.last_event_count += 1;
                }
            }

            if self.active_click {
                *out_slot = self.synthesize_active_click_sample();
            } else {
                *out_slot = 0.0;
            }
        }

        self.last_event_count
    }

    /// Mixes the synthesized metronome click track additively into stereo `out_left` and `out_right` buffers.
    ///
    /// Returns the number of click onsets triggered during this block.
    /// Performs **zero heap allocations** on the real-time audio thread.
    pub fn mix_into_stereo(
        &mut self,
        start_sample: u64,
        out_left: &mut [f32],
        out_right: &mut [f32],
    ) -> usize {
        self.last_event_count = 0;
        let frames = out_left.len().min(out_right.len());
        if !self.enabled || self.linear_gain <= 0.0 || frames == 0 {
            return 0;
        }

        let spb = SampleTransportClock::samples_per_meter_beat(
            self.sample_rate,
            self.bpm,
            self.meter_denominator,
        );
        let num = u64::from(self.meter_numerator.max(1));
        let count_in_beats = u64::from(self.count_in_beats());

        if start_sample == 0 {
            self.active_click = false;
        }

        for frame_offset in 0..frames {
            let s = start_sample + (frame_offset as u64);
            let k = libm::floor(((s as f64) + 0.5) / spb) as u64;
            let trigger_sample = libm::floor((k as f64) * spb + 0.5) as u64;

            if trigger_sample == s {
                let is_downbeat = k.is_multiple_of(num);
                let is_count_in = k < count_in_beats;
                let (bar, beat) = if is_count_in {
                    (((k / num) as u32) + 1, ((k % num) as u32) + 1)
                } else {
                    let song_beat_k = k - count_in_beats;
                    (
                        ((song_beat_k / num) as u32) + 1,
                        ((song_beat_k % num) as u32) + 1,
                    )
                };

                self.active_click = true;
                self.active_is_downbeat = is_downbeat;
                self.active_click_age_samples = 0;
                self.phase = FRAC_PI_2;

                if self.last_event_count < MAX_EVENTS_PER_BLOCK {
                    self.last_events[self.last_event_count] = MetronomeClickEvent {
                        sample_pos: s,
                        block_frame_offset: frame_offset,
                        is_downbeat,
                        is_count_in,
                        bar,
                        beat,
                    };
                    self.last_event_count += 1;
                }
            }

            if self.active_click {
                let click_sample = self.synthesize_active_click_sample();
                out_left[frame_offset] += click_sample;
                out_right[frame_offset] += click_sample;
            }
        }

        self.last_event_count
    }

    #[inline]
    fn synthesize_active_click_sample(&mut self) -> f32 {
        let t = (self.active_click_age_samples as f32) / self.sample_rate;
        let max_dur = if self.active_is_downbeat {
            DOWNBEAT_MAX_DURATION_SECS
        } else {
            BEAT_MAX_DURATION_SECS
        };

        if t >= max_dur {
            self.active_click = false;
            return 0.0;
        }

        let (inst_freq, amp_env) = if self.active_is_downbeat {
            // 1200 Hz carrier + fast exponential pitch-drop transient on bar downbeat
            let pitch_env = if self.active_click_age_samples == 0 {
                0.0
            } else {
                METRONOME_DOWNBEAT_PITCH_DROP_HZ * libm::expf(-t / DOWNBEAT_PITCH_TAU_SECS)
            };
            let freq = if t < 0.0015 {
                METRONOME_DOWNBEAT_FREQ_HZ + pitch_env
            } else {
                METRONOME_DOWNBEAT_FREQ_HZ
            };
            let norm_t = t / max_dur;
            let window_tail = 1.0 - norm_t * norm_t * norm_t * norm_t;
            let env = libm::expf(-t / DOWNBEAT_AMP_TAU_SECS) * window_tail;
            (freq, env)
        } else {
            // 800 Hz carrier with exponential decay on normal beats
            let norm_t = t / max_dur;
            let window_tail = 1.0 - norm_t * norm_t * norm_t * norm_t;
            let env =
                METRONOME_BEAT_RELATIVE_GAIN * libm::expf(-t / BEAT_AMP_TAU_SECS) * window_tail;
            (METRONOME_BEAT_FREQ_HZ, env)
        };

        let sample = libm::sinf(self.phase) * amp_env * self.linear_gain;
        self.phase += TAU * inst_freq / self.sample_rate;
        if self.phase >= TAU {
            self.phase -= TAU;
        }
        self.active_click_age_samples += 1;
        sample
    }
}
