//! Threshold criteria and evaluation rules for audio and metric assertions.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt::Write;

use hashbrown::HashMap;

use crate::{
    analysis::AudioAnalysisReport,
    evaluator::{
        Evaluator,
        values::{Environment, RuntimeValue},
    },
    types::Expression,
};

/// Parsed threshold criteria for an `assert_audio` call.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioAssertCriteria {
    /// Target instrument identifier (e.g. `"lead"`), or `"master"` / None for the master mix.
    pub target: Option<String>,
    /// Offline render duration in seconds (default `1.0s`).
    pub duration_seconds: f64,
    /// Minimum average RMS level in dBFS.
    pub rms_min: Option<f32>,
    /// Maximum average RMS level in dBFS.
    pub rms_max: Option<f32>,
    /// Minimum peak level in dBFS.
    pub peak_min: Option<f32>,
    /// Maximum peak level in dBFS.
    pub peak_max: Option<f32>,
    /// Maximum 4x oversampled true peak in dBTP.
    pub true_peak_max: Option<f32>,
    /// Minimum spectral centroid in Hz.
    pub centroid_min: Option<f32>,
    /// Maximum spectral centroid in Hz.
    pub centroid_max: Option<f32>,
    /// Minimum 85% spectral rolloff frequency in Hz.
    pub rolloff_min: Option<f32>,
    /// Maximum 85% spectral rolloff frequency in Hz.
    pub rolloff_max: Option<f32>,
    /// Maximum absolute linear DC offset (e.g. `0.01`).
    pub dc_offset_max: Option<f32>,
    /// Whether digital clipping is allowed (if `false`, asserts 0 clipped samples).
    pub allow_clipping: bool,
    /// Maximum number of allowed clipped samples.
    pub clipping_max: Option<usize>,
    /// Minimum integrated loudness in LUFS.
    pub lufs_min: Option<f32>,
    /// Maximum integrated loudness in LUFS.
    pub lufs_max: Option<f32>,
    /// Minimum crest factor in dB.
    pub crest_factor_min: Option<f32>,
    /// Maximum crest factor in dB.
    pub crest_factor_max: Option<f32>,
    /// Maximum sample jump discontinuities (>1.5 difference).
    pub max_discontinuities: Option<usize>,
    /// Minimum stereo phase correlation (-1.0..=1.0).
    pub phase_correlation_min: Option<f32>,
    /// Whether NaN or Inf sample values are allowed.
    pub allow_nan_inf: bool,
    /// If true, asserts that the signal is non-silent (peak > -80 dBFS and RMS > -100 dBFS).
    pub non_silent: bool,
    /// Custom message prefix to prepend on failure.
    pub custom_message: Option<String>,
}

impl Default for AudioAssertCriteria {
    fn default() -> Self {
        Self {
            target: None,
            duration_seconds: 1.0,
            rms_min: None,
            rms_max: None,
            peak_min: None,
            peak_max: None,
            true_peak_max: None,
            centroid_min: None,
            centroid_max: None,
            rolloff_min: None,
            rolloff_max: None,
            dc_offset_max: None,
            allow_clipping: false,
            clipping_max: None,
            lufs_min: None,
            lufs_max: None,
            crest_factor_min: None,
            crest_factor_max: None,
            max_discontinuities: None,
            phase_correlation_min: None,
            allow_nan_inf: false,
            non_silent: false,
            custom_message: None,
        }
    }
}

impl AudioAssertCriteria {
    /// Extracts `AudioAssertCriteria` from positional and named function arguments.
    ///
    /// # Errors
    ///
    /// Returns an error message if any named parameter is unrecognized or invalid.
    pub fn from_args(
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        evaluator: &mut Evaluator,
        env: &mut Environment,
    ) -> Result<Self, String> {
        let mut criteria = Self::default();

        // 1. Process positional arguments
        if let Some(first) = args.first() {
            let first_val = evaluator.eval_expression(first, env);
            match first_val {
                RuntimeValue::Number(d) => {
                    criteria.duration_seconds = d.clamp(0.05, 30.0);
                }
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    let clean = s
                        .trim_start_matches('#')
                        .trim_start_matches(':')
                        .to_string();
                    criteria.target = Some(clean);
                }
                _ => {}
            }
        }
        if let Some(second) = args.get(1) {
            let second_val = evaluator.eval_expression(second, env);
            if let RuntimeValue::Number(d) = second_val {
                criteria.duration_seconds = d.clamp(0.05, 30.0);
            }
        }

