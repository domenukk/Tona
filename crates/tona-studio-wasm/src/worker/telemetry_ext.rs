//! Real-time `AudioWorklet` telemetry ingestion and 60 Hz [`ServerEnvelope::RealtimeTelemetry`]
//! frame generation for [`WasmStudioWorker`] (`M27.2`).

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::{
    ids::{Beat, Db},
    server::{ActiveSourceSpanDto, ServerEnvelope},
};

use super::{SILENCE_DB, WasmStudioWorker, encode_server_envelope};

/// Number of scalar header floats in the `ML.78` binary telemetry layout.
pub const BINARY_TELEMETRY_HEADER_LEN: usize = 12;
/// Number of waveform samples per scope channel (`mono`, `left`, `right`) in binary telemetry.
pub const BINARY_TELEMETRY_SCOPE_LEN: usize = 128;
/// Number of normalized `[0.0, 1.0]` FFT spectrum bins in binary telemetry.
pub const BINARY_TELEMETRY_SPECTRUM_LEN: usize = 64;
/// Total fixed float length (`460`) of the `ML.78` zero-allocation base binary telemetry buffer.
pub const BINARY_TELEMETRY_F32_LEN: usize =
    BINARY_TELEMETRY_HEADER_LEN + BINARY_TELEMETRY_SCOPE_LEN * 3 + BINARY_TELEMETRY_SPECTRUM_LEN;

/// Extended `768`-float binary telemetry layout (`[0..460]` base + `[460..768]` per-track peaks,
/// compressor GR, modulation arcs, per-track EQ RTA, and active source spans) (`M41.4`).
pub const EXTENDED_BINARY_TELEMETRY_F32_LEN: usize = 768;

const TELEM_IDX_CURRENT_BEAT: usize = 0;
const TELEM_IDX_BPM: usize = 1;
const TELEM_IDX_PEAK_L: usize = 2;
const TELEM_IDX_PEAK_R: usize = 3;
const TELEM_IDX_RMS: usize = 4;
const TELEM_IDX_LOOP_LENGTH_BEATS: usize = 7;
const TELEM_IDX_PHASE_CORRELATION: usize = 8;
const TELEM_IDX_MOMENTARY_LUFS: usize = 9;
const TELEM_IDX_SHORT_TERM_LUFS: usize = 10;
const TELEM_IDX_INTEGRATED_LUFS: usize = 11;

const TELEM_OFFSET_MONO_SCOPE: usize = BINARY_TELEMETRY_HEADER_LEN;
const TELEM_OFFSET_LEFT_SCOPE: usize = TELEM_OFFSET_MONO_SCOPE + BINARY_TELEMETRY_SCOPE_LEN;
const TELEM_OFFSET_RIGHT_SCOPE: usize = TELEM_OFFSET_LEFT_SCOPE + BINARY_TELEMETRY_SCOPE_LEN;
const TELEM_OFFSET_SPECTRUM: usize = TELEM_OFFSET_RIGHT_SCOPE + BINARY_TELEMETRY_SCOPE_LEN;

const TELEM_IDX_TRACK_METER_COUNT: usize = BINARY_TELEMETRY_F32_LEN;
const TELEM_IDX_COMP_GR_COUNT: usize = BINARY_TELEMETRY_F32_LEN + 1;
const TELEM_IDX_MOD_ARC_COUNT: usize = BINARY_TELEMETRY_F32_LEN + 2;
const TELEM_IDX_ACTIVE_SPAN_COUNT: usize = BINARY_TELEMETRY_F32_LEN + 3;
const TELEM_MAX_TRACK_METERS: usize = 32;
const TELEM_TRACK_PEAK_STRIDE: usize = 2;
const TELEM_OFFSET_TRACK_PEAKS: usize = BINARY_TELEMETRY_F32_LEN + 4;
const TELEM_MAX_COMP_SLOTS: usize = 16;
const TELEM_OFFSET_COMP_GR: usize =
    TELEM_OFFSET_TRACK_PEAKS + TELEM_MAX_TRACK_METERS * TELEM_TRACK_PEAK_STRIDE;
