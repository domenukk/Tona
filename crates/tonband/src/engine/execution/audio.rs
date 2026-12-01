use crate::{
    AudioThreadState,
    fast_math::{
        Q64_SHIFT, beats_delta_q64, beats_q64_to_samples_round, f32_to_i64_q32_32_soft_free,
        f64_to_i128_q64_soft_free, i128_q64_to_f64_soft_free, q64_mul_q32, sample_rate_f32,
        samples_to_seconds_q64,
    },
};

/// Fallback tempo when the transport BPM is zero or negative.
const FALLBACK_BPM_F32: f32 = 120.0;
/// Number of MIDI clock ticks per quarter note (standard MIDI spec).
const MIDI_CLOCKS_PER_QUARTER_NOTE_I128: i128 = 24;
/// Number of MTC quarter-frames per SMPTE frame.
const MTC_QUARTER_FRAMES_PER_FRAME_F32: f32 = 4.0;
/// `~1e-9` boundary epsilon in Q63.64 (`floor(1e-9 * 2^64)`).
const TRANSPORT_BOUNDARY_EPS_Q64: i128 = 18_446_744_074;
/// `~1e-12` interpolation threshold in Q63.64 (`floor(1e-12 * 2^64)`).
const MIN_SUB_INTERP_DELTA_Q64: i128 = 18_446_744;
/// Sample value representing silence when reading master or routed output buffers.
const SILENT_AUDIO_SAMPLE: f32 = 0.0;
/// Unity linear gain factor when no master crossfade attenuation applies.
const UNITY_AUDIO_GAIN: f32 = 1.0;
/// Single-channel (mono) channel count used for stereo upmix checks.
const MONO_CHANNEL_COUNT: usize = 1;

#[derive(Clone, Copy)]
struct MasterCrossfadeSource<'a> {
    raw: &'a [f32],
    channels: usize,
    gain: f32,
    silent: bool,
}

impl MasterCrossfadeSource<'_> {
    #[inline]
    fn sample_at(&self, frame_idx: usize, ch: usize) -> f32 {
        if self.silent {
            SILENT_AUDIO_SAMPLE
        } else {
            let oc = ch.min(self.channels - MONO_CHANNEL_COUNT);
            self.raw
                .get(frame_idx * self.channels + oc)
                .copied()
                .unwrap_or(SILENT_AUDIO_SAMPLE)
                * self.gain
        }
    }
}

impl AudioThreadState {
    /// Updates transport tempo while preserving beat position via Q63.64 math (`0` soft-float).
    pub(crate) const fn apply_transport_tempo_change(&mut self, bpm: f32) {
        let sr = crate::fast_math::f64_to_f32_soft_free(self.sample_rate);
        if bpm > 0.0 && sr > 0.0 {
            let pos_q64 =
                if self.transport.position.to_bits() == self.last_synced_transport_pos_bits {
                    self.transport_beat_q64
                } else {
                    f64_to_i128_q64_soft_free(self.transport.position)
                };
            let beats_q64 = if pos_q64 > 0 {
                pos_q64
            } else if self.transport.bpm > 0.0 {
                let s = self.transport.position_samples;
                let mag = beats_delta_q64(s.unsigned_abs(), self.transport.bpm, 1.0, sr);
                if s < 0 { -mag } else { mag }
            } else {
                0
            };
            self.transport.position_samples = beats_q64_to_samples_round(beats_q64, sr, bpm);
            self.transport_beat_q64 = beats_q64;
            let synced_f64 = i128_q64_to_f64_soft_free(beats_q64);
            self.transport.position = synced_f64;
            self.transport.bar_beat = synced_f64;
            self.last_synced_transport_pos_bits = synced_f64.to_bits();
        }
        self.transport.bpm = bpm;
    }

