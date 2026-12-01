//! Zero-allocation binary 60 FPS telemetry layout (`768` `f32`s) for [`crate::WasmAudioRuntime`].

use audio_engine::dsp::microfft_wrapper::{Complex, Fft2048, FftImpl, compute_real_spectrum};

use crate::{
    WasmAudioRuntime,
    constants::{
        BALLISTIC_RELEASE_20DB_SECS, BINARY_TELEMETRY_HEADER_LEN, BINARY_TELEMETRY_SCOPE_LEN,
        BINARY_TELEMETRY_SPECTRUM_LEN, LINEAR_TO_DB_SCALE, MASTER_FFT_RING_LEN,
        METER_BALLISTIC_FLOOR, SPECTRUM_COLD_START_GAIN, SPECTRUM_DB_OFFSET, SPECTRUM_DB_SPAN,
        SPECTRUM_MAGNITUDE_FLOOR, TELEM_IDX_BPM, TELEM_IDX_CURRENT_BEAT,
        TELEM_IDX_LOOP_LENGTH_BEATS, TELEM_IDX_LOOP_START_BEAT, TELEM_IDX_PEAK_L, TELEM_IDX_PEAK_R,
        TELEM_IDX_PENDING_BAR_SWAP_BEAT, TELEM_IDX_RMS, TELEM_OFFSET_LEFT_SCOPE,
        TELEM_OFFSET_MONO_SCOPE, TELEM_OFFSET_RIGHT_SCOPE, TELEM_OFFSET_SPECTRUM,
    },
    telemetry_ext::{
        BINARY_TELEMETRY_BASE_LEN, BINARY_TELEMETRY_F32_LEN, EQ_FFT_RING_LEN, EQ_FFT_SPEC_LEN,
        LUFS_SILENCE_FLOOR, TELEM_ACTIVE_SPAN_STRIDE, TELEM_IDX_ACTIVE_SPAN_COUNT,
        TELEM_IDX_COMP_GR_COUNT, TELEM_IDX_INTEGRATED_LUFS, TELEM_IDX_MOD_ARC_COUNT,
        TELEM_IDX_MOMENTARY_LUFS, TELEM_IDX_PHASE_CORRELATION, TELEM_IDX_SHORT_TERM_LUFS,
        TELEM_IDX_TRACK_METER_COUNT, TELEM_MAX_ACTIVE_SPANS, TELEM_MAX_COMP_SLOTS,
        TELEM_MAX_MOD_ARCS, TELEM_MAX_TRACK_METERS, TELEM_MOD_ARC_STRIDE,
        TELEM_OFFSET_ACTIVE_SPANS, TELEM_OFFSET_COMP_GR, TELEM_OFFSET_MOD_ARCS,
        TELEM_OFFSET_TRACK_EQ_SPECTRUM, TELEM_OFFSET_TRACK_PEAKS, TELEM_TRACK_PEAK_STRIDE,
        WARM_EQ_SPECTRUM, WARM_MASTER_SPECTRUM,
    },
};

const MAX_LUFS_CEILING: f32 = 6.0;
const PHASE_ENERGY_FLOOR: f64 = 1.0e-12;
const ACTIVE_SPAN_EPS_BEATS: f64 = 1.0e-6;
const SPAN_BYTE_EQUALITY_TOL: f32 = 0.5;
const MASTER_FFT_RING_MASK: usize = MASTER_FFT_RING_LEN - 1;
const EQ_FFT_RING_MASK: usize = EQ_FFT_RING_LEN - 1;
const SPECTRUM_EMA_KEEP: f32 = 0.75;
const SPECTRUM_EMA_NEW: f32 = 0.25;

#[inline]
fn compute_ballistic_decay(elapsed_frames: usize, sample_rate: f32) -> f32 {
    if elapsed_frames == 0 {
        return 1.0;
    }
    let dt_secs = (elapsed_frames as f32) / sample_rate.max(1.0);
    ((-core::f32::consts::LN_10 / BALLISTIC_RELEASE_20DB_SECS) * dt_secs).exp()
}

#[inline]
fn flush_meter_floor(val: f32) -> f32 {
    if val.is_finite() && val >= METER_BALLISTIC_FLOOR {
        val
    } else {
        0.0
    }
}

