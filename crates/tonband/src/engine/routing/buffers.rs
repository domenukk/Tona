use super::super::{AudioThreadState, DataBatch, DataValue, DenseNodeId, NodeId};

const LARGE_INPUT_CAP_WARN_THRESHOLD: usize = 256;
const DEFAULT_FALLBACK_MIX_FRAMES: usize = 64;
const DEFAULT_SUBBUS_INPUT_PORT: &str = "input";
/// Hard safety rail (`+36 dBFS`) preventing runaway positive-feedback cycles from overflowing `f32`.
const FEEDBACK_SAFETY_CEILING: f32 = 64.0;
/// Subnormal flush floor (`-400 dBFS`) preventing IEEE-754 denormal stalls on WASM32 (no hardware FTZ).
const FEEDBACK_DENORMAL_FLOOR: f32 = 1.0e-20;

#[inline]
fn sanitize_feedback_buffer(buf: &mut crate::graph::AudioBuffer) {
    if !buf.gain.is_finite() {
        buf.gain = 0.0;
    }
    buf.pan = if buf.pan.is_finite() {
        buf.pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    if buf.is_silent() {
        return;
    }
    let mut all_zero = true;
    for sample in buf.as_raw_mut() {
        let s = *sample;
        let clean = if !s.is_finite() || s.abs() < FEEDBACK_DENORMAL_FLOOR {
            0.0
        } else {
            all_zero = false;
            s.clamp(-FEEDBACK_SAFETY_CEILING, FEEDBACK_SAFETY_CEILING)
        };
        *sample = clean;
    }
    if all_zero {
        buf.make_silent();
    }
}

impl AudioThreadState {
    pub(crate) fn restore_ref_counts(&mut self) {
        self.buffer_ref_counts.fill(0);
        for alloc in self.node_allocations.iter().flatten() {
            for input in &alloc.inputs {
                if let crate::engine::types::BufferRef::Audio(idx) = *input
                    && idx < self.buffer_ref_counts.len()
                {
                    self.buffer_ref_counts[idx] += 1;
                }
            }
        }

        // The end-of-block feedback capture reads these buffers, so a regular
        // consumer must never move them out.
        for &idx in &self.feedback_buffer_indices {
            if idx < self.buffer_ref_counts.len() {
                self.buffer_ref_counts[idx] += 1;
            }
        }

        if let Some(master_id) = self.master_output_node
            && let Some(Some(alloc)) = self.node_allocations.get(master_id)
        {
            for out in &alloc.outputs {
                if let crate::engine::types::BufferRef::Audio(idx) = *out
                    && idx < self.buffer_ref_counts.len()
                {
                    self.buffer_ref_counts[idx] += 1;
                }
            }
        }

        // Preserve output buffers for non-master track outputs and hardware output routes
        // so downstream consumers do not prematurely move them before track/hardware routing.
        for &out_node_id in self.track_output_nodes.values() {
            if let Some(dense_id) = self.resolve_dense_id(out_node_id)
                && self.master_output_node != Some(dense_id)
                && let Some(Some(alloc)) = self.node_allocations.get(dense_id)
            {
                for out in &alloc.outputs {
                    if let crate::engine::types::BufferRef::Audio(idx) = *out
                        && idx < self.buffer_ref_counts.len()
                    {
                        self.buffer_ref_counts[idx] += 1;
                    }
                }
            }
        }
        // Preserve explicit pre-fader tap outputs so pre-fader sends and CueMonitorStereo taps
        // read untouched pre-fader audio even when the fader consumes the upstream wire.
        for &pre_node_id in self.track_pre_fader_nodes.values() {
            if let Some(dense_id) = self.resolve_dense_id(pre_node_id)
                && let Some(Some(alloc)) = self.node_allocations.get(dense_id)
            {
                for out in &alloc.outputs {
                    if let crate::engine::types::BufferRef::Audio(idx) = *out
                        && idx < self.buffer_ref_counts.len()
                    {
                        self.buffer_ref_counts[idx] += 1;
                    }
                }
            }
        }
        // Preserve upstream input buffers of faders that host post-FX pre-fader sends so
        // `apply_sends` can tap the exact pre-fader buffer even when the fader is at 0.0 / muted.
        for (track_id, sends) in &self.track_sends {
            for send in sends {
                if !send.post_fader && send.post_fx {
                    let fader_node = send
                        .gain_node_id
                        .or_else(|| self.track_output_nodes.get(track_id).copied());
                    if let Some(fader_id) = fader_node
                        && let Some(fader_dense) = self.resolve_dense_id(fader_id)
                        && let Some(Some(alloc)) = self.node_allocations.get(fader_dense)
                    {
                        for in_ref in &alloc.inputs {
                            if let crate::engine::types::BufferRef::Audio(idx) = *in_ref
                                && idx < self.buffer_ref_counts.len()
                            {
                                self.buffer_ref_counts[idx] += 1;
                            }
                        }
                    }
                }
            }
        }
        // Preserve upstream input buffers of cue-soloed output_matrix tracks as well.
        for route in &self.output_matrix.routes {
            if route.cue_solo
                && let Some(&out_node) = self.track_output_nodes.get(&route.track_id)
                && let Some(out_dense) = self.resolve_dense_id(out_node)
                && let Some(Some(alloc)) = self.node_allocations.get(out_dense)
            {
                for in_ref in &alloc.inputs {
                    if let crate::engine::types::BufferRef::Audio(idx) = *in_ref
                        && idx < self.buffer_ref_counts.len()
                    {
                        self.buffer_ref_counts[idx] += 1;
                    }
                }
            }
        }
        for &hw_node_id in self.hardware_routing.routes.keys() {
            if let Some(dense_id) = self.resolve_dense_id(hw_node_id)
                && let Some(Some(alloc)) = self.node_allocations.get(dense_id)
            {
                for out in &alloc.outputs {
                    if let crate::engine::types::BufferRef::Audio(idx) = *out
                        && idx < self.buffer_ref_counts.len()
                    {
                        self.buffer_ref_counts[idx] += 1;
                    }
                }
            }
        }

        // Preserve modulator source buffers read by `collect_parameter_slices` / parallel tasks.
        for mod_binding in self.node_modulations.iter().flatten().flatten() {
            if let crate::graph::ModulationSource::Port(src_dense, port_idx)
            | crate::graph::ModulationSource::VoicePort(src_dense, port_idx) = mod_binding.source
                && let Some(Some(alloc)) = self.node_allocations.get(src_dense)
                && let Some(&crate::engine::types::BufferRef::Audio(idx)) =
                    alloc.outputs.get(port_idx)
                && idx < self.buffer_ref_counts.len()
            {
                self.buffer_ref_counts[idx] += 1;
            }
        }
        for binding in &self.topology_modulations {
            if let Some(src_dense) = self.resolve_dense_id(binding.source_node)
                && let Some(Some(alloc)) = self.node_allocations.get(src_dense)
                && let Some(&crate::engine::types::BufferRef::Audio(idx)) =
                    alloc.outputs.get(binding.source_port)
                && idx < self.buffer_ref_counts.len()
            {
                self.buffer_ref_counts[idx] += 1;
            }
        }

        for routing in self.track_output_routings.values() {
            if let crate::track::TrackOutputRouting::TargetNode(target_id, target_port) = routing
                && let Some(target_dense_id) = self.resolve_dense_id(*target_id)
                && let Some(Some(def)) = self.node_definitions.get(target_dense_id)
                && let Some(port_idx) = def
                    .inputs
                    .iter()
                    .position(|p| p.name == target_port.as_str())
                && target_dense_id < self.pin_buffer_map_scratch.len()
                && let Some(port_map) = &self.pin_buffer_map_scratch[target_dense_id]
                && let Some(crate::engine::types::BufferRef::Audio(idx)) =
                    port_map.get(&(false, port_idx))
                && *idx < self.buffer_ref_counts.len()
            {
                self.buffer_ref_counts[*idx] += 1;
            }
        }

        if self.topology_crossfade_pos < self.topology_crossfade_total_samples {
            for xfade in &self.active_port_crossfades {
                if let Some(old_buf_idx) = xfade.old_buf_idx
                    && old_buf_idx < self.buffer_ref_counts.len()
                {
                    self.buffer_ref_counts[old_buf_idx] += 1;
                }
            }
            if let Some(old_master_idx) = self.active_master_crossfade_old_buf
                && old_master_idx < self.buffer_ref_counts.len()
            {
                self.buffer_ref_counts[old_master_idx] += 1;
            }
        }
    }

    pub(crate) fn collect_node_inputs(&mut self, dense_id: DenseNodeId) -> DataBatch {
        self.input_refs_scratch.clear();
        if let Some(Some(alloc)) = self.node_allocations.get(dense_id) {
            self.input_refs_scratch.extend_from_slice(&alloc.inputs);
        } else {
            return self.pool.get_data_batch(0);
        }

        let max_ports = self
            .node_definitions
            .get(dense_id)
            .and_then(|o| o.as_ref())
            .map_or(0, |def| def.inputs.len());
        let cap = self.input_refs_scratch.len().max(max_ports);
        if cap >= LARGE_INPUT_CAP_WARN_THRESHOLD {
            if let Some(Some(def)) = self.node_definitions.get(dense_id) {
                crate::logging::debug!(
                    "collect_node_inputs: node '{}' (dense_id={:?}) requested large cap={}",
                    def.name,
                    dense_id,
                    cap
                );
            } else {
                crate::logging::debug!(
                    "collect_node_inputs: node dense_id={dense_id:?} requested large cap={cap}"
                );
            }
        }
        let mut input_batch = self.pool.get_data_batch(cap);

        for i in 0..cap {
            let input = self
                .input_refs_scratch
                .get(i)
                .copied()
                .unwrap_or(crate::engine::types::BufferRef::Empty);
            let value = match input {
                crate::engine::types::BufferRef::Midi(midi_idx) => {
                    self.resolve_midi_input_for_port(dense_id, i, midi_idx)
                }
                other => self.resolve_input_buffer_ref(other),
            };
            input_batch.push(value);
        }

        if self.topology_crossfade_pos < self.topology_crossfade_total_samples
            && !self.active_port_crossfades.is_empty()
        {
            self.apply_port_crossfades_to_batch(dense_id, &mut input_batch);
        }
        input_batch
    }

    /// Resolves a single buffer reference to its `DataValue` for node input collection.
    fn resolve_input_buffer_ref(&mut self, input: crate::engine::types::BufferRef) -> DataValue {
        match input {
            crate::engine::types::BufferRef::Feedback(idx) => {
                if let Some(DataValue::Audio(saved)) = self.feedback_storage.get(&idx) {
                    let mut cloned = saved.clone_with_pool(&mut self.pool);
                    sanitize_feedback_buffer(&mut cloned);
                    DataValue::Audio(cloned)
                } else {
                    DataValue::None
                }
            }
            crate::engine::types::BufferRef::Audio(idx) => self.resolve_audio_input(idx),
            crate::engine::types::BufferRef::Midi(idx) => {
                if let Some(DataValue::Midi(buf)) =
                    self.midi_buffers.get_mut(idx).and_then(|o| o.as_mut())
                {
                    DataValue::Midi(buf.clone_midi_with_pool(&mut self.pool))
                } else {
                    DataValue::None
                }
            }
            crate::engine::types::BufferRef::Control(idx) => {
                if let Some(DataValue::Control(val)) =
                    self.control_vars.get(idx).and_then(|o| o.as_ref())
                {
                    DataValue::Control(*val)
                } else {
                    DataValue::None
                }
            }
            crate::engine::types::BufferRef::Empty => DataValue::None,
        }
    }

    /// Resolves an audio buffer reference, consuming it if ref count is 1 or cloning otherwise.
    pub(crate) fn resolve_audio_input(&mut self, idx: usize) -> DataValue {
        if idx < self.buffer_ref_counts.len() {
            if self.buffer_ref_counts[idx] == 1
                && let Some(val) = self.buffers[idx].take()
            {
                match val {
                    DataValue::Audio(_) | DataValue::Automation(_) => {
                        self.buffer_ref_counts[idx] = self.buffer_ref_counts[idx].saturating_sub(1);
                        return val;
                    }
                    other => {
                        self.buffers[idx] = Some(other);
                    }
                }
            }
            self.buffer_ref_counts[idx] = self.buffer_ref_counts[idx].saturating_sub(1);
        }

        match self.buffers.get(idx).and_then(|o| o.as_ref()) {
            Some(DataValue::Audio(buf)) => DataValue::Audio(buf.clone_with_pool(&mut self.pool)),
            Some(DataValue::Automation(buf)) => {
                DataValue::Automation(buf.clone_with_pool(&mut self.pool))
            }
            Some(_) => DataValue::None,
            None => match self.feedback_storage.get(&idx) {
                Some(DataValue::Audio(saved)) => {
                    let mut cloned = saved.clone_with_pool(&mut self.pool);
                    sanitize_feedback_buffer(&mut cloned);
                    DataValue::Audio(cloned)
                }
                _ => DataValue::None,
            },
        }
    }

    pub(crate) fn handle_tracking_taps(&mut self, dense_id: DenseNodeId, result_batch: &DataBatch) {
        if !self.transport.recording {
            return;
        }
        if let Some(Some(taps)) = self.tracking_taps.get_mut(dense_id) {
            for tap in taps {
                if let Some(Some(def)) = self.node_definitions.get(dense_id)
                    && let Some(idx) = def.pin_index(&tap.port_name)
                    && let Some(DataValue::Audio(buf)) = result_batch.get(idx)
                {
                    let data = buf.as_raw();
                    if let Some(resampler) = &mut tap.resampler {
                        let channels = buf.channels();
                        if channels == 0 || tap.resample_scratch.is_empty() {
                            continue;
                        }
                        resampler.set_channels(channels);
                        let mut remaining_frames = data.len() / channels;
                        let mut in_offset = 0;
                        while remaining_frames > 0 {
                            let (f_in, f_out) =
                                resampler.process(&data[in_offset..], &mut tap.resample_scratch);
                            if f_out > 0 {
                                let elements = (f_out * channels).min(tap.resample_scratch.len());
                                if tap.producer.0.slots() >= elements {
                                    for &s in &tap.resample_scratch[..elements] {
                                        if let Err(_e) = tap.producer.0.push(s) {
                                            crate::logging::warn!(
                                                "Tracking tap ringbuffer full, dropping sample"
                                            );
                                        }
                                    }
                                }
                            }
                            if f_in == 0 {
                                break;
                            }
                            remaining_frames = remaining_frames.saturating_sub(f_in);
                            in_offset += f_in * channels;
                        }
                    } else if tap.producer.0.slots() >= data.len()
                        && let Err(_e) = tap.producer.0.push_entire_slice(data)
                    {
                        crate::logging::warn!("Tracking tap ringbuffer full, dropping slice");
                    }
                }
            }
        }
    }

    pub(crate) fn handle_node_outputs(
        &mut self,
        dense_id: DenseNodeId,
        mut result_batch: DataBatch,
    ) {
        self.handle_tracking_taps(dense_id, &result_batch);

        if let Some(Some(alloc)) = self.node_allocations.get(dense_id)
            && let Some(tid) = alloc.output_track_id
        {
            self.apply_vca_scaling(tid, &mut result_batch);
            self.route_track_output(tid, &result_batch);
        }

        self.dispatch_output_buffers(dense_id, &mut result_batch);
        result_batch.return_to_pool(&mut self.pool);
    }

    /// Routes a track's output audio to the master bus or a target node.
    fn route_track_output(&mut self, tid: usize, result_batch: &DataBatch) {
        let default_routing = crate::track::TrackOutputRouting::MasterBus;
        let routing = self
            .track_output_routings
            .get(&tid)
            .unwrap_or(&default_routing)
            .clone();

        match &routing {
            crate::track::TrackOutputRouting::MasterBus => {
                self.mix_to_master_bus(result_batch);
            }
            crate::track::TrackOutputRouting::TargetNode(target_id, target_port) => {
                self.mix_to_target_node(*target_id, target_port, result_batch);
            }
            crate::track::TrackOutputRouting::SubBus(subbus_id) => {
                if let Some(&target_node) = self.track_first_fx_nodes.get(subbus_id) {
                    self.mix_to_target_node(target_node, DEFAULT_SUBBUS_INPUT_PORT, result_batch);
                } else if let Some(&output_node) = self.track_output_nodes.get(subbus_id) {
                    self.mix_to_target_node(output_node, DEFAULT_SUBBUS_INPUT_PORT, result_batch);
                }
            }
            crate::track::TrackOutputRouting::DirectToDisk(_) => {}
        }
    }

    /// Mixes audio from a result batch into the master resample buffer.
    fn mix_to_master_bus(&mut self, result_batch: &DataBatch) {
        if let Some(ref mut resample_buf) = self.master_resample_buffer {
            for val in result_batch.0.as_vec() {
                if let DataValue::Audio(out_buf) = val {
                    #[cfg(feature = "f64_mixing")]
                    {
                        if let Err(e) = resample_buf.mix_from_f64(out_buf, 1.0) {
                            crate::logging::error!(
                                "[AudioEngine] Mixing error to MasterBus: {e:?}"
                            );
                        }
                    }
                    #[cfg(not(feature = "f64_mixing"))]
                    {
                        if let Err(e) = resample_buf.mix_from(out_buf, 1.0) {
                            crate::logging::error!(
                                "[AudioEngine] Mixing error to MasterBus: {e:?}"
                            );
                        }
                    }
                    break;
                }
            }
        }
    }

    /// Mixes audio from a result batch into a specific target node's input buffer.
    fn mix_to_target_node(
        &mut self,
        target_id: NodeId,
        target_port: &str,
        result_batch: &DataBatch,
    ) {
        if let Some(target_dense_id) = self.resolve_dense_id(target_id)
            && let Some(Some(def)) = self.node_definitions.get(target_dense_id)
            && let Some(port_idx) = def.inputs.iter().position(|p| p.name == target_port)
            && target_dense_id < self.pin_buffer_map_scratch.len()
            && let Some(port_map) = &self.pin_buffer_map_scratch[target_dense_id]
            && let Some(crate::engine::types::BufferRef::Audio(idx)) =
                port_map.get(&(false, port_idx))
        {
            let idx = *idx;
            if self.buffers[idx].is_none() {
                let mut frames = DEFAULT_FALLBACK_MIX_FRAMES;
                for val in result_batch.0.as_vec() {
                    if let DataValue::Audio(out_buf) = val {
                        frames = out_buf.frames();
                        break;
                    }
                }
                let mut new_buf = self.pool.get_audio_buffer(frames, self.hardware_channels);
                new_buf.as_raw_mut().fill(0.0);
                self.buffers[idx] = Some(DataValue::Audio(new_buf));
            }

            if let Some(Some(DataValue::Audio(target_buf))) =
                self.buffers.get_mut(idx).map(|o| o.as_mut())
            {
                for val in result_batch.0.as_vec() {
                    if let DataValue::Audio(out_buf) = val {
                        target_buf.ensure_size(out_buf.frames(), out_buf.channels());
                        #[cfg(feature = "f64_mixing")]
                        {
                            if let Err(e) = target_buf.mix_from_f64(out_buf, 1.0) {
                                crate::logging::error!(
                                    "[AudioEngine] target node mix_from_f64 mismatch: {e:?}"
                                );
                            }
                        }
                        #[cfg(not(feature = "f64_mixing"))]
                        {
                            if let Err(e) = target_buf.mix_from(out_buf, 1.0) {
                                crate::logging::error!(
                                    "[AudioEngine] target node mix_from mismatch: {e:?}"
                                );
                            }
                        }
                        break;
                    }
                }
            }
        }
    }

    /// Dispatches node output values into the appropriate shared buffers.
    fn dispatch_output_buffers(&mut self, dense_id: DenseNodeId, result_batch: &mut DataBatch) {
        let out_count = self
            .node_allocations
            .get(dense_id)
            .and_then(Option::as_ref)
            .map_or(0, |alloc| alloc.outputs.len());
        for i in 0..out_count {
            let Some(out_ref) = self
                .node_allocations
                .get(dense_id)
                .and_then(Option::as_ref)
                .and_then(|alloc| alloc.outputs.get(i))
                .copied()
            else {
                break;
            };
            if let Some(val) = result_batch.get_mut(i) {
                let val_taken = core::mem::replace(val, DataValue::None);
                match out_ref {
                    crate::engine::types::BufferRef::Audio(idx) => {
                        if let Some(old) = self.buffers[idx].replace(val_taken) {
                            old.recycle(&mut self.pool);
                        }
                    }
                    crate::engine::types::BufferRef::Midi(idx) => {
                        let mut val_to_store = val_taken;
                        if self.current_subblock_frames > 0
                            && self.current_subblock_is_final
                            && let DataValue::Midi(mut new_buf) = val_to_store
                        {
                            let sub_u32 = self.current_subblock_frames as u32;
                            if new_buf.as_vec().iter().any(|e| e.timing >= sub_u32) {
                                let vec = new_buf.as_vec_mut();
                                let mut write_idx = 0usize;
                                for read_idx in 0..vec.len() {
                                    let ev = vec[read_idx];
                                    if ev.timing < sub_u32 {
                                        vec[write_idx] = ev;
                                        write_idx += 1;
                                    } else {
                                        self.push_deferred_midi_event(
                                            idx,
                                            crate::events::TimedMidiEvent {
                                                timing: ev.timing - sub_u32,
                                                event: ev.event,
                                            },
                                        );
                                    }
                                }
                                vec.truncate(write_idx);
                            }
                            if new_buf.as_vec().is_empty() {
                                self.pool.return_midi_buffer(new_buf);
                                val_to_store = DataValue::None;
                            } else {
                                val_to_store = DataValue::Midi(new_buf);
                            }
                        }
                        if let Some(DataValue::Midi(existing)) =
                            self.midi_buffers.get_mut(idx).and_then(|o| o.as_mut())
                        {
                            match val_to_store {
                                DataValue::Midi(mut new_buf) => {
                                    existing.as_vec_mut().append(new_buf.as_vec_mut());
                                    Self::insertion_sort_midi_unclamped(existing.as_vec_mut());
                                    self.pool.return_midi_buffer(new_buf);
                                }
                                DataValue::None => {}
                                other => {
                                    if let Some(old) = self.midi_buffers[idx].replace(other) {
                                        old.recycle(&mut self.pool);
                                    }
                                }
                            }
                        } else {
                            match val_to_store {
                                DataValue::None => {}
                                other => {
                                    if let Some(old) = self.midi_buffers[idx].replace(other) {
                                        old.recycle(&mut self.pool);
                                    }
                                }
                            }
                        }
                    }
                    crate::engine::types::BufferRef::Control(idx) => {
                        self.control_vars[idx] = Some(val_taken);
                    }
                    crate::engine::types::BufferRef::Feedback(_)
                    | crate::engine::types::BufferRef::Empty => {
                        val_taken.recycle(&mut self.pool);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::AudioBufferPool;

    #[test]
    fn sanitize_feedback_buffer_preserves_silence_and_clamps_outliers() {
        let mut pool =
            AudioBufferPool::new_with_profile(crate::buffer_pool::BufferPoolProfile::EmbeddedVoice);
        let mut silent = pool.get_audio_buffer(16, 2);
        silent.make_silent();
        silent.gain = f32::NAN;
        silent.pan = 4.0;
        sanitize_feedback_buffer(&mut silent);
        assert!(
            silent.is_silent(),
            "silent feedback buffer must stay silent"
        );
        assert!((silent.gain - 0.0).abs() < f32::EPSILON);
        assert!((silent.pan - 1.0).abs() < f32::EPSILON);

        let mut denorm = pool.get_audio_buffer(16, 1);
        denorm.as_raw_mut().fill(1.0e-25);
        sanitize_feedback_buffer(&mut denorm);
        assert!(
            denorm.is_silent(),
            "all-denormal feedback buffer must be re-marked silent"
        );

        let mut hot = pool.get_audio_buffer(4, 1);
        hot.as_raw_mut()
            .copy_from_slice(&[f32::NAN, 120.0, -90.0, 0.5]);
        sanitize_feedback_buffer(&mut hot);
        assert!(!hot.is_silent());
        assert_eq!(hot.as_raw(), &[0.0, 64.0, -64.0, 0.5]);
    }
}