    /// Reconciles `transport.position`, `transport.position_samples`, `transport_beat_q64`, and
    /// MIDI clock cursors on explicit `UpdateTransport` seeks so `Bar.Beat` and `SequencerClock`
    /// never diverge across BPM or hardware sample-rate differences.
    pub(crate) const fn sync_transport_position_and_samples(&mut self) {
        let sr = crate::fast_math::f64_to_f32_soft_free(self.sample_rate);
        let bpm = self.transport.bpm;
        if bpm > 0.0 && sr > 0.0 {
            let pos_q64 = f64_to_i128_q64_soft_free(self.transport.position);
            if pos_q64 != 0 || self.transport.position_samples == 0 {
                self.transport.position_samples = beats_q64_to_samples_round(pos_q64, sr, bpm);
                self.transport_beat_q64 = pos_q64;
                self.transport.bar_beat = self.transport.position;
                self.last_synced_transport_pos_bits = self.transport.position.to_bits();
            } else {
                let s = self.transport.position_samples;
                let mag = beats_delta_q64(s.unsigned_abs(), bpm, 1.0, sr);
                let beats_q64 = if s < 0 { -mag } else { mag };
                let beats_f64 = i128_q64_to_f64_soft_free(beats_q64);
                self.transport_beat_q64 = beats_q64;
                self.transport.position = beats_f64;
                self.transport.bar_beat = beats_f64;
                self.last_synced_transport_pos_bits = beats_f64.to_bits();
            }
            self.last_clock_beats_q64 = self.transport_beat_q64;
            self.last_clock_beats = self.transport.position;
            self.last_synced_clock_bits = self.transport.position.to_bits();
        }
    }

    pub(crate) fn process_audio_blocks(&mut self, output: &mut [f32]) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let total_frames = output.len() / self.hardware_channels.max(1);
        let mut frames_processed = 0;
        let mut hardware_input_full = self.hardware_input.take();
        let mut future_midi: [Option<(
            usize,
            crate::buffer_pool::PooledBuffer<crate::events::TimedMidiEvent>,
        )>; 32] = [const { None }; 32];

        self.unified_event_queue.sort();
        while frames_processed < total_frames {
            if frames_processed > 0 {
                self.commit_feedback_buffers();
                for val in &mut self.buffers {
                    if let Some(v) = val.take() {
                        v.recycle(&mut self.pool);
                    }
                }
                for val in &mut self.midi_buffers {
                    if let Some(v) = val.take() {
                        v.recycle(&mut self.pool);
                    }
                }
                for slot in &mut future_midi {
                    if let Some((idx, buf)) = slot.take() {
                        if idx < self.midi_buffers.len() {
                            self.midi_buffers[idx] = Some(crate::graph::DataValue::Midi(buf));
                        } else {
                            self.pool.return_midi_buffer(buf);
                        }
                    }
                }
                if let Some(buf) = self.hardware_input.take() {
                    self.pool.return_audio_buffer(buf);
                }
                self.restore_ref_counts();
            }

            while let Some(event) = self.unified_event_queue.pop_at(frames_processed as u32) {
                let dense_id = event.target_node;
                if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
                    match event.kind {
                        crate::events::EventKind::Midi(midi) => {
                            node.handle_midi_event(crate::events::TimedMidiEvent {
                                timing: 0,
                                event: midi,
                            });
                        }
                        crate::events::EventKind::ParamChange { param_idx, value } => {
                            node.set_parameter_fast(param_idx, value);
                        }
                        crate::events::EventKind::NoteExpression(expr) => {
                            let note = if event.key == crate::events::WILDCARD {
                                0
                            } else {
                                event.key as u8
                            };
                            let channel = if event.channel == crate::events::WILDCARD {
                                0
                            } else {
                                event.channel as u8
                            };
                            node.handle_message(crate::graph::GraphMessage::SingleMidiEvent(
                                crate::events::TimedMidiEvent {
                                    timing: 0,
                                    event: crate::events::MidiEvent::NoteExpression {
                                        channel,
                                        note,
                                        expression: expr,
                                    },
                                },
                            ));
                        }
                        _ => {}
                    }
                }
            }

            let next_event_frame = self
                .unified_event_queue
                .next_event_frame(total_frames as u32) as usize;