#[inline]
fn normalize_spectrum_mag(mag: f32) -> f32 {
    if mag > SPECTRUM_MAGNITUDE_FLOOR {
        ((LINEAR_TO_DB_SCALE * mag.log10() + SPECTRUM_DB_OFFSET) / SPECTRUM_DB_SPAN).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn wrap_span_query_beat(
    cur_beat: f64,
    loop_enabled: bool,
    loop_start_beat: f64,
    loop_length_beats: f64,
    graph_loop_len: f64,
) -> f64 {
    if !cur_beat.is_finite() {
        return 0.0;
    }
    let beat = cur_beat.max(0.0);
    if !loop_enabled {
        return beat;
    }
    if loop_length_beats.is_finite() && loop_length_beats > 0.0 {
        let start = if loop_start_beat.is_finite() {
            loop_start_beat.max(0.0)
        } else {
            0.0
        };
        let end = start + loop_length_beats;
        if end.is_finite() && beat >= end {
            start + (beat - start).rem_euclid(loop_length_beats)
        } else {
            beat
        }
    } else if graph_loop_len.is_finite() && graph_loop_len > 0.0 {
        beat.rem_euclid(graph_loop_len)
    } else {
        beat
    }
}

impl WasmAudioRuntime {
    pub(crate) fn capture_telemetry_in_place_internal(&mut self) -> usize {
        let scope_frames = self.last_left.len().min(self.last_right.len());
        let accum_frames = self.telemetry_ext.accum_frames;
        let (raw_peak_l, raw_peak_r, sum_sq_l, sum_sq_r, sum_lr, total_frames) = if accum_frames > 0
        {
            (
                self.telemetry_ext.accum_peak_l,
                self.telemetry_ext.accum_peak_r,
                self.telemetry_ext.accum_sum_sq_l,
                self.telemetry_ext.accum_sum_sq_r,
                self.telemetry_ext.accum_sum_lr,
                accum_frames,
            )
        } else {
            let mut pl = 0.0_f32;
            let mut pr = 0.0_f32;
            let mut sl2 = 0.0_f64;
            let mut sr2 = 0.0_f64;
            let mut slr = 0.0_f64;
            for i in 0..scope_frames {
                let l = self.last_left[i];
                let r = self.last_right[i];
                pl = pl.max(l.abs());
                pr = pr.max(r.abs());
                let dl = f64::from(l);
                let dr = f64::from(r);
                sl2 += dl * dl;
                sr2 += dr * dr;
                slr += dl * dr;
            }
            (pl, pr, sl2, sr2, slr, scope_frames)
        };

        let raw_rms = if total_frames > 0 {
            ((sum_sq_l + sum_sq_r) / ((total_frames * 2) as f64)).sqrt() as f32
        } else {
            0.0
        };
        let corr_denom = (sum_sq_l * sum_sq_r).sqrt();
        let phase_correlation = if sum_sq_l + sum_sq_r <= PHASE_ENERGY_FLOOR {
            1.0_f32
        } else if corr_denom <= PHASE_ENERGY_FLOOR {
            0.0_f32
        } else {
            (sum_lr / corr_denom).clamp(-1.0, 1.0) as f32
        };

        let mut last_block_peak = 0.0_f32;
        for i in 0..scope_frames {
            last_block_peak = last_block_peak
                .max(self.last_left[i].abs())
                .max(self.last_right[i].abs());
        }
        let is_stopped_and_silent = !self.runtime.is_running
            && self.stop_declick.phase == crate::runtime_render::StopDeclickPhase::Idle
            && self.audition_frames_remaining == 0
            && !self.calibration_tone_enabled
            && last_block_peak <= SPECTRUM_MAGNITUDE_FLOOR;

        let track_count = self
            .telemetry_ext
            .track_meters
            .len()
            .min(TELEM_MAX_TRACK_METERS);
        if is_stopped_and_silent {
            self.telemetry_ext.ballistic_peak_l = 0.0;
            self.telemetry_ext.ballistic_peak_r = 0.0;
            self.telemetry_ext.ballistic_rms = 0.0;
            self.telemetry_ext.track_ballistic_peaks[..track_count].fill([0.0, 0.0]);
            self.telemetry_ext.track_running_peaks[..track_count].fill([0.0, 0.0]);
        } else if accum_frames > 0 {
            let decay = compute_ballistic_decay(accum_frames, self.sample_rate);
            self.telemetry_ext.ballistic_peak_l =
                flush_meter_floor(raw_peak_l.max(self.telemetry_ext.ballistic_peak_l * decay));
            self.telemetry_ext.ballistic_peak_r =
                flush_meter_floor(raw_peak_r.max(self.telemetry_ext.ballistic_peak_r * decay));
            self.telemetry_ext.ballistic_rms =
                flush_meter_floor(raw_rms.max(self.telemetry_ext.ballistic_rms * decay));
            for idx in 0..track_count {
                let run = self.telemetry_ext.track_running_peaks[idx];
                let prev = self.telemetry_ext.track_ballistic_peaks[idx];
                self.telemetry_ext.track_ballistic_peaks[idx] = [
                    flush_meter_floor(run[0].max(prev[0] * decay)),
                    flush_meter_floor(run[1].max(prev[1] * decay)),
                ];
                self.telemetry_ext.track_running_peaks[idx] = [0.0, 0.0];
            }
        }
        self.telemetry_ext.accum_peak_l = 0.0;
        self.telemetry_ext.accum_peak_r = 0.0;
        self.telemetry_ext.accum_sum_sq_l = 0.0;
        self.telemetry_ext.accum_sum_sq_r = 0.0;
        self.telemetry_ext.accum_sum_lr = 0.0;
        self.telemetry_ext.accum_frames = 0;

        let peak_l = self.telemetry_ext.ballistic_peak_l;
        let peak_r = self.telemetry_ext.ballistic_peak_r;
        let rms = self.telemetry_ext.ballistic_rms;

        let effective_loop_len = if self.loop_length_beats > 0.0 {
            self.loop_length_beats
        } else {
            self.runtime
                .current_graph
                .as_ref()
                .map_or(0.0, |g| g.loop_length_beats)
        };

        let raw_momentary_lufs = self
            .telemetry_ext
            .loudness_meter
            .momentary_lufs_f32()
            .unwrap_or(LUFS_SILENCE_FLOOR)
            .clamp(LUFS_SILENCE_FLOOR, MAX_LUFS_CEILING);
        let raw_short_term_lufs = self
            .telemetry_ext
            .loudness_meter
            .short_term_lufs_f32()
            .unwrap_or(LUFS_SILENCE_FLOOR)
            .clamp(LUFS_SILENCE_FLOOR, MAX_LUFS_CEILING);
        let (momentary_lufs, short_term_lufs) = if is_stopped_and_silent {
            self.telemetry_ext.decayed_momentary_lufs = (self.telemetry_ext.decayed_momentary_lufs
                - 6.0)
                .clamp(LUFS_SILENCE_FLOOR, raw_momentary_lufs);
            self.telemetry_ext.decayed_short_term_lufs =
                (self.telemetry_ext.decayed_short_term_lufs - 4.0)
                    .clamp(LUFS_SILENCE_FLOOR, raw_short_term_lufs);
            (
                self.telemetry_ext.decayed_momentary_lufs,
                self.telemetry_ext.decayed_short_term_lufs,
            )
        } else {
            self.telemetry_ext.decayed_momentary_lufs = raw_momentary_lufs;
            self.telemetry_ext.decayed_short_term_lufs = raw_short_term_lufs;
            (raw_momentary_lufs, raw_short_term_lufs)
        };
        let integrated_lufs = self
            .telemetry_ext
            .loudness_meter
            .integrated_lufs_f32()
            .unwrap_or(LUFS_SILENCE_FLOOR)
            .clamp(LUFS_SILENCE_FLOOR, MAX_LUFS_CEILING);

        let cur_beat = self.current_beat();
        self.telemetry_f32_buf[..BINARY_TELEMETRY_HEADER_LEN].fill(0.0);
        self.telemetry_f32_buf[TELEM_IDX_CURRENT_BEAT] = cur_beat as f32;
        self.telemetry_f32_buf[TELEM_IDX_BPM] = self.bpm() as f32;
        self.telemetry_f32_buf[TELEM_IDX_PEAK_L] = peak_l;
        self.telemetry_f32_buf[TELEM_IDX_PEAK_R] = peak_r;
        self.telemetry_f32_buf[TELEM_IDX_RMS] = rms;
        self.telemetry_f32_buf[TELEM_IDX_PENDING_BAR_SWAP_BEAT] =
            self.pending_bar_swap_beat() as f32;
        self.telemetry_f32_buf[TELEM_IDX_LOOP_START_BEAT] = self.loop_start_beat as f32;
        self.telemetry_f32_buf[TELEM_IDX_LOOP_LENGTH_BEATS] = effective_loop_len as f32;
        self.telemetry_f32_buf[TELEM_IDX_PHASE_CORRELATION] = phase_correlation;
        self.telemetry_f32_buf[TELEM_IDX_MOMENTARY_LUFS] = momentary_lufs;
        self.telemetry_f32_buf[TELEM_IDX_SHORT_TERM_LUFS] = short_term_lufs;
        self.telemetry_f32_buf[TELEM_IDX_INTEGRATED_LUFS] = integrated_lufs;

        if scope_frames > 0 {
            for idx in 0..BINARY_TELEMETRY_SCOPE_LEN {
                let src_idx = (idx * scope_frames) / BINARY_TELEMETRY_SCOPE_LEN;
                let l = self.last_left[src_idx];
                let r = self.last_right[src_idx];
                self.telemetry_f32_buf[TELEM_OFFSET_MONO_SCOPE + idx] = f32::midpoint(l, r);
                self.telemetry_f32_buf[TELEM_OFFSET_LEFT_SCOPE + idx] = l;
                self.telemetry_f32_buf[TELEM_OFFSET_RIGHT_SCOPE + idx] = r;
            }
        } else {
            self.telemetry_f32_buf[TELEM_OFFSET_MONO_SCOPE..TELEM_OFFSET_SPECTRUM].fill(0.0);
        }

        self.fill_master_spectrum_in_place(is_stopped_and_silent);
        self.fill_extended_binary_telemetry(cur_beat, effective_loop_len, is_stopped_and_silent);
        BINARY_TELEMETRY_F32_LEN
    }

    fn fill_master_spectrum_in_place(&mut self, is_stopped_and_silent: bool) {
        let mut ring_peak = 0.0_f32;
        if !is_stopped_and_silent
            && self.telemetry_ext.master_fft_ring.len() >= MASTER_FFT_RING_LEN
            && self.telemetry_ext.master_fft_linear_scratch.len() >= MASTER_FFT_RING_LEN
        {
            let start = self.telemetry_ext.master_fft_write_pos & MASTER_FFT_RING_MASK;
            for i in 0..MASTER_FFT_RING_LEN {
                let sample = self.telemetry_ext.master_fft_ring[(start + i) & MASTER_FFT_RING_MASK];
                self.telemetry_ext.master_fft_linear_scratch[i] = sample;
                let a = sample.abs();
                if a > ring_peak {
                    ring_peak = a;
                }
            }
        }
        if is_stopped_and_silent || ring_peak <= SPECTRUM_MAGNITUDE_FLOOR {
            self.spectrum_scratch.fill(0.0);
            self.telemetry_ext.spectrum_warm_mask &= !WARM_MASTER_SPECTRUM;
            self.telemetry_f32_buf[TELEM_OFFSET_SPECTRUM..BINARY_TELEMETRY_BASE_LEN].fill(0.0);
            return;
        }

        compute_real_spectrum(
            &self.telemetry_ext.master_fft_linear_scratch[..MASTER_FFT_RING_LEN],
            &mut self.spectrum_scratch,
        );
        if (self.telemetry_ext.spectrum_warm_mask & WARM_MASTER_SPECTRUM) == 0 {
            for slot in &mut self.spectrum_scratch {
                *slot *= SPECTRUM_COLD_START_GAIN;
            }
            self.telemetry_ext.spectrum_warm_mask |= WARM_MASTER_SPECTRUM;
        }
        let spec_len = self.spectrum_scratch.len();
        for idx in 0..BINARY_TELEMETRY_SPECTRUM_LEN {
            let mag = self.spectrum_scratch[(idx * spec_len) / BINARY_TELEMETRY_SPECTRUM_LEN];
            self.telemetry_f32_buf[TELEM_OFFSET_SPECTRUM + idx] = normalize_spectrum_mag(mag);
        }
    }

    fn fill_extended_binary_telemetry(
        &mut self,
        cur_beat: f64,
        effective_loop_len: f64,
        is_stopped_and_silent: bool,
    ) {
        self.telemetry_f32_buf[BINARY_TELEMETRY_BASE_LEN..BINARY_TELEMETRY_F32_LEN].fill(0.0);

        // 1. Per-track & return L/R peaks
        let track_count = self
            .telemetry_ext
            .track_meters
            .len()
            .min(TELEM_MAX_TRACK_METERS);
        self.telemetry_f32_buf[TELEM_IDX_TRACK_METER_COUNT] = track_count as f32;
        for idx in 0..track_count {
            let peaks = self.read_track_meter_peaks_in_place(idx);
            let base = TELEM_OFFSET_TRACK_PEAKS + idx * TELEM_TRACK_PEAK_STRIDE;
            self.telemetry_f32_buf[base] = peaks[0];
            self.telemetry_f32_buf[base + 1] = peaks[1];
        }

        // 2. Per-slot compressor & limiter gain reduction (dB)
        let comp_count = self
            .telemetry_ext
            .compressor_slots
            .len()
            .min(TELEM_MAX_COMP_SLOTS);
        self.telemetry_f32_buf[TELEM_IDX_COMP_GR_COUNT] = comp_count as f32;
        for idx in 0..comp_count {
            self.telemetry_f32_buf[TELEM_OFFSET_COMP_GR + idx] =
                self.read_compressor_gr_db_in_place(idx);
        }

        // 3. Active modulation arc values
        let mod_count = self
            .telemetry_ext
            .mod_routes
            .len()
            .max(self.runtime.active_modulations.len())
            .min(TELEM_MAX_MOD_ARCS);
        self.telemetry_f32_buf[TELEM_IDX_MOD_ARC_COUNT] = mod_count as f32;
        for idx in 0..mod_count {
            let arc = self.read_mod_arc_in_place(idx);
            let base = TELEM_OFFSET_MOD_ARCS + idx * TELEM_MOD_ARC_STRIDE;
            self.telemetry_f32_buf[base] = arc[0];
            self.telemetry_f32_buf[base + 1] = arc[1];
            self.telemetry_f32_buf[base + 2] = arc[2];
            self.telemetry_f32_buf[base + 3] = arc[3];
        }

        // 4. Per-track log-scale (20 Hz .. 20 kHz) 64-bin 2048-point post-EQ RTA (zero RT `powf` / allocs)
        self.fill_track_log_eq_spectrum_in_place(is_stopped_and_silent);

        // 5. Active source spans at active loop-window playhead beat (`O(log E + K)`)
        let span_count = self.fill_active_source_spans_in_place(cur_beat, effective_loop_len);
        self.telemetry_f32_buf[TELEM_IDX_ACTIVE_SPAN_COUNT] = span_count as f32;
    }

    fn fill_track_log_eq_spectrum_in_place(&mut self, is_stopped_and_silent: bool) {
        if is_stopped_and_silent
            || self.telemetry_ext.eq_fft_ring.len() < EQ_FFT_RING_LEN
            || self.telemetry_ext.eq_fft_linear_scratch.len() < EQ_FFT_RING_LEN
            || self.telemetry_ext.eq_fft_complex_scratch.len() < EQ_FFT_RING_LEN
            || self.telemetry_ext.eq_fft_hann_window.len() < EQ_FFT_RING_LEN
            || self.telemetry_ext.eq_spectrum_smoothed.len() < EQ_FFT_SPEC_LEN
        {
            self.telemetry_ext.eq_spectrum_smoothed.fill(0.0);
            self.telemetry_ext.spectrum_warm_mask &= !WARM_EQ_SPECTRUM;
            return;
        }

        let mut ring_peak = 0.0_f32;
        let start = self.telemetry_ext.eq_fft_write_pos & EQ_FFT_RING_MASK;
        for i in 0..EQ_FFT_RING_LEN {
            let sample = self.telemetry_ext.eq_fft_ring[(start + i) & EQ_FFT_RING_MASK];
            self.telemetry_ext.eq_fft_linear_scratch[i] = sample;
            let a = sample.abs();
            if a > ring_peak {
                ring_peak = a;
            }
            let w = self.telemetry_ext.eq_fft_hann_window[i];
            self.telemetry_ext.eq_fft_complex_scratch[i] = Complex::new(sample * w, 0.0);
        }
        if ring_peak <= SPECTRUM_MAGNITUDE_FLOOR {
            self.telemetry_ext.eq_spectrum_smoothed.fill(0.0);
            self.telemetry_ext.spectrum_warm_mask &= !WARM_EQ_SPECTRUM;
            return;
        }

        Fft2048::forward(&mut self.telemetry_ext.eq_fft_complex_scratch[..EQ_FFT_RING_LEN]);
        let norm = 2.0 / (EQ_FFT_RING_LEN as f32);
        let was_warm = (self.telemetry_ext.spectrum_warm_mask & WARM_EQ_SPECTRUM) != 0;
        for bin_idx in 0..EQ_FFT_SPEC_LEN {
            let c = self.telemetry_ext.eq_fft_complex_scratch[bin_idx];
            let mag = c.re.hypot(c.im) * norm;
            let prev = self.telemetry_ext.eq_spectrum_smoothed[bin_idx];
            self.telemetry_ext.eq_spectrum_smoothed[bin_idx] = if was_warm {
                prev * SPECTRUM_EMA_KEEP + mag * SPECTRUM_EMA_NEW
            } else {
                mag
            };
        }
        self.telemetry_ext.spectrum_warm_mask |= WARM_EQ_SPECTRUM;

        let max_bin = EQ_FFT_SPEC_LEN - 1;
        let bins = *self
            .telemetry_ext
            .ensure_eq_log_bins(self.sample_rate, EQ_FFT_SPEC_LEN);
        for (idx, bin) in bins.iter().enumerate() {
            let b0 = usize::from(bin.b0).min(max_bin);
            let mag = if bin.interpolate {
                let v0 = self.telemetry_ext.eq_spectrum_smoothed[b0];
                let v1 = self.telemetry_ext.eq_spectrum_smoothed[(b0 + 1).min(max_bin)];
                v0 + (v1 - v0) * bin.frac
            } else {
                let hi = usize::from(bin.b1).min(max_bin);
                let mut max_mag = 0.0_f32;
                for &v in &self.telemetry_ext.eq_spectrum_smoothed[b0..=hi] {
                    if v > max_mag {
                        max_mag = v;
                    }
                }
                max_mag
            };
            self.telemetry_f32_buf[TELEM_OFFSET_TRACK_EQ_SPECTRUM + idx] =
                normalize_spectrum_mag(mag);
        }
    }

    fn fill_active_source_spans_in_place(
        &mut self,
        cur_beat: f64,
        effective_loop_len: f64,
    ) -> usize {
        let spans = &self.telemetry_ext.precomputed_spans;
        if !self.runtime.is_running || spans.is_empty() {
            return 0;
        }
        let graph_loop_len = self
            .runtime
            .current_graph
            .as_ref()
            .map_or(effective_loop_len, |g| g.loop_length_beats);
        let wrapped_beat = wrap_span_query_beat(
            cur_beat,
            self.loop_enabled(),
            self.loop_start_beat,
            self.loop_length_beats,
            graph_loop_len,
        );
        let query_end_floor = wrapped_beat + ACTIVE_SPAN_EPS_BEATS;

        let prefix_max = &self.telemetry_ext.span_prefix_max_until;
        let first_idx = if prefix_max.len() == spans.len() {
            prefix_max.partition_point(|&max_until| max_until <= query_end_floor)
        } else {
            0
        };
        if first_idx >= spans.len() {
            return 0;
        }
        let window_len =
            spans[first_idx..].partition_point(|span| span.start_beat <= query_end_floor);
        let upper_idx = first_idx + window_len;

        let mut written = 0usize;
        for span in &spans[first_idx..upper_idx] {
            if span.start_beat > query_end_floor || span.until_beat <= query_end_floor {
                continue;
            }
            let sb = span.start_byte as f32;
            let eb = span.end_byte as f32;
            let mut duplicate = false;
            for prev_idx in 0..written {
                let prev_base = TELEM_OFFSET_ACTIVE_SPANS + prev_idx * TELEM_ACTIVE_SPAN_STRIDE;
                if (self.telemetry_f32_buf[prev_base] - sb).abs() < SPAN_BYTE_EQUALITY_TOL
                    && (self.telemetry_f32_buf[prev_base + 1] - eb).abs() < SPAN_BYTE_EQUALITY_TOL
                {
                    if (span.until_beat as f32) > self.telemetry_f32_buf[prev_base + 2] {
                        self.telemetry_f32_buf[prev_base + 2] = span.until_beat as f32;
                    }
                    duplicate = true;
                    break;
                }
            }
            if !duplicate && written < TELEM_MAX_ACTIVE_SPANS {
                let base = TELEM_OFFSET_ACTIVE_SPANS + written * TELEM_ACTIVE_SPAN_STRIDE;
                self.telemetry_f32_buf[base] = sb;
                self.telemetry_f32_buf[base + 1] = eb;
                self.telemetry_f32_buf[base + 2] = span.until_beat as f32;
                written += 1;
            }
        }
        written
    }

    /// Returns a borrowed slice over the 768-float zero-allocation binary telemetry buffer.
    #[must_use]
    pub fn telemetry_f32_slice(&self) -> &[f32] {
        &self.telemetry_f32_buf[..BINARY_TELEMETRY_F32_LEN]
    }
}