const TELEM_MAX_MOD_ARCS: usize = 16;
const TELEM_MOD_ARC_STRIDE: usize = 4;
const TELEM_OFFSET_MOD_ARCS: usize = TELEM_OFFSET_COMP_GR + TELEM_MAX_COMP_SLOTS;
const TELEM_TRACK_EQ_SPECTRUM_LEN: usize = 64;
const TELEM_OFFSET_TRACK_EQ_SPECTRUM: usize =
    TELEM_OFFSET_MOD_ARCS + TELEM_MAX_MOD_ARCS * TELEM_MOD_ARC_STRIDE;
const TELEM_MAX_ACTIVE_SPANS: usize = 32;
const TELEM_ACTIVE_SPAN_STRIDE: usize = 3;
const TELEM_OFFSET_ACTIVE_SPANS: usize =
    TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN;

const LINEAR_AMPLITUDE_FLOOR: f32 = 1.0e-6;
const LINEAR_TO_DB_SCALE: f32 = 20.0;
const MAX_TELEMETRY_DB: f32 = 24.0;
const MIN_VALID_BPM: f64 = 20.0;
const MAX_VALID_BPM: f64 = 999.0;

const fn default_silence_db() -> f32 {
    SILENCE_DB
}

fn copy_sanitized_f32_slice(dst: &mut Vec<f32>, src: &[f32], non_finite_fallback: f32) {
    dst.clear();
    if dst.capacity() < src.len() {
        dst.reserve(src.len() - dst.capacity());
    }
    for &sample in src {
        dst.push(if sample.is_finite() {
            sample
        } else {
            non_finite_fallback
        });
    }
}

fn linear_to_clamped_db(linear: f32) -> f32 {
    if linear.is_finite() && linear > LINEAR_AMPLITUDE_FLOOR {
        (LINEAR_TO_DB_SCALE * linear.log10()).clamp(SILENCE_DB, MAX_TELEMETRY_DB)
    } else {
        SILENCE_DB
    }
}

/// Real-time telemetry snapshot ingested from `tonband_wasm` running in the `AudioWorklet`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioWorkletTelemetrySnapshot {
    #[serde(default, alias = "current_beat", alias = "currentBeat")]
    pub playhead_beat: Option<f64>,
    #[serde(
        default,
        alias = "is_running",
        alias = "isRunning",
        alias = "playing",
        skip_serializing_if = "Option::is_none"
    )]
    pub is_playing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(
        default,
        alias = "loopLengthBeats",
        skip_serializing_if = "Option::is_none"
    )]
    pub loop_length_beats: Option<f64>,
    #[serde(
        default,
        alias = "activeSection",
        skip_serializing_if = "Option::is_none"
    )]
    pub active_section: Option<String>,
    #[serde(default, alias = "cpu_load_percent", alias = "cpuLoadPercent")]
    pub cpu_load: f32,
    #[serde(default = "default_silence_db")]
    pub peak_db: f32,
    #[serde(default = "default_silence_db")]
    pub rms_db: f32,
    #[serde(default, alias = "peakL", skip_serializing_if = "Option::is_none")]
    pub peak_l: Option<f32>,
    #[serde(default, alias = "peakR", skip_serializing_if = "Option::is_none")]
    pub peak_r: Option<f32>,
    #[serde(default, alias = "rmsL", skip_serializing_if = "Option::is_none")]
    pub rms_l: Option<f32>,
    #[serde(default, alias = "rmsR", skip_serializing_if = "Option::is_none")]
    pub rms_r: Option<f32>,
    #[serde(
        default,
        alias = "phaseCorrelation",
        skip_serializing_if = "Option::is_none"
    )]
    pub phase_correlation: Option<f32>,
    #[serde(
        default,
        alias = "integratedLufs",
        skip_serializing_if = "Option::is_none"
    )]
    pub integrated_lufs: Option<f32>,
    #[serde(
        default,
        alias = "shortTermLufs",
        skip_serializing_if = "Option::is_none"
    )]
    pub short_term_lufs: Option<f32>,
    #[serde(
        default,
        alias = "momentaryLufs",
        skip_serializing_if = "Option::is_none"
    )]
    pub momentary_lufs: Option<f32>,
    #[serde(default, alias = "scopeSamples")]
    pub scope_samples: Vec<f32>,
    #[serde(default, alias = "scopeSamplesL")]
    pub scope_samples_l: Vec<f32>,
    #[serde(default, alias = "scopeSamplesR")]
    pub scope_samples_r: Vec<f32>,
    #[serde(default, alias = "spectrumBins")]
    pub spectrum_bins: Vec<f32>,
    #[serde(default, alias = "trackPeaks")]
    pub track_peaks: BTreeMap<String, [f32; 2]>,
    #[serde(default, alias = "compressorGrDb")]
    pub comp_gr_db: Vec<f32>,
    #[serde(default, alias = "modArcs")]
    pub mod_arcs: Vec<[f32; 4]>,
    #[serde(default, alias = "trackEqSpectrumBins")]
    pub track_eq_spectrum: Vec<f32>,
    #[serde(default, alias = "activeSourceSpans")]
    pub active_source_spans: Vec<ActiveSourceSpanDto>,
}