            let sub_frames = next_event_frame - frames_processed;
            if sub_frames > 0 {
                let is_final_subblock = frames_processed + sub_frames >= total_frames;
                if is_final_subblock {
                    self.partition_cross_block_midi_buffers(sub_frames);
                } else {
                    let sub_frames_u32 = sub_frames as u32;
                    for (idx, slot) in self.midi_buffers.iter_mut().enumerate() {
                        if let Some(crate::graph::DataValue::Midi(buf)) = slot
                            && buf.as_vec().iter().any(|e| e.timing >= sub_frames_u32)
                        {
                            let mut deferred = self.pool.get_midi_buffer();
                            let vec = buf.as_vec_mut();
                            let mut write_idx = 0;
                            for read_idx in 0..vec.len() {
                                let ev = vec[read_idx];
                                if ev.timing < sub_frames_u32 {
                                    vec[write_idx] = ev;
                                    write_idx += 1;
                                } else {
                                    deferred.push(crate::events::TimedMidiEvent {
                                        timing: ev.timing - sub_frames_u32,
                                        event: ev.event,
                                    });
                                }
                            }
                            vec.truncate(write_idx);
                            let mut deferred_opt = Some(deferred);
                            for f_slot in &mut future_midi {
                                if f_slot.is_none() {
                                    *f_slot = deferred_opt.take().map(|d| (idx, d));
                                    break;
                                }
                            }
                            if let Some(leftover) = deferred_opt {
                                self.pool.return_midi_buffer(leftover);
                            }
                        }
                    }
                }
                if frames_processed == 0 && sub_frames == total_frames {
                    self.hardware_input = hardware_input_full.take();
                } else if let Some(hi) = &hardware_input_full {
                    let ch = hi.channels();
                    let mut sub_hi = self.pool.get_audio_buffer(sub_frames, ch);
                    let start = frames_processed * ch;
                    let end = start + sub_frames * ch;
                    if end <= hi.as_raw().len() {
                        sub_hi
                            .as_raw_mut()
                            .copy_from_slice(&hi.as_raw()[start..end]);
                    }
                    self.hardware_input = Some(sub_hi);
                } else {
                    self.hardware_input = None;
                }

                if self.transport.playing {
                    if crate::fast_math::f64_eq_soft_free(self.transport.bar_beat, 0.0)
                        && crate::fast_math::f64_is_pos_bits(self.transport.position)
                    {
                        self.transport.bar_beat = self.transport.position;
                    }
                    if let Some(ref map) = self.transport.tempo_map {
                        self.transport.bpm = map.bpm_at_beat(self.transport.bar_beat);
                    }
                    self.prepare_and_record_automation_for_subblock();
                }

                self.topology_crossfade_subblock_pos = self.topology_crossfade_pos;
                self.current_subblock_frames = sub_frames;
                self.current_subblock_is_final = is_final_subblock;
                self.execute_node_processing(sub_frames, frames_processed);
                self.current_subblock_frames = 0;

                let mut output_routes = [(0usize, 0usize); Self::MAX_OUTPUT_ROUTES];
                let mut num_output_routes = 0;
                if let Some(master_dense) = self.master_output_node
                    && master_dense < self.dense_to_id.len()
                {
                    const PRIMARY_CHANNEL_OFFSET: usize = 0;
                    let master_id = self.dense_to_id[master_dense];
                    let offset = self
                        .hardware_routing
                        .get_channel_offset(master_id)
                        .unwrap_or(PRIMARY_CHANNEL_OFFSET);
                    if num_output_routes < Self::MAX_OUTPUT_ROUTES {
                        output_routes[num_output_routes] = (master_dense, offset);
                        num_output_routes += 1;
                    }
                }

                for (&node_id, dest) in &self.hardware_routing.routes {
                    if let Some(&dense_id) = self.node_id_to_dense.get(&node_id)
                        && Some(dense_id) != self.master_output_node
                        && num_output_routes < Self::MAX_OUTPUT_ROUTES
                    {
                        output_routes[num_output_routes] = (dense_id, dest.offset());
                        num_output_routes += 1;
                    }
                }

                let master_xfade_old_idx =
                    if self.topology_crossfade_pos < self.topology_crossfade_total_samples {
                        self.active_master_crossfade_old_buf
                    } else {
                        None
                    };
                let xfade_total = self.topology_crossfade_total_samples.max(1) as f32;
                let xfade_pos0 = self.topology_crossfade_subblock_pos;

                for &(dense_id, ch_offset) in output_routes.iter().take(num_output_routes) {
                    let mut chosen_buf_idx = None;
                    if let Some(Some(alloc)) = self.node_allocations.get(dense_id) {
                        for out_ref in &alloc.outputs {
                            if let crate::engine::types::BufferRef::Audio(idx) = *out_ref
                                && idx < self.buffers.len()
                                && matches!(
                                    self.buffers[idx],
                                    Some(crate::graph::DataValue::Audio(_))
                                )
                            {
                                chosen_buf_idx = Some(idx);
                                break;
                            }
                        }
                        if chosen_buf_idx.is_none() {
                            for in_ref in &alloc.inputs {
                                if let crate::engine::types::BufferRef::Audio(idx) = *in_ref
                                    && idx < self.buffers.len()
                                    && matches!(
                                        self.buffers[idx],
                                        Some(crate::graph::DataValue::Audio(_))
                                    )
                                {
                                    chosen_buf_idx = Some(idx);
                                    break;
                                }
                            }
                        }
                    }

                    let use_master_xfade =
                        Some(dense_id) == self.master_output_node && master_xfade_old_idx.is_some();

                    if let Some(idx) = chosen_buf_idx
                        && let Some(crate::graph::DataValue::Audio(buf)) = &self.buffers[idx]
                    {
                        let old_master_opt = if use_master_xfade
                            && let Some(old_idx) = master_xfade_old_idx
                            && old_idx != idx
                            && let Some(Some(crate::graph::DataValue::Audio(old_b))) =
                                self.buffers.get(old_idx)
                        {
                            Some(MasterCrossfadeSource {
                                raw: old_b.as_raw(),
                                channels: old_b.channels().max(MONO_CHANNEL_COUNT),
                                gain: old_b.gain(),
                                silent: old_b.is_silent(),
                            })
                        } else {
                            None
                        };

                        let buf_silent = buf.is_silent();
                        let buf_gain = buf.gain();
                        let both_silent = buf_silent
                            && old_master_opt.as_ref().is_none_or(|old_src| old_src.silent);

                        if !both_silent {
                            let channels = self.hardware_channels;
                            let buf_ch = buf.channels();
                            let buf_data = buf.as_raw();

                            let out_slice = &mut output[frames_processed * channels
                                ..(frames_processed + sub_frames) * channels];
                            for (frame_idx, out_frame) in
                                out_slice.chunks_exact_mut(channels).enumerate()
                            {
                                let (g_old, g_new) = if old_master_opt.is_some() {
                                    let step = xfade_pos0 + frame_idx;
                                    if step >= self.topology_crossfade_total_samples {
                                        (SILENT_AUDIO_SAMPLE, UNITY_AUDIO_GAIN)
                                    } else {
                                        let alpha = (step as f32) / xfade_total;
                                        let angle = core::f32::consts::FRAC_PI_2 * alpha;
                                        let (s, c) = crate::fast_math::sincos_exact_f32(angle);
                                        (c, s)
                                    }
                                } else {
                                    (SILENT_AUDIO_SAMPLE, UNITY_AUDIO_GAIN)
                                };

                                let eff_ch = if buf_ch == 0 {
                                    old_master_opt
                                        .as_ref()
                                        .map_or(0, |old_src| old_src.channels)
                                } else {
                                    buf_ch
                                };
                                let start = frame_idx * buf_ch;
                                let has_new_frame = !buf_silent && start < buf_data.len();

                                if eff_ch == MONO_CHANNEL_COUNT && channels > ch_offset + 1 {
                                    let s_new = if has_new_frame {
                                        buf_data[start] * buf_gain
                                    } else {
                                        SILENT_AUDIO_SAMPLE
                                    };
                                    let s_old_l = old_master_opt
                                        .map_or(SILENT_AUDIO_SAMPLE, |old_src| {
                                            old_src.sample_at(frame_idx, 0)
                                        });
                                    let s_old_r = old_master_opt
                                        .map_or(SILENT_AUDIO_SAMPLE, |old_src| {
                                            old_src.sample_at(frame_idx, 1)
                                        });
                                    out_frame[ch_offset] += g_old * s_old_l + g_new * s_new;
                                    out_frame[ch_offset + 1] += g_old * s_old_r + g_new * s_new;
                                } else if eff_ch > 0 && ch_offset < channels {
                                    let len = (channels - ch_offset).min(eff_ch);
                                    for c in 0..len {
                                        let s_new = if has_new_frame && start + c < buf_data.len() {
                                            buf_data[start + c] * buf_gain
                                        } else {
                                            SILENT_AUDIO_SAMPLE
                                        };
                                        let s_old = old_master_opt
                                            .map_or(SILENT_AUDIO_SAMPLE, |old_src| {
                                                old_src.sample_at(frame_idx, c)
                                            });
                                        out_frame[ch_offset + c] += g_old * s_old + g_new * s_new;
                                    }
                                }
                            }
                        }
                    }
                }
                self.mix_output_matrix_for_subblock(output, frames_processed, sub_frames);
                if self.topology_crossfade_pos < self.topology_crossfade_total_samples {
                    self.topology_crossfade_pos = (self.topology_crossfade_pos + sub_frames)
                        .min(self.topology_crossfade_total_samples);
                }
                if self.transport.playing {
                    // Exact Q63.64 fixed-point beat/clock/MTC accumulator (`2^-64` beat resolution):
                    // zero floating-point drift over decades of playback AND zero Cortex-M33 soft-float calls.
                    let pos_bits = self.transport.position.to_bits();
                    if pos_bits != self.last_synced_transport_pos_bits {
                        self.transport_beat_q64 =
                            f64_to_i128_q64_soft_free(self.transport.position);
                        self.last_synced_transport_pos_bits = pos_bits;
                    }
                    let clock_bits = self.last_clock_beats.to_bits();
                    if clock_bits != self.last_synced_clock_bits {
                        self.last_clock_beats_q64 =
                            f64_to_i128_q64_soft_free(self.last_clock_beats);
                        self.last_synced_clock_bits = clock_bits;
                    }
                    let mtc_bits = self.last_mtc_frames.to_bits();
                    if mtc_bits != self.last_synced_mtc_bits {
                        self.last_mtc_frames_q64 = f64_to_i128_q64_soft_free(self.last_mtc_frames);
                        self.last_synced_mtc_bits = mtc_bits;
                    }

                    let prev_beat_q64 = self.transport_beat_q64;
                    let prev_mtc_q64 = self.last_mtc_frames_q64;
                    self.transport.position_samples += sub_frames as i64;
                    let sr_f32 = sample_rate_f32(self.sample_rate);
                    let start_bpm = if self.transport.bpm <= 0.0 {
                        FALLBACK_BPM_F32
                    } else {
                        self.transport.bpm
                    };
                    let delta_beats_q64 = beats_delta_q64(
                        sub_frames as u64,
                        start_bpm,
                        self.transport.playback_speed,
                        sr_f32,
                    );

                    let curr_beat_q64 = prev_beat_q64.saturating_add(delta_beats_q64);
                    self.transport_beat_q64 = curr_beat_q64;
                    self.transport_beat_error = 0.0;
                    let curr_beat_f64 = i128_q64_to_f64_soft_free(curr_beat_q64);
                    self.transport.position = curr_beat_f64;
                    self.transport.bar_beat = curr_beat_f64;
                    self.last_synced_transport_pos_bits = curr_beat_f64.to_bits();
                    if let Some(ref map) = self.transport.tempo_map {
                        self.transport.bpm = map.bpm_at_beat(self.transport.bar_beat);
                    }

                    let clocks_curr = (curr_beat_q64
                        .saturating_mul(MIDI_CLOCKS_PER_QUARTER_NOTE_I128)
                        .saturating_add(TRANSPORT_BOUNDARY_EPS_Q64)
                        >> Q64_SHIFT) as i64;
                    let clocks_prev = (self
                        .last_clock_beats_q64
                        .saturating_mul(MIDI_CLOCKS_PER_QUARTER_NOTE_I128)
                        .saturating_add(TRANSPORT_BOUNDARY_EPS_Q64)
                        >> Q64_SHIFT) as i64;
                    if clocks_curr > clocks_prev {
                        let max_idx = sub_frames.saturating_sub(1) as i128;
                        let sub_frames_i128 = sub_frames as i128;
                        for c in (clocks_prev + 1)..=clocks_curr {
                            let tick_beat_q64 =
                                (i128::from(c) << Q64_SHIFT) / MIDI_CLOCKS_PER_QUARTER_NOTE_I128;
                            let timing = if delta_beats_q64 > MIN_SUB_INTERP_DELTA_Q64 {
                                let diff_q64 = tick_beat_q64.saturating_sub(prev_beat_q64).max(0);
                                let numer = diff_q64.saturating_mul(sub_frames_i128);
                                (numer.saturating_add(delta_beats_q64 >> 1) / delta_beats_q64)
                                    .clamp(0, max_idx) as u32
                            } else {
                                0
                            };
                            crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(
                                &mut self.all_midi_scratch,
                                crate::events::TimedMidiEvent {
                                    timing,
                                    event: crate::events::MidiEvent::Clock,
                                },
                            );
                        }
                    }
                    self.last_clock_beats_q64 = curr_beat_q64;
                    self.last_clock_beats = curr_beat_f64;
                    self.last_synced_clock_bits = curr_beat_f64.to_bits();

                    let smpte_offset_q64 =
                        f64_to_i128_q64_soft_free(self.transport.smpte_offset_seconds);
                    let pos_secs_q64 =
                        samples_to_seconds_q64(self.transport.position_samples, sr_f32);
                    let abs_secs_q64 = smpte_offset_q64.saturating_add(pos_secs_q64);
                    let qf_rate_q32 = f32_to_i64_q32_32_soft_free(
                        self.transport.smpte_frame_rate * MTC_QUARTER_FRAMES_PER_FRAME_F32,
                    );
                    let frames_curr_q64 = q64_mul_q32(abs_secs_q64, qf_rate_q32);
                    let qf_curr = (frames_curr_q64.saturating_add(TRANSPORT_BOUNDARY_EPS_Q64)
                        >> Q64_SHIFT) as i64;
                    let qf_prev = (prev_mtc_q64.saturating_add(TRANSPORT_BOUNDARY_EPS_Q64)
                        >> Q64_SHIFT) as i64;
                    if qf_curr > qf_prev {
                        // Hoist SMPTE timecode out of the quarter-frame loop — it doesn't change per QF.
                        let smpte = self.transport.get_smpte_timecode(sr_f32);
                        let delta_qf_q64 = frames_curr_q64.saturating_sub(prev_mtc_q64);
                        let max_idx = sub_frames.saturating_sub(1) as i128;
                        let sub_frames_i128 = sub_frames as i128;
                        for q in qf_prev..qf_curr {
                            let q_tick_q64 = i128::from(q + 1) << Q64_SHIFT;
                            let timing = if delta_qf_q64 > MIN_SUB_INTERP_DELTA_Q64 {
                                let diff_q64 = q_tick_q64.saturating_sub(prev_mtc_q64).max(0);
                                let numer = diff_q64.saturating_mul(sub_frames_i128);
                                (numer.saturating_add(delta_qf_q64 >> 1) / delta_qf_q64)
                                    .clamp(0, max_idx) as u32
                            } else {
                                0
                            };
                            let msg_type = (q % 8) as u8;
                            let nibble = match msg_type {
                                0 => smpte.frames & 0x0F,
                                1 => (smpte.frames >> 4) & 0x01,
                                2 => smpte.seconds & 0x0F,
                                3 => (smpte.seconds >> 4) & 0x03,
                                4 => smpte.minutes & 0x0F,
                                5 => (smpte.minutes >> 4) & 0x03,
                                6 => smpte.hours & 0x0F,
                                7 => ((smpte.hours >> 4) & 0x01) | 0x02,
                                _ => 0,
                            };
                            let msg = (msg_type << 4) | nibble;
                            crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(
                                &mut self.all_midi_scratch,
                                crate::events::TimedMidiEvent {
                                    timing,
                                    event: crate::events::MidiEvent::MidiTimeCode { msg },
                                },
                            );
                        }
                    }
                    self.last_mtc_frames_q64 = frames_curr_q64;
                    let frames_curr_f64 = i128_q64_to_f64_soft_free(frames_curr_q64);
                    self.last_mtc_frames = frames_curr_f64;
                    self.last_synced_mtc_bits = frames_curr_f64.to_bits();

                    if self.transport.loop_enabled {
                        let loop_end_q64 = f64_to_i128_q64_soft_free(self.transport.loop_end);
                        if curr_beat_q64.saturating_add(TRANSPORT_BOUNDARY_EPS_Q64) >= loop_end_q64
                        {
                            let loop_start_q64 =
                                f64_to_i128_q64_soft_free(self.transport.loop_start);
                            let loop_len_q64 = loop_end_q64.saturating_sub(loop_start_q64);
                            if loop_len_q64 > 0 {
                                let overshoot_q64 =
                                    curr_beat_q64.saturating_sub(loop_end_q64).max(0);
                                let wrapped_q64 =
                                    loop_start_q64.saturating_add(overshoot_q64 % loop_len_q64);
                                self.transport_beat_q64 = wrapped_q64;
                                self.transport_beat_error = 0.0;
                                let wrapped_f64 = i128_q64_to_f64_soft_free(wrapped_q64);
                                self.transport.position = wrapped_f64;
                                self.transport.bar_beat = wrapped_f64;
                                self.last_synced_transport_pos_bits = wrapped_f64.to_bits();
                                if let Some(ref map) = self.transport.tempo_map {
                                    self.transport.bpm = map.bpm_at_beat(self.transport.bar_beat);
                                }
                                self.transport.position_samples =
                                    beats_q64_to_samples_round(wrapped_q64, sr_f32, start_bpm);
                                self.last_clock_beats_q64 = wrapped_q64;
                                self.last_clock_beats = wrapped_f64;
                                self.last_synced_clock_bits = wrapped_f64.to_bits();
                                let wrapped_secs_q64 = smpte_offset_q64.saturating_add(
                                    samples_to_seconds_q64(self.transport.position_samples, sr_f32),
                                );
                                let wrapped_mtc_q64 = q64_mul_q32(wrapped_secs_q64, qf_rate_q32);
                                self.last_mtc_frames_q64 = wrapped_mtc_q64;
                                let wrapped_mtc_f64 = i128_q64_to_f64_soft_free(wrapped_mtc_q64);
                                self.last_mtc_frames = wrapped_mtc_f64;
                                self.last_synced_mtc_bits = wrapped_mtc_f64.to_bits();
                            }
                        }
                    }
                }

                frames_processed += sub_frames;
            }
        }
        for slot in &mut future_midi {
            if let Some((_, buf)) = slot.take() {
                self.pool.return_midi_buffer(buf);
            }
        }
        if let Some(hi) = hardware_input_full {
            self.pool.return_audio_buffer(hi);
        }
        if total_frames > 0 {
            self.has_rendered_audio = true;
        }
        if self.topology_crossfade_pos >= self.topology_crossfade_total_samples {
            self.active_port_crossfades.clear();
            self.active_master_crossfade_old_buf = None;
            self.pending_port_fade_ins.clear();
        }
    }

    /// Mixes active `MultiChannelOutputMatrix` track routes into the interleaved hardware output
    /// buffer with zero heap allocations alongside `hardware_routing`.
    fn mix_output_matrix_for_subblock(
        &self,
        output: &mut [f32],
        frames_processed: usize,
        sub_frames: usize,
    ) {
        if self.output_matrix.routes.is_empty() {
            return;
        }
        let channels = self.hardware_channels.max(1);
        let start = frames_processed * channels;
        let end = (frames_processed + sub_frames) * channels;
        if end > output.len() {
            return;
        }
        let out_slice = &mut output[start..end];
        for &route in &self.output_matrix.routes {
            let cached_dense = self
                .track_output_dense_ids
                .get(route.track_id)
                .copied()
                .flatten();
            let fader_opt = if route.cue_solo {
                match cached_dense.and_then(|d| self.dense_to_id.get(d).copied()) {
                    Some(nid) => Some(nid),
                    None => self.track_output_nodes.get(&route.track_id).copied(),
                }
            } else {
                None
            };
            let buf_idx_opt = self
                .resolve_pre_fader_audio_buf_idx(route.track_id, fader_opt)
                .or_else(|| {
                    let out_dense = if let Some(d) = cached_dense {
                        d
                    } else {
                        let out_node = self.track_output_nodes.get(&route.track_id).copied()?;
                        self.resolve_dense_id(out_node)?
                    };
                    let alloc = self.node_allocations.get(out_dense)?.as_ref()?;
                    alloc.outputs.iter().find_map(|out_ref| {
                        if let crate::engine::types::BufferRef::Audio(idx) = *out_ref
                            && matches!(
                                self.buffers.get(idx),
                                Some(Some(crate::graph::DataValue::Audio(_)))
                            )
                        {
                            Some(idx)
                        } else {
                            None
                        }
                    })
                });
            if let Some(buf_idx) = buf_idx_opt
                && let Some(Some(crate::graph::DataValue::Audio(src_buf))) =
                    self.buffers.get(buf_idx)
            {
                crate::routing::MultiChannelOutputMatrix::mix_into_hardware_output(
                    route, src_buf, sub_frames, channels, out_slice,
                );
            }
        }
    }
}