        // 2. Process named arguments
        if let Some(named) = named_args {
            for (key, expr) in named {
                let key_lower = key.to_ascii_lowercase();
                let val = evaluator.eval_expression(expr, env);
                match key_lower.as_str() {
                    "target" | "track" | "voice" | "node" | "instrument" => {
                        let clean = val
                            .as_str()
                            .trim_start_matches('#')
                            .trim_start_matches(':')
                            .to_string();
                        criteria.target = Some(clean);
                    }
                    "duration" | "dur" | "time" | "len" | "length" => {
                        criteria.duration_seconds = val.as_f64().clamp(0.05, 30.0);
                    }
                    "rms_min" | "min_rms" => {
                        criteria.rms_min = Some(val.as_f64() as f32);
                    }
                    "rms_max" | "max_rms" => {
                        criteria.rms_max = Some(val.as_f64() as f32);
                    }
                    "peak_min" | "min_peak" => {
                        criteria.peak_min = Some(val.as_f64() as f32);
                    }
                    "peak_max" | "max_peak" => {
                        criteria.peak_max = Some(val.as_f64() as f32);
                    }
                    "true_peak_max" | "max_true_peak" | "true_peak" => {
                        criteria.true_peak_max = Some(val.as_f64() as f32);
                    }
                    "centroid_min" | "min_centroid" => {
                        criteria.centroid_min = Some(val.as_f64() as f32);
                    }
                    "centroid_max" | "max_centroid" => {
                        criteria.centroid_max = Some(val.as_f64() as f32);
                    }
                    "rolloff_min" | "min_rolloff" => {
                        criteria.rolloff_min = Some(val.as_f64() as f32);
                    }
                    "rolloff_max" | "max_rolloff" => {
                        criteria.rolloff_max = Some(val.as_f64() as f32);
                    }
                    "dc_offset_max" | "max_dc_offset" | "dc_max" | "dc_offset" => {
                        criteria.dc_offset_max = Some(val.as_f64() as f32);
                    }
                    "clipping" | "allow_clipping" => match val {
                        RuntimeValue::Bool(b) => criteria.allow_clipping = b,
                        RuntimeValue::Number(n) => {
                            criteria.clipping_max = Some(n as usize);
                            criteria.allow_clipping = n > 0.0;
                        }
                        _ => criteria.allow_clipping = val.is_truthy(),
                    },
                    "clipping_max" | "max_clipping" | "max_clipped" => {
                        criteria.clipping_max = Some(val.as_f64() as usize);
                    }
                    "lufs_min" | "min_lufs" => {
                        criteria.lufs_min = Some(val.as_f64() as f32);
                    }
                    "lufs_max" | "max_lufs" => {
                        criteria.lufs_max = Some(val.as_f64() as f32);
                    }
                    "crest_factor_min" | "min_crest_factor" => {
                        criteria.crest_factor_min = Some(val.as_f64() as f32);
                    }
                    "crest_factor_max" | "max_crest_factor" => {
                        criteria.crest_factor_max = Some(val.as_f64() as f32);
                    }
                    "discontinuities_max" | "max_discontinuities" | "max_clicks" | "clicks" => {
                        criteria.max_discontinuities = Some(val.as_f64() as usize);
                    }
                    "phase_correlation_min" | "min_phase" | "phase_min" => {
                        criteria.phase_correlation_min = Some(val.as_f64() as f32);
                    }
                    "allow_nan_inf" => {
                        criteria.allow_nan_inf = val.is_truthy();
                    }
                    "non_silent" => {
                        criteria.non_silent = val.is_truthy();
                    }
                    "msg" | "message" => {
                        criteria.custom_message = Some(val.as_str());
                    }
                    unknown => {
                        return Err(format!(
                            "Unknown assert_audio() keyword argument '{unknown}'"
                        ));
                    }
                }
            }
        }