impl Default for AudioWorkletTelemetrySnapshot {
    fn default() -> Self {
        Self {
            playhead_beat: None,
            is_playing: None,
            bpm: None,
            loop_length_beats: None,
            active_section: None,
            cpu_load: 0.0,
            peak_db: SILENCE_DB,
            rms_db: SILENCE_DB,
            peak_l: None,
            peak_r: None,
            rms_l: None,
            rms_r: None,
            phase_correlation: None,
            integrated_lufs: None,
            short_term_lufs: None,
            momentary_lufs: None,
            scope_samples: Vec::new(),
            scope_samples_l: Vec::new(),
            scope_samples_r: Vec::new(),
            spectrum_bins: Vec::new(),
            track_peaks: BTreeMap::new(),
            comp_gr_db: Vec::new(),
            mod_arcs: Vec::new(),
            track_eq_spectrum: Vec::new(),
            active_source_spans: Vec::new(),
        }
    }
}

impl WasmStudioWorker {
    /// Ingests a JSON telemetry frame emitted by `tonband_wasm` / `tona_rust_worklet.js`.
    pub fn ingest_audio_worklet_telemetry_json(&mut self, json: &str) -> bool {
        let mut snap = match serde_json::from_str::<serde_json::Value>(json) {
            Ok(raw_val) => {
                if let Some(inner_str) = raw_val
                    .get("telemetryJson")
                    .or_else(|| raw_val.get("telemetry"))
                    .and_then(serde_json::Value::as_str)
                {
                    match serde_json::from_str::<AudioWorkletTelemetrySnapshot>(inner_str) {
                        Ok(mut parsed_inner) => {
                            if parsed_inner.playhead_beat.is_none() {
                                parsed_inner.playhead_beat = raw_val
                                    .get("currentBeat")
                                    .or_else(|| raw_val.get("current_beat"))
                                    .and_then(serde_json::Value::as_f64);
                            }
                            if parsed_inner.bpm.is_none() {
                                parsed_inner.bpm =
                                    raw_val.get("bpm").and_then(serde_json::Value::as_f64);
                            }
                            if parsed_inner.peak_l.is_none() {
                                parsed_inner.peak_l = raw_val
                                    .get("peakL")
                                    .and_then(serde_json::Value::as_f64)
                                    .map(|v| v as f32);
                            }
                            if parsed_inner.peak_r.is_none() {
                                parsed_inner.peak_r = raw_val
                                    .get("peakR")
                                    .and_then(serde_json::Value::as_f64)
                                    .map(|v| v as f32);
                            }
                            parsed_inner
                        }
                        Err(err) => {
                            tracing::debug!("AudioWorklet inner telemetry parse error: {err}");
                            return false;
                        }
                    }
                } else {
                    match serde_json::from_value::<AudioWorkletTelemetrySnapshot>(raw_val) {
                        Ok(direct) => direct,
                        Err(err) => {
                            tracing::debug!("AudioWorklet telemetry object parse error: {err}");
                            return false;
                        }
                    }
                }
            }
            Err(err) => {
                tracing::debug!("AudioWorklet telemetry JSON parse error: {err}");
                return false;
            }
        };

        if !snap.cpu_load.is_finite() {
            snap.cpu_load = 0.0;
        }
        snap.scope_samples.iter_mut().for_each(|v| {
            if !v.is_finite() {
                *v = 0.0;
            }
        });
        snap.scope_samples_l.iter_mut().for_each(|v| {
            if !v.is_finite() {
                *v = 0.0;
            }
        });
        snap.scope_samples_r.iter_mut().for_each(|v| {
            if !v.is_finite() {
                *v = 0.0;
            }
        });
        snap.spectrum_bins.iter_mut().for_each(|v| {
            if !v.is_finite() {
                *v = SILENCE_DB;
            }
        });
        if snap.scope_samples.is_empty() && !snap.scope_samples_l.is_empty() {
            snap.scope_samples.clone_from(&snap.scope_samples_l);
        }
        if !snap.peak_db.is_finite() {
            snap.peak_db = SILENCE_DB;
        } else if (snap.peak_db - SILENCE_DB).abs() < 1e-4
            && (snap.peak_l.is_some() || snap.peak_r.is_some())
        {
            let linear_peak = snap.peak_l.unwrap_or(0.0).max(snap.peak_r.unwrap_or(0.0));
            if linear_peak.is_finite() && linear_peak > 1e-6 {
                snap.peak_db = (20.0 * linear_peak.log10()).clamp(SILENCE_DB, 24.0);
            }
        }
        if !snap.rms_db.is_finite() {
            snap.rms_db = SILENCE_DB;
        } else if (snap.rms_db - SILENCE_DB).abs() < 1e-4
            && (snap.rms_l.is_some() || snap.rms_r.is_some())
        {
            let linear_rms = snap.rms_l.unwrap_or(0.0).max(snap.rms_r.unwrap_or(0.0));
            if linear_rms.is_finite() && linear_rms > 1e-6 {
                snap.rms_db = (20.0 * linear_rms.log10()).clamp(SILENCE_DB, 24.0);
            }
        }
        if let Some(playing) = snap.is_playing {
            self.core.state_mut().transport.is_playing = playing;
        }
        if let Some(bpm) = snap.bpm
            && bpm.is_finite()
            && (20.0..=999.0).contains(&bpm)
        {
            self.core.state_mut().transport.bpm = bpm;
        }
        if let Some(loop_len) = snap.loop_length_beats
            && loop_len.is_finite()
            && loop_len > 0.0
        {
            self.compiled_loop_length_beats = loop_len;
        }
        if let Some(mut beat) = snap.playhead_beat
            && beat.is_finite()
            && beat >= 0.0
        {
            if self.core.state().transport.is_playing && self.core.state().transport.loop_enabled {
                let (loop_start, loop_end) = (
                    self.core.state().transport.loop_region.0.0,
                    self.core.state().transport.loop_region.1.0,
                );
                if loop_end > loop_start && (beat >= loop_end || beat < loop_start) {
                    beat = loop_start + ((beat - loop_start).rem_euclid(loop_end - loop_start));
                }
            }
            snap.playhead_beat = Some(beat);
            self.core.state_mut().transport.playhead = Beat(beat);
        }
        self.last_audio_telemetry = Some(snap);
        true
    }

