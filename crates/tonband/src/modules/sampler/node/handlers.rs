use alloc::sync::Arc;

use super::{SampleData, SampleZone, SamplerNode, StorageWrapper, VOICE_QUEUE_CAPACITY};
#[cfg(feature = "std")]
use crate::modules::sampler::backend::TickResult;
use crate::{
    data_model::SampleInfo,
    dsp::EnvelopeState,
    modules::sampler::{
        DiskStreamerBackend, MAX_STREAM_VOICES, StreamCommand,
        constants::{COMMAND_QUEUE_CAPACITY, RECORD_QUEUE_CAPACITY},
    },
};

#[derive(Debug)]
pub struct LoadSampleParams {
    pub note: u8,
    pub data: alloc::sync::Arc<alloc::vec::Vec<f32>>,
    pub sample_rate: Option<f32>,
    pub channels: Option<usize>,
    pub note_range: Option<(u8, u8)>,
    pub velocity_range: Option<(u8, u8)>,
    pub base_bpm: Option<f32>,
    pub layer: u8,
}

impl SamplerNode {
    pub fn handle_load_streaming_sample(&mut self, note: u8, info: SampleInfo) {
        if info.is_empty() || info.channels == 0 || info.num_samples == 0 {
            if !info.is_empty() {
                crate::logging::error!(
                    "[SamplerNode] Rejecting streaming sample for note {note}: invalid channels={} or num_samples={}",
                    info.channels,
                    info.num_samples
                );
            }
            self.remove_zones_for_note_layer(note, 0);
            if let Some(tx) = self.command_tx.as_mut()
                && let Err(err) = tx.0.push(StreamCommand::UpdateSample {
                    note,
                    info: crate::data_model::EMPTY_SAMPLE_INFO,
                })
            {
                crate::logging::error!(
                    "Sampler: stream command queue full ({err:?}), clear UpdateSample dropped for note {note}"
                );
            }
            return;
        }
        let sample_rate = if info.sample_rate > 0 {
            info.sample_rate as f32
        } else {
            crate::logging::warn!(
                "[SamplerNode] Streaming sample for note {note} has sample_rate=0; using engine rate {}",
                self.engine_sample_rate
            );
            self.engine_sample_rate
        };
        let eff_ss = self.sample_start.clamp(0.0, 1.0);
        let eff_se = self.sample_end.clamp(0.0, 1.0).max(eff_ss);
        let (eff_ls, eff_le) = if self.scratch.explicit_loop_configured {
            let ls = self.loop_start.clamp(0.0, 1.0);
            (ls, self.loop_end.clamp(0.0, 1.0).max(ls))
        } else {
            (eff_ss, eff_se)
        };
        self.scratch.note_has_explicit_loop[usize::from(note).min(127)] =
            self.scratch.explicit_loop_configured;
        let zone = SampleZone {
            root_note: note,
            data: SampleData::Disk(info),
            sample_rate,
            channels: u32::from(info.channels),
            note_range: (note, note),
            velocity_range: (0.0, 1.0),
            loop_mode: self.state.loop_mode,
            loop_start: eff_ls,
            loop_end: eff_le,
            offset: eff_ss,
            end: eff_se,
            tune_cents: 0,
            attenuation_db: 0.0,
            ampeg_attack: None,
            ampeg_decay: None,
            ampeg_sustain: None,
            ampeg_release: None,
            base_bpm: None,
            pan: 0.0,
            layer: 0,
            loop_crossfade_samples: 0,
        };
        if let Some(pos) = self
            .zones
            .iter()
            .position(|z| z.root_note == note && z.layer == 0)
        {
            let old_zone = core::mem::replace(&mut self.zones[pos], zone);
            Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, old_zone.data);
            self.invalidate_zone_mip_map(pos);
            self.remove_duplicate_zones_after(pos + 1, note, 0);
        } else {
            self.zones.push(zone);
            self.sync_zone_articulations_len();
        }
        for v in &mut self.voices {
            v.ensure_streaming_buffers();
        }
        if let Some(tx) = self.command_tx.as_mut()
            && let Err(err) = tx.0.push(StreamCommand::UpdateSample { note, info })
        {
            crate::logging::error!(
                "Sampler: stream command queue full ({err:?}), UpdateSample dropped for note {note}"
            );
        }
    }

    fn remove_duplicate_zones_after(&mut self, start_idx: usize, note: u8, layer: u8) {
        let mut idx = start_idx;
        while idx < self.zones.len() {
            if self.zones[idx].root_note == note && self.zones[idx].layer == layer {
                let dup = self.remove_zone(idx);
                Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, dup.data);
            } else {
                idx += 1;
            }
        }
    }

    fn remove_zones_for_note_layer(&mut self, note: u8, layer: u8) {
        self.remove_duplicate_zones_after(0, note, layer);
    }

    fn clear_zone_and_retire_ram(
        &mut self,
        note: u8,
        layer: u8,
        data: alloc::sync::Arc<alloc::vec::Vec<f32>>,
    ) {
        self.remove_zones_for_note_layer(note, layer);
        Self::retire_sample_data(
            &mut self.garbage_tx,
            &mut self.garbage_rx,
            SampleData::Ram(data),
        );
    }

    /// Triggers a voice for the given pad index.
    pub fn handle_trigger_pad(&mut self, pad: usize) {
        let note = 48u8.saturating_add(u8::try_from(pad).unwrap_or(u8::MAX - 48));
        self.trigger_voice(note, 1.0, 0);
    }

    #[cold]
    #[inline(never)]
    pub fn handle_set_storage(&mut self, storage: &crate::graph::DebugStorage) {
        self.storage = StorageWrapper(Some(storage.0.clone()));
        for v in &mut self.voices {
            v.ensure_streaming_buffers();
        }
        let (command_tx, command_rx) = rtrb::RingBuffer::new(COMMAND_QUEUE_CAPACITY);
        let mut voice_producers = alloc::vec::Vec::new();
        let mut voice_consumers = alloc::vec::Vec::new();
        for _ in 0..MAX_STREAM_VOICES {
            let (tx, rx) = rtrb::RingBuffer::new(VOICE_QUEUE_CAPACITY);
            voice_producers.push(crate::graph::SendProducer(tx));
            voice_consumers.push(Some(crate::modules::sampler::types::SyncConsumer(rx)));
        }
        let (record_tx, record_rx) = rtrb::RingBuffer::new(RECORD_QUEUE_CAPACITY);
        self.command_tx = Some(crate::modules::sampler::types::SyncProducer(command_tx));
        self.voice_rxs = voice_consumers;
        self.record_tx = Some(crate::modules::sampler::types::SyncProducer(record_tx));

        let mut backend = DiskStreamerBackend::new_boxed(
            storage.0.clone(),
            crate::graph::SendConsumer(command_rx),
            voice_producers,
            crate::graph::SendConsumer(record_rx),
        );
        for zone in &self.zones {
            if let SampleData::Disk(info) = &zone.data {
                backend.samples[zone.root_note as usize] = *info;
            }
        }
        #[cfg(feature = "std")]
        if self.use_thread {
            match std::thread::Builder::new()
                .name(alloc::string::String::from("DiskStreamer"))
                .spawn(move || {
                    loop {
                        match backend.tick() {
                            TickResult::WorkDone => {}
                            TickResult::NoWork => {
                                std::thread::sleep(core::time::Duration::from_millis(2));
                            }
                            TickResult::Shutdown => break,
                        }
                    }
                }) {
                Ok(_handle) => {}
                Err(e) => {
                    crate::logging::error!(
                        "SamplerNode: failed to spawn DiskStreamer thread: {e:?}"
                    );
                }
            }
        } else {
            self.backend = Some(backend);
        }

        #[cfg(not(feature = "std"))]
        {
            self.backend = Some(backend);
        }
    }

    pub fn handle_load_sample(&mut self, params: LoadSampleParams) {
        const DEFAULT_LOAD_CHANNELS: usize = 1;
        let LoadSampleParams {
            note,
            data,
            sample_rate,
            channels,
            note_range,
            velocity_range,
            base_bpm,
            layer,
        } = params;
        if data.is_empty() {
            crate::logging::debug!(
                "[SamplerNode] Clearing zone note={note} layer={layer}: empty sample sentinel"
            );
            self.clear_zone_and_retire_ram(note, layer, data);
            return;
        }
        let raw_channels = channels.unwrap_or(DEFAULT_LOAD_CHANNELS);
        let channels_u32 = match u32::try_from(raw_channels) {
            Ok(ch) if ch > 0 => ch,
            Ok(_) => {
                crate::logging::error!(
                    "[SamplerNode] Rejecting LoadSample note={note} layer={layer}: invalid channels=0"
                );
                self.clear_zone_and_retire_ram(note, layer, data);
                return;
            }
            Err(err) => {
                crate::logging::error!(
                    "[SamplerNode] Rejecting LoadSample note={note} layer={layer}: channels={raw_channels} exceeds u32 ({err})"
                );
                self.clear_zone_and_retire_ram(note, layer, data);
                return;
            }
        };
        if data.len() < raw_channels {
            crate::logging::warn!(
                "[SamplerNode] Rejecting LoadSample note={note} layer={layer}: {} samples < {raw_channels} channels",
                data.len()
            );
            self.clear_zone_and_retire_ram(note, layer, data);
            return;
        }
        let valid_sr = match sample_rate {
            Some(sr) if sr.is_finite() && sr > 0.0 => sr,
            Some(bad_sr) => {
                crate::logging::warn!(
                    "[SamplerNode] Invalid sample_rate {bad_sr} for note={note} layer={layer}; using engine rate {}",
                    self.engine_sample_rate
                );
                self.engine_sample_rate
            }
            None => self.engine_sample_rate,
        };
        crate::logging::debug!("handle_load_sample: note={note} layer={layer} ch={channels_u32}");
        let eff_ss = self.sample_start.clamp(0.0, 1.0);
        let eff_se = self.sample_end.clamp(0.0, 1.0).max(eff_ss);
        let (eff_ls, eff_le) = if self.scratch.explicit_loop_configured {
            let ls = self.loop_start.clamp(0.0, 1.0);
            (ls, self.loop_end.clamp(0.0, 1.0).max(ls))
        } else {
            (eff_ss, eff_se)
        };
        self.scratch.note_has_explicit_loop[usize::from(note).min(127)] =
            self.scratch.explicit_loop_configured;
        let zone = SampleZone {
            data: SampleData::Ram(data),
            channels: channels_u32,
            sample_rate: valid_sr,
            root_note: note,
            note_range: note_range.unwrap_or((note, note)),
            velocity_range: velocity_range.map_or((0.0, 1.0), |(l, h)| {
                (f32::from(l) / 127.0, f32::from(h) / 127.0)
            }),
            loop_mode: self.state.loop_mode,
            loop_start: eff_ls,
            loop_end: eff_le,
            offset: eff_ss,
            end: eff_se,
            tune_cents: 0,
            attenuation_db: 0.0,
            ampeg_attack: None,
            ampeg_decay: None,
            ampeg_sustain: None,
            ampeg_release: None,
            base_bpm,
            pan: 0.0,
            layer,
            loop_crossfade_samples: 0,
        };
        if let Some(pos) = self
            .zones
            .iter()
            .position(|z| z.root_note == note && z.layer == layer)
        {
            let old_zone = core::mem::replace(&mut self.zones[pos], zone);
            Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, old_zone.data);
            self.invalidate_zone_mip_map(pos);
            self.remove_duplicate_zones_after(pos + 1, note, layer);
        } else {
            self.zones.push(zone);
        }
        self.build_mip_maps();
        #[cfg(all(feature = "time-stretch", feature = "std", not(target_os = "none")))]
        if self.mip_map_policy != super::MipMapPolicy::ZeroAllocDirect
            && !crate::safety::is_in_real_time_context()
        {
            self.prepare_time_stretch_buffers(super::CHUNK_SCRATCH_LEN * 8);
        }
    }

    /// Pre-allocates per-voice phase-vocoder states and per-block scratch buffers off the RT
    /// thread so triggering warped `#beats`/`#complex`/`#complex_pro` clips in `process()`
    /// performs zero heap allocations and zero deallocations (`M40.2`).
    #[cfg(feature = "time-stretch")]
    pub fn prepare_time_stretch_buffers(&mut self, max_frames: usize) {
        if self.mip_map_policy == super::MipMapPolicy::ZeroAllocDirect {
            return;
        }
        let target_frames = max_frames.max(super::CHUNK_SCRATCH_LEN);
        let min_vocoder_in = target_frames.saturating_mul(32);
        if self.scratch.env_vals.len() < target_frames {
            self.scratch.env_vals.resize(target_frames, 0.0);
        }
        if self.scratch.vocoder_out.len() < target_frames {
            self.scratch.vocoder_out.resize(target_frames, 0.0);
        }
        if self.scratch.vocoder_in.len() < min_vocoder_in {
            self.scratch.vocoder_in.resize(min_vocoder_in, 0.0);
        }
        for v in &mut self.voices {
            v.ensure_time_stretch_buffers();
        }
    }

    /// Drops a slice marker at the current playback position.
    ///
    /// # Panics
    ///
    /// Panics if the zone data length exceeds `u32::MAX`.
    pub fn handle_drop_marker(&mut self) {
        if let Some(v) = self
            .last_triggered_voice_idx
            .and_then(|idx| self.voices.get(idx))
            .filter(|v| v.playing)
        {
            let pos = super::process::q32_to_frame_u32(v.pos_q32());
            if let Some(zone) = v.zone.as_ref() {
                let total = Self::zone_total_frames(zone).min(u32::MAX as usize) as u32;
                if self.state.slices.is_empty() {
                    self.state.slices.push((0, pos));
                    self.state.slices.push((pos, total));
                } else if let Some(last) = self.state.slices.last_mut() {
                    let old_end = last.1;
                    last.1 = pos;
                    self.state.slices.push((pos, old_end));
                }

                for i in 0..crate::status::MAX_SLICES {
                    let bounds = self.state.slices.get(i).copied();
                    self.status_updates
                        .push_back(crate::status::StatusUpdate::SlicesUpdated {
                            node_id: crate::graph::NodeId(uuid::Uuid::nil()),
                            slice_idx: i as u32,
                            bounds,
                        });
                }
            }
        }
    }

    pub fn handle_normalize(&mut self, note: u8) {
        if let Some(pos) = self.zones.iter().position(|z| z.root_note == note)
            && let SampleData::Ram(arc_data) = &self.zones[pos].data
        {
            let mut new_data = (**arc_data).clone();
            let mut max_abs = 0.0f32;
            for &s in &new_data {
                let abs = libm::fabsf(s);
                if abs > max_abs {
                    max_abs = abs;
                }
            }
            if max_abs > 0.0 {
                let scale = 1.0 / max_abs;
                for s in &mut new_data {
                    *s *= scale;
                }
                let old_data = core::mem::replace(
                    &mut self.zones[pos].data,
                    SampleData::Ram(Arc::new(new_data)),
                );
                Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, old_data);
                self.invalidate_zone_mip_map(pos);
                self.build_mip_maps();
            }
        }
    }

    pub fn handle_render_voice(&mut self, note: u8) {
        let sr = self.engine_sample_rate as usize;
        let buffer = self.render_voice_to_buffer(note, sr * 2);

        self.remove_rendered_layers(note);
        self.replace_zone_with_rendered(note, buffer);

        self.layer_mix[note as usize] = 0.0;
    }

    /// Renders a voice for the given note into a sample buffer.
    fn render_voice_to_buffer(&mut self, note: u8, max_frames: usize) -> alloc::vec::Vec<f32> {
        let chunk_size = 256;
        let mut buffer = alloc::vec::Vec::new();
        buffer.resize(max_frames, 0.0);

        self.trigger_voice(note, 1.0, 0);
        let mut rendered_frames = 0;

        while rendered_frames < buffer.len() {
            let mut chunk = alloc::vec![0.0; chunk_size];
            for v in &mut self.voices {
                if !v.playing || v.note != note {
                    continue;
                }

                for chunk_val in chunk.iter_mut().take(chunk_size) {
                    if v.env.state == EnvelopeState::Idle {
                        v.playing = false;
                        break;
                    }

                    let env_val = v.env.process();

                    if let Some(zone) = &v.zone
                        && let SampleData::Ram(data) = &zone.data
                    {
                        let pos_q32 = v.pos_q32();
                        let pos_idx = super::process::q32_to_frame_u32(pos_q32) as usize;
                        if pos_idx < data.len() {
                            *chunk_val +=
                                data[pos_idx] * env_val * v.layer_gain * v.slice_gain * v.velocity;
                            v.set_pos_q32(pos_q32.saturating_add(crate::fast_math::Q32_ONE_I64));
                        } else {
                            v.playing = false;
                        }
                    }
                }

                if !v.playing
                    && let Some(z) = v.zone.take()
                {
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
                }
            }

            for i in 0..chunk_size {
                if rendered_frames + i < buffer.len() {
                    buffer[rendered_frames + i] = chunk[i];
                }
            }
            rendered_frames += chunk_size;

            if !self.voices.iter().any(|v| v.playing && v.note == note) {
                break;
            }
        }

        buffer.truncate(rendered_frames);
        buffer
    }

    /// Removes layer-1 zones for the given note.
    fn remove_rendered_layers(&mut self, note: u8) {
        let mut i = 0;
        while i < self.zones.len() {
            if self.zones[i].root_note == note && self.zones[i].layer == 1 {
                let removed = self.remove_zone(i);
                Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, removed.data);
            } else {
                i += 1;
            }
        }
    }

    /// Replaces the base layer zone data with the rendered buffer.
    fn replace_zone_with_rendered(&mut self, note: u8, buffer: alloc::vec::Vec<f32>) {
        if let Some(pos) = self
            .zones
            .iter()
            .position(|z| z.root_note == note && z.layer == 0)
        {
            let old_data =
                core::mem::replace(&mut self.zones[pos].data, SampleData::Ram(Arc::new(buffer)));
            Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, old_data);
            self.invalidate_zone_mip_map(pos);
            self.build_mip_maps();
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{sync::Arc, vec::Vec};

    use super::*;
    use crate::{
        graph::LoopMode,
        modules::sampler::types::{SampleData, SampleZone},
    };

    fn create_zone(note: u8, layer: u8) -> SampleZone {
        SampleZone {
            data: SampleData::Ram(Arc::new(Vec::from([0.5_f32; 100]))),
            channels: 1,
            sample_rate: 44100.0,
            root_note: note,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: LoopMode::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            tune_cents: 0,
            attenuation_db: 0.0,
            ampeg_attack: None,
            ampeg_decay: None,
            ampeg_sustain: None,
            ampeg_release: None,
            base_bpm: None,
            pan: 0.0,
            layer,
            loop_crossfade_samples: 0,
        }
    }

    // --- handle_load_sample ---

    #[test]
    fn handle_load_sample_adds_new_zone() {
        let mut node = SamplerNode::new(4);
        assert_eq!(node.zones.len(), 0);

        let data = Arc::new(Vec::from([1.0_f32; 50]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data,
            sample_rate: Some(44100.0),
            channels: Some(1),
            note_range: Some((48, 72)),
            velocity_range: None,
            base_bpm: Some(120.0),
            layer: 0,
        });

        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zones[0].root_note, 60);
        assert_eq!(node.zones[0].note_range, (48, 72));
        assert_eq!(node.zones[0].base_bpm, Some(120.0));
    }

    #[test]
    fn handle_load_sample_replaces_existing_zone_same_note_and_layer() {
        let mut node = SamplerNode::new(4);

        let data1 = Arc::new(Vec::from([1.0_f32; 50]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data: data1,
            sample_rate: None,
            channels: None,
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        assert_eq!(node.zones.len(), 1);

        let data2 = Arc::new(Vec::from([2.0_f32; 200]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data: data2,
            sample_rate: Some(48000.0),
            channels: Some(2),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });

        // Should still have 1 zone (replaced, not appended)
        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zones[0].sample_rate, 48000.0);
    }

    #[test]
    fn handle_load_sample_replacement_rebuilds_mip_map_from_new_data() {
        const OLD_LEVEL: f32 = 0.0;
        const NEW_LEVEL: f32 = 0.5;
        const FRAMES: usize = 64;
        let mut node = SamplerNode::new(4);
        for level in [OLD_LEVEL, NEW_LEVEL] {
            node.handle_load_sample(LoadSampleParams {
                note: 60,
                data: Arc::new(Vec::from([level; FRAMES])),
                sample_rate: None,
                channels: Some(1),
                note_range: None,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            });
        }

        let mip_map = node.zone_articulations[0]
            .mip_map
            .as_ref()
            .expect("RAM zone must have a MIP-map");
        assert_eq!(mip_map.levels[0].as_slice(), [NEW_LEVEL; FRAMES].as_slice());
    }

    #[test]
    fn remove_rendered_layers_keeps_articulations_aligned() {
        const KEPT_NOTE: u8 = 64;
        let mut node = SamplerNode::new(4);
        node.zones.push(create_zone(60, 1));
        node.zones.push(create_zone(KEPT_NOTE, 0));
        node.build_mip_maps();

        node.remove_rendered_layers(60);

        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zone_articulations.len(), node.zones.len());
        assert_eq!(node.zones[0].root_note, KEPT_NOTE);
    }

    #[test]
    fn handle_load_sample_different_layers_add_separate_zones() {
        let mut node = SamplerNode::new(4);

        let data_a = Arc::new(Vec::from([1.0_f32; 50]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data: data_a,
            sample_rate: None,
            channels: None,
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });

        let data_b = Arc::new(Vec::from([2.0_f32; 80]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data: data_b,
            sample_rate: None,
            channels: None,
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 1,
        });

        assert_eq!(node.zones.len(), 2);
        assert_eq!(node.zones[0].layer, 0);
        assert_eq!(node.zones[1].layer, 1);
    }

    #[test]
    fn handle_load_sample_velocity_range_scaling() {
        let mut node = SamplerNode::new(4);

        let data = Arc::new(Vec::from([0.0_f32; 10]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data,
            sample_rate: None,
            channels: None,
            note_range: None,
            velocity_range: Some((0, 64)),
            base_bpm: None,
            layer: 0,
        });

        // velocity_range(0, 64) → (0.0/127.0, 64.0/127.0)
        let (lo, hi) = node.zones[0].velocity_range;
        assert!((lo - 0.0).abs() < 1e-5);
        assert!((hi - 64.0 / 127.0).abs() < 1e-3);
    }

    // --- handle_load_streaming_sample ---

    #[test]
    fn handle_load_streaming_sample_adds_disk_zone() {
        let mut node = SamplerNode::new(4);

        let info = SampleInfo {
            data_offset: 1024,
            data_length: 2048,
            sample_rate: 44100,
            num_samples: 512,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };

        node.handle_load_streaming_sample(60, info);
        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zones[0].root_note, 60);
        assert!(matches!(node.zones[0].data, SampleData::Disk(_)));
    }

    #[test]
    fn handle_load_streaming_sample_empty_info_removes_zone() {
        let mut node = SamplerNode::new(4);

        // First add a zone
        let info = SampleInfo {
            data_offset: 1024,
            data_length: 2048,
            sample_rate: 44100,
            num_samples: 512,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        node.handle_load_streaming_sample(60, info);
        assert_eq!(node.zones.len(), 1);

        // Now "remove" it with empty info
        node.handle_load_streaming_sample(60, crate::data_model::EMPTY_SAMPLE_INFO);
        assert_eq!(node.zones.len(), 0);
    }

    #[test]
    fn handle_load_streaming_sample_replaces_existing_zone() {
        let mut node = SamplerNode::new(4);

        let info1 = SampleInfo {
            data_offset: 0,
            data_length: 100,
            sample_rate: 44100,
            num_samples: 25,
            channels: 1,
            bit_depth: 16,
            flags: 0,
        };
        node.handle_load_streaming_sample(60, info1);
        assert_eq!(node.zones.len(), 1);

        let info2 = SampleInfo {
            data_offset: 500,
            data_length: 200,
            sample_rate: 48000,
            num_samples: 50,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        node.handle_load_streaming_sample(60, info2);
        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zones[0].sample_rate, 48000.0);
    }

    #[test]
    fn handle_load_streaming_sample_two_zones_triggers_only_matching_note() {
        let mut node = SamplerNode::new(8);
        let info_a = SampleInfo {
            data_offset: 1024,
            data_length: 4096,
            sample_rate: 44_100,
            num_samples: 1024,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        let info_b = SampleInfo {
            data_offset: 8192,
            data_length: 4096,
            sample_rate: 48_000,
            num_samples: 1024,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        node.handle_load_streaming_sample(43, info_a);
        node.handle_load_streaming_sample(56, info_b);
        assert_eq!(node.zones.len(), 2);
        assert_eq!(node.zones[0].note_range, (43, 43));
        assert_eq!(node.zones[1].note_range, (56, 56));

        node.trigger_voice(43, 1.0, 0);
        let active_roots: alloc::vec::Vec<u8> = node
            .voices
            .iter()
            .filter(|v| v.playing)
            .filter_map(|v| v.zone.as_ref().map(|z| z.root_note))
            .collect();
        assert_eq!(
            active_roots,
            alloc::vec![43],
            "triggering note 43 must start only note 43's streaming voice, got {active_roots:?}"
        );
    }

    #[test]
    fn handle_load_streaming_sample_rejects_zero_channels_and_zero_frames() {
        let mut node = SamplerNode::new(4);
        let valid = SampleInfo {
            data_offset: 1024,
            data_length: 2048,
            sample_rate: 44_100,
            num_samples: 512,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        node.handle_load_streaming_sample(43, valid);
        node.handle_load_streaming_sample(56, valid);

        let zero_ch = SampleInfo {
            channels: 0,
            ..valid
        };
        node.handle_load_streaming_sample(43, zero_ch);
        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zones[0].root_note, 56);

        let zero_frames = SampleInfo {
            num_samples: 0,
            ..valid
        };
        node.handle_load_streaming_sample(56, zero_frames);
        assert!(node.zones.is_empty());
    }

    #[test]
    fn handle_load_streaming_sample_zero_rate_uses_engine_rate_and_dedupes_reloads() {
        let mut node = SamplerNode::new(4);
        node.engine_sample_rate = 48_000.0;
        let zero_rate = SampleInfo {
            data_offset: 512,
            data_length: 1024,
            sample_rate: 0,
            num_samples: 256,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        node.handle_load_streaming_sample(45, zero_rate);
        node.handle_load_streaming_sample(45, zero_rate);
        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zones[0].root_note, 45);
        assert_eq!(node.zones[0].note_range, (45, 45));
        assert_eq!(node.zones[0].sample_rate, 48_000.0);
    }

    // --- handle_normalize ---

    #[test]
    fn handle_normalize_scales_to_unity_peak() {
        let mut node = SamplerNode::new(4);

        // Load a sample with peak at 0.5
        let data = Arc::new(Vec::from([0.25_f32, -0.5, 0.1, 0.0]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data,
            sample_rate: None,
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });

        node.handle_normalize(60);

        if let SampleData::Ram(ref arc) = node.zones[0].data {
            // Peak was 0.5, scale = 1/0.5 = 2.0
            assert!((arc[0] - 0.5).abs() < 1e-5); // 0.25 * 2 = 0.5
            assert!((arc[1] - (-1.0)).abs() < 1e-5); // -0.5 * 2 = -1.0
            assert!((arc[2] - 0.2).abs() < 1e-5); // 0.1 * 2 = 0.2
            assert!((arc[3] - 0.0).abs() < 1e-5); // 0.0 * 2 = 0.0
        } else {
            panic!("Expected Ram sample data");
        }
    }

    #[test]
    fn handle_normalize_all_zero_does_not_modify() {
        let mut node = SamplerNode::new(4);

        let data = Arc::new(Vec::from([0.0_f32; 10]));
        node.handle_load_sample(LoadSampleParams {
            note: 60,
            data,
            sample_rate: None,
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });

        node.handle_normalize(60);

        // max_abs == 0 → no change
        if let SampleData::Ram(ref arc) = node.zones[0].data {
            for &s in arc.iter() {
                assert_eq!(s, 0.0);
            }
        }
    }

    // --- handle_trigger_pad ---

    #[test]
    fn handle_trigger_pad_triggers_correct_note() {
        let mut node = SamplerNode::new(4);
        // Load a zone for note 48 (pad 0 → note 48)
        let zone = create_zone(48, 0);
        node.zones.push(zone);

        node.handle_trigger_pad(0);

        // Should have triggered voice for note 48
        assert!(node.voices.iter().any(|v| v.playing && v.note == 48));
    }

    // --- handle_drop_marker ---

    #[test]
    fn handle_drop_marker_creates_first_slices() {
        let mut node = SamplerNode::new(4);

        // Set up a zone and trigger a voice
        let zone = create_zone(60, 0);
        node.zones.push(zone);
        node.trigger_voice(60, 1.0, 0);

        // Advance the position of the triggered voice
        let idx = node.last_triggered_voice_idx.unwrap();
        node.voices[idx].pos = 50.0;

        node.handle_drop_marker();

        // First marker creates two slices: (0, pos) and (pos, total)
        assert_eq!(node.state.slices.len(), 2);
        assert_eq!(node.state.slices[0], (0, 50));
        assert_eq!(node.state.slices[1], (50, 100));
    }

    #[test]
    fn handle_drop_marker_splits_last_slice() {
        let mut node = SamplerNode::new(4);

        // Pre-populate slices
        node.state.slices.push((0, 100));

        let zone = create_zone(60, 0);
        node.zones.push(zone);
        node.trigger_voice(60, 1.0, 0);

        let idx = node.last_triggered_voice_idx.unwrap();
        node.voices[idx].pos = 40.0;

        node.handle_drop_marker();

        // Should split the last slice at position 40
        assert_eq!(node.state.slices.len(), 2);
        assert_eq!(node.state.slices[0], (0, 40));
        assert_eq!(node.state.slices[1], (40, 100));
    }

    #[test]
    fn test_handle_trigger_pad_large_index_does_not_panic() {
        let mut node = SamplerNode::new(4);
        node.handle_trigger_pad(1000);
        node.handle_trigger_pad(usize::MAX);
    }

    fn load_params(
        note: u8,
        data: Vec<f32>,
        sample_rate: Option<f32>,
        channels: Option<usize>,
    ) -> LoadSampleParams {
        LoadSampleParams {
            note,
            data: Arc::new(data),
            sample_rate,
            channels,
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        }
    }

    #[test]
    fn handle_load_sample_empty_sentinel_removes_zone_and_preserves_slice_player() {
        const EMPTY_NOTE: u8 = 56;
        const FLEX_NOTE: u8 = 36;
        const FLEX_FRAMES: usize = 512;

        let mut node = SamplerNode::new(4);
        node.handle_load_sample(load_params(
            EMPTY_NOTE,
            alloc::vec![0.4_f32; 64],
            Some(44_100.0),
            Some(1),
        ));
        assert_eq!(node.zones.len(), 1);

        // Empty sentinel removes existing zone instead of leaving a zombie empty zone.
        node.handle_load_sample(load_params(EMPTY_NOTE, Vec::new(), None, None));
        assert!(
            node.zones.is_empty(),
            "empty LoadSample sentinel must remove existing zone without leaving zombie empty zone"
        );

        // Empty sentinel on unloaded note must NOT append a zombie zone.
        node.handle_load_sample(load_params(55, Vec::new(), None, None));
        assert!(node.zones.is_empty());

        node.handle_load_sample(load_params(
            FLEX_NOTE,
            alloc::vec![0.75_f32; FLEX_FRAMES],
            Some(44_100.0),
            Some(1),
        ));
        node.handle_message_impl(crate::graph::GraphMessage::SetSlices {
            slices: alloc::vec![(0.0, 0.5), (0.5, 1.0)],
        });
        assert_eq!(node.state.slices, alloc::vec![(0, 256), (256, 512)]);

        node.trigger_voice(37, 1.0, 0);
        assert!(node.voices.iter().any(|v| v.playing && v.note == 37));
    }

    #[test]
    fn handle_load_sample_rejects_invalid_channels_truncated_data_and_bad_rates() {
        let mut node = SamplerNode::new(4);
        node.engine_sample_rate = 48_000.0;

        // channels == Some(0) clears stale zone and rejects insertion.
        node.handle_load_sample(load_params(
            60,
            alloc::vec![0.5_f32; 16],
            Some(44_100.0),
            Some(1),
        ));
        assert_eq!(node.zones.len(), 1);
        node.handle_load_sample(load_params(
            60,
            alloc::vec![0.5_f32; 16],
            Some(44_100.0),
            Some(0),
        ));
        assert!(node.zones.is_empty());

        // u32-overflowing channel count (on 64-bit) / truncated data (< ch) clears stale zone.
        node.handle_load_sample(load_params(
            61,
            alloc::vec![0.5_f32; 16],
            Some(44_100.0),
            Some(2),
        ));
        node.handle_load_sample(load_params(
            61,
            alloc::vec![0.25_f32; 1],
            Some(44_100.0),
            Some(2),
        ));
        assert!(node.zones.is_empty());
        node.handle_load_sample(load_params(
            61,
            alloc::vec![0.5_f32; 16],
            Some(44_100.0),
            Some(1),
        ));
        node.handle_load_sample(load_params(
            61,
            alloc::vec![0.5_f32; 4],
            Some(44_100.0),
            Some(usize::MAX),
        ));
        assert!(node.zones.is_empty());

        // Non-finite / non-positive sample rates fall back to engine_sample_rate.
        for bad_sr in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -44_100.0] {
            node.handle_load_sample(load_params(
                62,
                alloc::vec![0.5_f32; 8],
                Some(bad_sr),
                Some(2),
            ));
            assert_eq!(node.zones.len(), 1);
            assert_eq!(node.zones[0].sample_rate, 48_000.0);
        }

        // Trailing duplicate `(note, layer)` zones are deduplicated on reload.
        node.zones.push(create_zone(62, 0));
        node.zones.push(create_zone(62, 0));
        node.sync_zone_articulations_len();
        assert_eq!(node.zones.len(), 3);
        node.handle_load_sample(load_params(
            62,
            alloc::vec![0.9_f32; 16],
            Some(44_100.0),
            Some(1),
        ));
        assert_eq!(node.zones.len(), 1);
        assert_eq!(node.zone_articulations.len(), 1);
    }

    #[test]
    fn slice_player_and_set_slices_skip_manual_leading_empty_zone() {
        let mut node = SamplerNode::new(4);
        let mut empty_ram = create_zone(56, 0);
        empty_ram.data = SampleData::Ram(Arc::new(Vec::new()));
        empty_ram.note_range = (56, 56);
        node.zones.push(empty_ram);

        let mut valid_ram = create_zone(36, 0);
        valid_ram.data = SampleData::Ram(alloc::sync::Arc::new(alloc::vec![0.5_f32; 400]));
        valid_ram.channels = 2;
        valid_ram.note_range = (36, 36);
        node.zones.push(valid_ram);
        node.sync_zone_articulations_len();

        node.handle_message_impl(crate::graph::GraphMessage::SetSlices {
            slices: alloc::vec![(0.0, 0.5), (0.5, 1.0)],
        });
        assert_eq!(node.state.slices, alloc::vec![(0, 100), (100, 200)]);

        node.trigger_voice(37, 1.0, 0);
        assert!(node.voices.iter().any(|v| v.playing && v.note == 37));

        // Verify Disk streaming zone frame count also works when led by an empty RAM zone.
        let mut disk_node = SamplerNode::new(4);
        let mut empty_front = create_zone(55, 0);
        empty_front.data = SampleData::Ram(Arc::new(Vec::new()));
        disk_node.zones.push(empty_front);
        disk_node.handle_load_streaming_sample(
            40,
            SampleInfo {
                data_offset: 1024,
                data_length: 1600,
                sample_rate: 44_100,
                num_samples: 400,
                channels: 2,
                bit_depth: 16,
                flags: 0,
            },
        );
        disk_node.handle_message_impl(crate::graph::GraphMessage::SetSlices {
            slices: alloc::vec![(0.0, 0.5), (0.5, 1.0)],
        });
        assert_eq!(disk_node.state.slices, alloc::vec![(0, 200), (200, 400)]);
    }
}