        Ok(criteria)
    }

    /// Evaluates an [`AudioAnalysisReport`] against these criteria.
    /// Returns `Ok(())` if all checks pass, or `Err(failure_message)` on violation.
    ///
    /// # Errors
    ///
    /// Returns an error message string detailing all violated threshold criteria.
    pub fn evaluate(&self, report: &AudioAnalysisReport, target_name: &str) -> Result<(), String> {
        let mut violations = Vec::new();

        // 1. NaN / Inf check
        if !self.allow_nan_inf && report.nan_inf_count > 0 {
            violations.push(format!(
                "Found {} NaN or Inf sample values",
                report.nan_inf_count
            ));
        }

        // 2. Clipping check
        let max_clips =
            self.clipping_max
                .unwrap_or(if self.allow_clipping { usize::MAX } else { 0 });
        if report.clipping_samples_count > max_clips {
            violations.push(format!(
                "Detected {} clipped samples at 0 dBFS ceiling (max allowed: {max_clips})",
                report.clipping_samples_count
            ));
        }

        // 3. Silence check
        let avg_rms = f32::midpoint(report.rms_db_l, report.rms_db_r);
        let max_peak = report.peak_db_l.max(report.peak_db_r);
        if self.non_silent && (max_peak < -80.0 || avg_rms < -100.0) {
            violations.push(format!(
                "Signal is silent or inactive (Peak: {max_peak:.1} dBFS, RMS: {avg_rms:.1} dBFS)"
            ));
        }

        // 4. RMS check
        if let Some(min_rms) = self.rms_min
            && avg_rms < min_rms
        {
            violations.push(format!(
                "RMS level {avg_rms:.1} dBFS is below minimum threshold {min_rms:.1} dBFS (L: {:.1}, R: {:.1})",
                report.rms_db_l, report.rms_db_r
            ));
        }
        if let Some(max_rms) = self.rms_max
            && avg_rms > max_rms
        {
            violations.push(format!(
                "RMS level {avg_rms:.1} dBFS exceeds maximum threshold {max_rms:.1} dBFS (L: {:.1}, R: {:.1})",
                report.rms_db_l, report.rms_db_r
            ));
        }

        // 5. Peak check
        if let Some(min_peak) = self.peak_min
            && max_peak < min_peak
        {
            violations.push(format!(
                "Peak level {max_peak:.1} dBFS is below minimum threshold {min_peak:.1} dBFS (signal is silent or inactive)"
            ));
        }
        if let Some(max_peak_thresh) = self.peak_max
            && max_peak > max_peak_thresh
        {
            violations.push(format!(
                "Peak level {max_peak:.1} dBFS exceeds maximum threshold {max_peak_thresh:.1} dBFS"
            ));
        }

        // 6. True Peak check
        let max_tp = report.true_peak_db_l.max(report.true_peak_db_r);
        if let Some(max_tp_thresh) = self.true_peak_max
            && max_tp > max_tp_thresh
        {
            violations.push(format!(
                "True Peak {max_tp:.2} dBTP exceeds maximum threshold {max_tp_thresh:.2} dBTP"
            ));
        }

        // 7. Centroid check
        if let Some(min_c) = self.centroid_min
            && report.spectral_centroid_hz < min_c
        {
            violations.push(format!(
                "Spectral centroid {:.0} Hz is below minimum threshold {min_c:.0} Hz (too dark/muffled)",
                report.spectral_centroid_hz
            ));
        }
        if let Some(max_c) = self.centroid_max
            && report.spectral_centroid_hz > max_c
        {
            violations.push(format!(
                "Spectral centroid {:.0} Hz exceeds maximum threshold {max_c:.0} Hz (too bright/harsh)",
                report.spectral_centroid_hz
            ));
        }

        // 8. Rolloff check
        if let Some(min_r) = self.rolloff_min
            && report.spectral_rolloff_hz < min_r
        {
            violations.push(format!(
                "Spectral rolloff (85%) {:.0} Hz is below minimum threshold {min_r:.0} Hz",
                report.spectral_rolloff_hz
            ));
        }
        if let Some(max_r) = self.rolloff_max
            && report.spectral_rolloff_hz > max_r
        {
            violations.push(format!(
                "Spectral rolloff (85%) {:.0} Hz exceeds maximum threshold {max_r:.0} Hz",
                report.spectral_rolloff_hz
            ));
        }

        // 9. DC Offset check
        let max_dc = report.dc_offset_l.abs().max(report.dc_offset_r.abs());
        if let Some(dc_thresh) = self.dc_offset_max
            && max_dc > dc_thresh
        {
            violations.push(format!(
                "DC offset {max_dc:.5} exceeds maximum threshold {dc_thresh:.5} (L: {:.5}, R: {:.5})",
                report.dc_offset_l, report.dc_offset_r
            ));
        }

        // 10. LUFS check
        if let Some(min_lufs) = self.lufs_min
            && report.integrated_lufs < min_lufs
        {
            violations.push(format!(
                "Integrated loudness {:.1} LUFS is below minimum threshold {min_lufs:.1} LUFS",
                report.integrated_lufs
            ));
        }
        if let Some(max_lufs) = self.lufs_max
            && report.integrated_lufs > max_lufs
        {
            violations.push(format!(
                "Integrated loudness {:.1} LUFS exceeds maximum threshold {max_lufs:.1} LUFS",
                report.integrated_lufs
            ));
        }

        // 11. Crest Factor check
        if let Some(min_cf) = self.crest_factor_min
            && report.crest_factor_db < min_cf
        {
            violations.push(format!(
                "Crest factor {:.1} dB is below minimum threshold {min_cf:.1} dB",
                report.crest_factor_db
            ));
        }
        if let Some(max_cf) = self.crest_factor_max
            && report.crest_factor_db > max_cf
        {
            violations.push(format!(
                "Crest factor {:.1} dB exceeds maximum threshold {max_cf:.1} dB",
                report.crest_factor_db
            ));
        }

        // 12. Discontinuities / clicks
        if let Some(max_disc) = self.max_discontinuities
            && report.discontinuities_count > max_disc
        {
            violations.push(format!(
                "Detected {} click/discontinuity events (max allowed: {max_disc})",
                report.discontinuities_count
            ));
        }

        // 13. Phase correlation
        if let Some(min_p) = self.phase_correlation_min
            && report.phase_correlation < min_p
        {
            violations.push(format!(
                "Stereo phase correlation {:.2} is below minimum threshold {min_p:.2}",
                report.phase_correlation
            ));
        }

        if violations.is_empty() {
            Ok(())
        } else {
            let header = if let Some(ref custom) = self.custom_message {
                format!("{custom} (track '{target_name}')")
            } else {
                format!("assert_audio failed for track '{target_name}'")
            };
            let mut msg = format!("{header}:\n");
            for v in &violations {
                if let Err(err) = writeln!(msg, "  - {v}") {
                    tracing::warn!(error = %err, "Failed formatting assertion violation");
                }
            }
            if let Err(err) = write!(
                msg,
                "  [Render: {:.2}s @ {:.0} Hz | RMS: {avg_rms:.1} dBFS | Peak: {max_peak:.1} dBFS | Centroid: {:.0} Hz]",
                report.duration_seconds, report.sample_rate, report.spectral_centroid_hz
            ) {
                tracing::warn!(error = %err, "Failed formatting assertion render summary");
            }
            Err(msg)
        }
    }
}