    /// Decodes a 460-float `ML.78` binary telemetry slice directly into a reused
    /// [`AudioWorkletTelemetrySnapshot`] with zero JSON parsing (`ML.79`).
    pub fn ingest_audio_worklet_telemetry_f32(&mut self, buf: &[f32], is_playing: bool) -> bool {
        if buf.len() < BINARY_TELEMETRY_F32_LEN {
            return false;
        }
        let raw_beat = f64::from(buf[TELEM_IDX_CURRENT_BEAT]);
        let raw_bpm = f64::from(buf[TELEM_IDX_BPM]);
        let peak_l = if buf[TELEM_IDX_PEAK_L].is_finite() {
            buf[TELEM_IDX_PEAK_L].max(0.0)
        } else {
            0.0
        };
        let peak_r = if buf[TELEM_IDX_PEAK_R].is_finite() {
            buf[TELEM_IDX_PEAK_R].max(0.0)
        } else {
            0.0
        };
        let rms = if buf[TELEM_IDX_RMS].is_finite() {
            buf[TELEM_IDX_RMS].max(0.0)
        } else {
            0.0
        };
        let loop_len = f64::from(buf[TELEM_IDX_LOOP_LENGTH_BEATS]);

        let mut snap = match self.last_audio_telemetry.take() {
            Some(existing) => existing,
            None => AudioWorkletTelemetrySnapshot {
                scope_samples: Vec::with_capacity(BINARY_TELEMETRY_SCOPE_LEN),
                scope_samples_l: Vec::with_capacity(BINARY_TELEMETRY_SCOPE_LEN),
                scope_samples_r: Vec::with_capacity(BINARY_TELEMETRY_SCOPE_LEN),
                spectrum_bins: Vec::with_capacity(BINARY_TELEMETRY_SPECTRUM_LEN),
                ..AudioWorkletTelemetrySnapshot::default()
            },
        };

        snap.is_playing = Some(is_playing);
        snap.cpu_load = 0.0;
        snap.peak_l = Some(peak_l);
        snap.peak_r = Some(peak_r);
        snap.rms_l = Some(rms);
        snap.rms_r = Some(rms);
        snap.peak_db = linear_to_clamped_db(peak_l.max(peak_r));
        snap.rms_db = linear_to_clamped_db(rms);
        if buf[TELEM_IDX_PHASE_CORRELATION].is_finite() {
            snap.phase_correlation = Some(buf[TELEM_IDX_PHASE_CORRELATION].clamp(-1.0, 1.0));
        }
        if buf[TELEM_IDX_MOMENTARY_LUFS].is_finite() {
            snap.momentary_lufs = Some(buf[TELEM_IDX_MOMENTARY_LUFS]);
        }
        if buf[TELEM_IDX_SHORT_TERM_LUFS].is_finite() {
            snap.short_term_lufs = Some(buf[TELEM_IDX_SHORT_TERM_LUFS]);
        }
        if buf[TELEM_IDX_INTEGRATED_LUFS].is_finite() {
            snap.integrated_lufs = Some(buf[TELEM_IDX_INTEGRATED_LUFS]);
        }
        snap.active_source_spans.clear();
        snap.track_peaks.clear();
        snap.comp_gr_db.clear();
        snap.mod_arcs.clear();
        snap.track_eq_spectrum.clear();

        copy_sanitized_f32_slice(
            &mut snap.scope_samples,
            &buf[TELEM_OFFSET_MONO_SCOPE..TELEM_OFFSET_LEFT_SCOPE],
            0.0,
        );
        copy_sanitized_f32_slice(
            &mut snap.scope_samples_l,
            &buf[TELEM_OFFSET_LEFT_SCOPE..TELEM_OFFSET_RIGHT_SCOPE],
            0.0,
        );
        copy_sanitized_f32_slice(
            &mut snap.scope_samples_r,
            &buf[TELEM_OFFSET_RIGHT_SCOPE..TELEM_OFFSET_SPECTRUM],
            0.0,
        );
        copy_sanitized_f32_slice(
            &mut snap.spectrum_bins,
            &buf[TELEM_OFFSET_SPECTRUM..BINARY_TELEMETRY_F32_LEN],
            0.0,
        );

        if buf.len() >= EXTENDED_BINARY_TELEMETRY_F32_LEN {
            let track_cnt =
                (buf[TELEM_IDX_TRACK_METER_COUNT].max(0.0) as usize).min(TELEM_MAX_TRACK_METERS);
            let non_master_names: Vec<&str> = self
                .core
                .state()
                .tracks
                .iter()
                .filter(|t| !t.name.eq_ignore_ascii_case("master"))
                .map(|t| t.name.as_str())
                .collect();
            for slot in 0..track_cnt {
                let off = TELEM_OFFSET_TRACK_PEAKS + slot * TELEM_TRACK_PEAK_STRIDE;
                let pl = if buf[off].is_finite() {
                    buf[off].max(0.0)
                } else {
                    0.0
                };
                let pr = if buf[off + 1].is_finite() {
                    buf[off + 1].max(0.0)
                } else {
                    0.0
                };
                let key = non_master_names.get(slot).map_or_else(
                    || alloc::format!("track_{}", slot + 1),
                    |&s| String::from(s),
                );
                snap.track_peaks.insert(key, [pl, pr]);
            }

            let gr_cnt = (buf[TELEM_IDX_COMP_GR_COUNT].max(0.0) as usize).min(TELEM_MAX_COMP_SLOTS);
            copy_sanitized_f32_slice(
                &mut snap.comp_gr_db,
                &buf[TELEM_OFFSET_COMP_GR..TELEM_OFFSET_COMP_GR + gr_cnt],
                0.0,
            );

            let mod_cnt = (buf[TELEM_IDX_MOD_ARC_COUNT].max(0.0) as usize).min(TELEM_MAX_MOD_ARCS);
            for slot in 0..mod_cnt {
                let off = TELEM_OFFSET_MOD_ARCS + slot * TELEM_MOD_ARC_STRIDE;
                let sanitize = |v: f32| if v.is_finite() { v } else { 0.0 };
                snap.mod_arcs.push([
                    sanitize(buf[off]),
                    sanitize(buf[off + 1]),
                    sanitize(buf[off + 2]),
                    sanitize(buf[off + 3]),
                ]);
            }

            copy_sanitized_f32_slice(
                &mut snap.track_eq_spectrum,
                &buf[TELEM_OFFSET_TRACK_EQ_SPECTRUM
                    ..TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN],
                0.0,
            );

            let span_cnt =
                (buf[TELEM_IDX_ACTIVE_SPAN_COUNT].max(0.0) as usize).min(TELEM_MAX_ACTIVE_SPANS);
            for slot in 0..span_cnt {
                let off = TELEM_OFFSET_ACTIVE_SPANS + slot * TELEM_ACTIVE_SPAN_STRIDE;
                let s = buf[off];
                let e = buf[off + 1];
                let until_beat = f64::from(buf[off + 2]);
                if s.is_finite() && e.is_finite() && until_beat.is_finite() && s >= 0.0 && e > s {
                    snap.active_source_spans.push(ActiveSourceSpanDto::new(
                        s.round() as u32,
                        e.round() as u32,
                        until_beat,
                    ));
                }
            }
        }

        self.core.state_mut().transport.is_playing = is_playing;
        if raw_bpm.is_finite() && (MIN_VALID_BPM..=MAX_VALID_BPM).contains(&raw_bpm) {
            snap.bpm = Some(raw_bpm);
            self.core.state_mut().transport.bpm = raw_bpm;
        } else {
            snap.bpm = None;
        }
        if loop_len.is_finite() && loop_len > 0.0 {
            snap.loop_length_beats = Some(loop_len);
            self.compiled_loop_length_beats = loop_len;
        } else {
            snap.loop_length_beats = None;
        }
        if raw_beat.is_finite() && raw_beat >= 0.0 {
            let mut beat = raw_beat;
            if is_playing && self.core.state().transport.loop_enabled {
                let (loop_start, loop_end) = (
                    self.core.state().transport.loop_region.0.0,
                    self.core.state().transport.loop_region.1.0,
                );
                if loop_end > loop_start && (beat >= loop_end || beat < loop_start) {
                    beat = loop_start + ((beat - loop_start).rem_euclid(loop_end - loop_start));
                }
            }
            snap.playhead_beat = Some(beat);
            self.core.state_mut().transport.playhead = Beat(beat);
        } else {
            snap.playhead_beat = None;
        }

        self.last_audio_telemetry = Some(snap);
        true
    }

    /// Produces a [`ServerEnvelope::RealtimeTelemetry`] frame populated directly from real
    /// `tonband_wasm` telemetry when ingested (falling back to 1/60s transport progression
    /// only when no `AudioWorklet` telemetry has been received).
    pub fn tick_telemetry_bytes(&mut self) -> Vec<u8> {
        let is_playing = self.core.state().transport.is_playing;
        if is_playing && self.last_audio_telemetry.is_none() {
            let bpm = self.core.state().transport.bpm;
            let beats_per_sec = bpm / 60.0;
            let delta_beats = beats_per_sec * (1.0 / 60.0);
            let mut new_pos = self.core.state().transport.playhead.0 + delta_beats;

            if self.core.state().transport.loop_enabled {
                let (loop_start, loop_end) = (
                    self.core.state().transport.loop_region.0.0,
                    self.core.state().transport.loop_region.1.0,
                );
                if loop_end > loop_start && (new_pos >= loop_end || new_pos < loop_start) {
                    new_pos =
                        loop_start + ((new_pos - loop_start).rem_euclid(loop_end - loop_start));
                }
            }
            self.core.state_mut().transport.playhead = Beat(new_pos);
        }

        let playhead = self.core.state().transport.playhead;
        let (cpu_load, peak_db, rms_db, peak_l, peak_r, lufs, track_peaks, mut active_source_spans) =
            if let Some(ref snap) = self.last_audio_telemetry {
                let (pk, rm, pl, pr, tp) = if is_playing {
                    (
                        Db(snap.peak_db),
                        Db(snap.rms_db),
                        snap.peak_l,
                        snap.peak_r,
                        snap.track_peaks.clone(),
                    )
                } else {
                    (
                        Db(SILENCE_DB),
                        Db(SILENCE_DB),
                        Some(0.0),
                        Some(0.0),
                        BTreeMap::new(),
                    )
                };
                let eff_lufs = snap.integrated_lufs.or(snap.short_term_lufs);
                (
                    snap.cpu_load,
                    pk,
                    rm,
                    pl,
                    pr,
                    eff_lufs,
                    tp,
                    snap.active_source_spans.clone(),
                )
            } else {
                (
                    0.0,
                    Db(SILENCE_DB),
                    Db(SILENCE_DB),
                    None,
                    None,
                    None,
                    BTreeMap::new(),
                    Vec::new(),
                )
            };

        if is_playing && active_source_spans.is_empty() {
            self.ensure_active_span_index_ready();
        }
        if is_playing && active_source_spans.is_empty() && !self.active_span_index.is_empty() {
            let loop_len = self.compiled_loop_length_beats.max(4.0);
            let wrapped = playhead.0.max(0.0).rem_euclid(loop_len);
            active_source_spans = self
                .active_span_index
                .query_at_beat(wrapped)
                .into_iter()
                .filter_map(|sp| {
                    let s = match u32::try_from(sp.start_byte) {
                        Ok(v) => v,
                        Err(err) => {
                            tracing::debug!("active_span start_byte overflow: {err}");
                            return None;
                        }
                    };
                    let e = match u32::try_from(sp.end_byte) {
                        Ok(v) => v,
                        Err(err) => {
                            tracing::debug!("active_span end_byte overflow: {err}");
                            return None;
                        }
                    };
                    Some(ActiveSourceSpanDto::new(s, e, sp.until_beat))
                })
                .collect();
        }

        let telemetry = ServerEnvelope::RealtimeTelemetry {
            playhead_beat: playhead,
            bpm: self.core.state().transport.bpm,
            is_playing,
            cpu_load,
            peak_db,
            rms_db,
            peak_l,
            peak_r,
            lufs,
            track_peaks,
            active_source_spans,
        };

        encode_server_envelope(&telemetry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ingest_audio_worklet_telemetry_f32_decodes_layout_and_reuses_buffers() {
        let mut worker = WasmStudioWorker::new();
        assert!(
            !worker.ingest_audio_worklet_telemetry_f32(&[0.0_f32; 12], true),
            "Undersized binary telemetry buffer (< 460 floats) must return false"
        );

        let mut buf = [0.0_f32; BINARY_TELEMETRY_F32_LEN];
        buf[TELEM_IDX_CURRENT_BEAT] = 3.25;
        buf[TELEM_IDX_BPM] = 128.0;
        buf[TELEM_IDX_PEAK_L] = 0.5;
        buf[TELEM_IDX_PEAK_R] = 0.25;
        buf[TELEM_IDX_RMS] = 0.1;
        buf[TELEM_IDX_LOOP_LENGTH_BEATS] = 16.0;

        for idx in 0..BINARY_TELEMETRY_SCOPE_LEN {
            let norm = (idx as f32) / (BINARY_TELEMETRY_SCOPE_LEN as f32);
            buf[TELEM_OFFSET_MONO_SCOPE + idx] = norm * 0.5;
            buf[TELEM_OFFSET_LEFT_SCOPE + idx] = norm;
            buf[TELEM_OFFSET_RIGHT_SCOPE + idx] = -norm;
        }
        for idx in 0..BINARY_TELEMETRY_SPECTRUM_LEN {
            buf[TELEM_OFFSET_SPECTRUM + idx] =
                ((idx + 1) as f32) / (BINARY_TELEMETRY_SPECTRUM_LEN as f32);
        }

        assert!(worker.ingest_audio_worklet_telemetry_f32(&buf, true));
        assert!((worker.core.state().transport.playhead.0 - 3.25).abs() < 1.0e-5);
        assert!((worker.core.state().transport.bpm - 128.0).abs() < 1.0e-5);
        assert!(worker.core.state().transport.is_playing);
        assert!((worker.compiled_loop_length_beats - 16.0).abs() < 1.0e-5);

        let snap1 = worker
            .last_audio_telemetry
            .as_ref()
            .expect("snapshot populated");
        let expected_peak_db = 20.0 * 0.5_f32.log10();
        let expected_rms_db = -20.0_f32;
        assert!((snap1.peak_db - expected_peak_db).abs() < 1.0e-4);
        assert!((snap1.rms_db - expected_rms_db).abs() < 1.0e-4);
        assert_eq!(snap1.scope_samples.len(), BINARY_TELEMETRY_SCOPE_LEN);
        assert_eq!(snap1.scope_samples_l.len(), BINARY_TELEMETRY_SCOPE_LEN);
        assert_eq!(snap1.scope_samples_r.len(), BINARY_TELEMETRY_SCOPE_LEN);
        assert_eq!(snap1.spectrum_bins.len(), BINARY_TELEMETRY_SPECTRUM_LEN);
        assert!((snap1.scope_samples[64] - 0.25).abs() < 1.0e-6);
        assert!((snap1.scope_samples_l[64] - 0.5).abs() < 1.0e-6);
        assert!((snap1.scope_samples_r[64] - (-0.5)).abs() < 1.0e-6);
        assert!((snap1.spectrum_bins[63] - 1.0).abs() < 1.0e-6);

        let scope_ptr = snap1.scope_samples.as_ptr();
        let spec_ptr = snap1.spectrum_bins.as_ptr();

        // Second ingest must reuse Vec capacities in-place without reallocating.
        buf[TELEM_IDX_CURRENT_BEAT] = 3.5;
        buf[TELEM_IDX_BPM] = 132.0;
        assert!(worker.ingest_audio_worklet_telemetry_f32(&buf, false));
        assert!(!worker.core.state().transport.is_playing);
        assert!((worker.core.state().transport.playhead.0 - 3.5).abs() < 1.0e-5);
        assert!((worker.core.state().transport.bpm - 132.0).abs() < 1.0e-5);

        let snap2 = worker
            .last_audio_telemetry
            .as_ref()
            .expect("second snapshot populated");
        assert_eq!(snap2.scope_samples.as_ptr(), scope_ptr);
        assert_eq!(snap2.spectrum_bins.as_ptr(), spec_ptr);

        // Verify top-level wasm_bindgen entry point as well.
        crate::tona_studio_wasm_init();
        assert!(crate::tona_studio_wasm_ingest_audio_telemetry_f32(
            &buf, true
        ));
        let ticked_json = crate::tona_studio_wasm_tick_telemetry_json();
        assert!(ticked_json.contains("132"));
    }
}
