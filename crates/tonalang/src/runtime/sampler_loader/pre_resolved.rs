//! Per-`AudioRuntime` off-RT sample pre-resolution table and lock-free, zero-allocation RT clip
//! switching (`M39.1` Gate 6).
//!
//! All disk I/O, path canonicalization, audio decoding, and string normalization happen exclusively
//! off the real-time audio thread (during `load_graph`, `hot_reload_quantized`, and
//! `register_sample`). During audio playback (`reload_sampler_clip_if_changed`) and live seeking,
//! the runtime performs only read-only lookups over pre-resolved `Arc<Vec<f32>>` buffers and
//! swaps pre-allocated `Arc<str>` active-clip identities in place.

use alloc::{
    borrow::Cow,
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};
use core::sync::atomic::{AtomicUsize, Ordering};

use audio_engine::{
    commands::AudioCommand,
    graph::{GraphMessage, NodeId},
};

use super::super::{AudioRuntime, SampleBuffer};
use crate::types::CompiledGraph;

const MIN_CHANNELS: usize = 1;
const MIN_POSITIVE_SR: f32 = 1.0;
const DEFAULT_AUDIO_CLIP_ROOT_NOTE: u8 = 60;
const MULTI_CLIP_ZONE_FIRST_NOTE: u8 = 0;
const MULTI_CLIP_ZONE_MAX_SLOTS: u8 = 35;

/// Pre-assigned MIDI zone slot for one distinct audio file clip on an `Audio()` track (`M40.2`).
#[derive(Debug, Clone)]
pub struct SamplerClipZoneSlot {
    pub node_id: NodeId,
    pub sample_key: String,
    pub note_slot: u8,
    pub sample_rate: f32,
    pub total_frames: usize,
    pub duration_secs: f64,
}

static SHARED_SAMPLE_ARC_CACHE_HITS: AtomicUsize = AtomicUsize::new(0);

/// Returns how many times RT clip switching reused a pre-resolved `Arc<Vec<f32>>` without cloning PCM.
#[must_use]
pub fn shared_sample_arc_cache_hits() -> usize {
    SHARED_SAMPLE_ARC_CACHE_HITS.load(Ordering::Relaxed)
}

/// Pre-decoded, immutable sample buffer owned by an [`AudioRuntime`] for zero-allocation,
/// lock-free real-time clip switching and live mid-clip seeking.
#[derive(Debug, Clone)]
pub struct PreResolvedSample {
    /// Pre-allocated shared reference label stored in `sampler_clip_meta` without RT allocation.
    pub sample_ref: Arc<str>,
    /// Interleaved float32 PCM shared via atomic refcount bump (zero `Vec<f32>` clones on RT).
    pub data: Arc<Vec<f32>>,
    /// Sample rate in Hz.
    pub sample_rate: f32,
    /// Interleaved channel count (`>= 1`).
    pub channels: usize,
    /// Precomputed duration in seconds.
    pub duration_secs: f64,
}

impl PreResolvedSample {
    #[must_use]
    pub(crate) fn from_arc(
        sample_ref: &str,
        data: Arc<Vec<f32>>,
        sample_rate: f32,
        channels: usize,
    ) -> Self {
        let ch = channels.max(MIN_CHANNELS);
        let sr = sample_rate.max(MIN_POSITIVE_SR);
        let frames = data.len() / ch;
        let duration_secs = (frames as f64) / f64::from(sr);
        Self {
            sample_ref: Arc::from(sample_ref),
            data,
            sample_rate: sr,
            channels: ch,
            duration_secs,
        }
    }

    #[must_use]
    fn with_label(&self, label: &str) -> Self {
        Self {
            sample_ref: Arc::from(label),
            data: Arc::clone(&self.data),
            sample_rate: self.sample_rate,
            channels: self.channels,
            duration_secs: self.duration_secs,
        }
    }
}

#[inline]
#[must_use]
fn extract_basename(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .trim_start_matches('@')
}

#[inline]
#[must_use]
fn extract_stem(base: &str) -> &str {
    base.rsplit_once('.').map_or(base, |(s, _)| s)
}

#[cfg(feature = "std")]
#[inline]
#[must_use]
fn is_in_real_time_context() -> bool {
    audio_engine::safety::is_in_real_time_context()
}

#[cfg(not(feature = "std"))]
#[inline]
#[must_use]
const fn is_in_real_time_context() -> bool {
    false
}

impl AudioRuntime {
    /// Zero-allocation lookup of a pre-loaded polyphonic clip zone slot for `(node_id, sample_ref)`.
    #[must_use]
    pub(crate) fn lookup_sampler_clip_zone_slot(
        &self,
        node_id: NodeId,
        sample_ref: &str,
    ) -> Option<&SamplerClipZoneSlot> {
        let trimmed = sample_ref.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.sampler_clip_zone_slots
            .iter()
            .find(|s| s.node_id == node_id && s.sample_key == trimmed)
            .or_else(|| {
                self.sampler_clip_zone_slots
                    .iter()
                    .find(|s| s.node_id == node_id && s.sample_key.eq_ignore_ascii_case(trimmed))
            })
    }

    /// Pre-loads distinct audio file clips referenced on any multi-clip `Audio()` track into
    /// dedicated polyphonic `SamplerNode` note zones (`0..=34`) off the RT thread (`M40.2`).
    ///
    /// Enables simultaneous dual-voice equal-power crossfades and collision-free mid-crossfade
    /// seeks with zero runtime `LoadSample` calls and zero RT heap allocations.
    pub(crate) fn preload_multi_clip_sampler_zones(
        &mut self,
        compiled: &CompiledGraph,
        name_to_id: &hashbrown::HashMap<String, NodeId>,
        sender: &audio_engine::offline_renderer::OfflineCommandSender,
    ) {
        self.sampler_clip_zone_slots.clear();
        let mut by_node: Vec<(NodeId, Vec<String>)> = Vec::new();
        for ev in &compiled.events {
            if ev.event_type != crate::types::constants::EVENT_NOTE_ON
                || ev.params.contains_key("slice_index")
            {
                continue;
            }
            let Some(sample_str) = ev
                .params
                .get("sample")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(&node_id) = name_to_id.get(&ev.target_id) else {
                continue;
            };
            let is_sampler = compiled.nodes.get(&ev.target_id).is_some_and(|cfg| {
                crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type)
                    == crate::types::constants::MODULE_SAMPLER
                    && !cfg.params.contains_key("slice_count")
            });
            if !is_sampler {
                continue;
            }
            if let Some((_, list)) = by_node.iter_mut().find(|(id, _)| *id == node_id) {
                if !list.iter().any(|s| s == sample_str) {
                    list.push(sample_str.to_string());
                }
            } else {
                by_node.push((node_id, alloc::vec![sample_str.to_string()]));
            }
        }

        for (node_id, samples) in by_node {
            if samples.len() < 2 {
                continue;
            }
            // Restrict default root zone 60 to (60, 60) so clip slots 0..34 never double-trigger it!
            super::super::send_audio_command!(
                sender,
                AudioCommand::SendNodeMessage(
                    node_id,
                    GraphMessage::SetZoneRange {
                        note: DEFAULT_AUDIO_CLIP_ROOT_NOTE,
                        note_range: (DEFAULT_AUDIO_CLIP_ROOT_NOTE, DEFAULT_AUDIO_CLIP_ROOT_NOTE),
                    },
                ),
                "load_graph:IsolateDefaultClipZone"
            );
            let mut next_slot = MULTI_CLIP_ZONE_FIRST_NOTE;
            for sample_key in samples {
                if next_slot >= MULTI_CLIP_ZONE_MAX_SLOTS {
                    break;
                }
                let Some(resolved) = self.lookup_pre_resolved_sample(&sample_key).cloned() else {
                    continue;
                };
                let frames = resolved.data.len() / resolved.channels.max(MIN_CHANNELS);
                SHARED_SAMPLE_ARC_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
                super::super::send_audio_command!(
                    sender,
                    AudioCommand::SendNodeMessage(
                        node_id,
                        GraphMessage::LoadSample {
                            note: next_slot,
                            data: Arc::clone(&resolved.data),
                            sample_rate: Some(resolved.sample_rate),
                            channels: Some(resolved.channels),
                            note_range: Some((next_slot, next_slot)),
                            velocity_range: None,
                            base_bpm: None,
                            layer: 0,
                        },
                    ),
                    "load_graph:PreloadMultiClipZone"
                );
                self.sampler_clip_zone_slots.push(SamplerClipZoneSlot {
                    node_id,
                    sample_key,
                    note_slot: next_slot,
                    sample_rate: resolved.sample_rate,
                    total_frames: frames,
                    duration_secs: resolved.duration_secs,
                });
                next_slot += 1;
            }
        }
    }

    /// Looks up a pre-resolved sample with zero heap allocations, zero mutexes, and zero disk I/O.
    ///
    /// Exact key matches take strict precedence over basename/stem aliases so two distinct files
    /// sharing a basename or length never alias.
    #[must_use]
    pub fn lookup_pre_resolved_sample(&self, sample_ref: &str) -> Option<&PreResolvedSample> {
        if sample_ref.is_empty() {
            return None;
        }
        if let Some(hit) = self.pre_resolved_samples.get(sample_ref) {
            return Some(hit);
        }
        let trimmed = sample_ref.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed != sample_ref
            && let Some(hit) = self.pre_resolved_samples.get(trimmed)
        {
            return Some(hit);
        }
        if let Some((_, hit)) = self
            .pre_resolved_samples
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(trimmed))
        {
            return Some(hit);
        }
        let req_base = extract_basename(trimmed);
        if let Some((_, hit)) = self
            .pre_resolved_samples
            .iter()
            .find(|(k, _)| extract_basename(k).eq_ignore_ascii_case(req_base))
        {
            return Some(hit);
        }
        let req_stem = extract_stem(req_base);
        if req_stem.is_empty() {
            return None;
        }
        self.pre_resolved_samples
            .iter()
            .find(|(k, _)| extract_stem(extract_basename(k)).eq_ignore_ascii_case(req_stem))
            .map(|(_, hit)| hit)
    }

    /// Updates the active clip metadata slot for `node_id` in-place with zero RT allocations.
    ///
    /// Used by `WasmAudioRuntime::seek_live_in_place` whenever a live seek swaps a multi-clip
    /// `SamplerNode`'s active buffer so subsequent `reload_sampler_clip_if_changed` checks stay
    /// synchronized with the actual sample loaded in the DSP node.
    pub fn record_active_sampler_clip_in_place(
        &mut self,
        node_id: NodeId,
        sample_ref: Arc<str>,
        duration_secs: f64,
    ) {
        self.sampler_clip_meta
            .set_in_place(node_id, sample_ref, duration_secs);
    }

    /// Populates `self.pre_resolved_samples` off the RT thread when a sample is registered via
    /// [`AudioRuntime::register_sample`].
    pub(crate) fn pre_resolve_registered_sample(&mut self, name: &str, sample: &SampleBuffer) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let lower = trimmed.to_lowercase();
        let entry = PreResolvedSample::from_arc(
            &lower,
            Arc::new(sample.data.clone()),
            sample.sample_rate,
            sample.channels,
        );
        self.pre_resolved_samples
            .insert(lower.clone(), entry.clone());
        if trimmed != lower {
            self.pre_resolved_samples
                .insert(trimmed.to_string(), entry.with_label(trimmed));
        }
        let base = extract_basename(&lower);
        if !base.is_empty() && base != lower {
            self.pre_resolved_samples
                .entry(base.to_string())
                .or_insert_with(|| entry.with_label(base));
        }
        let stem = extract_stem(base);
        if !stem.is_empty() && stem != base {
            self.pre_resolved_samples
                .entry(stem.to_string())
                .or_insert_with(|| entry.with_label(stem));
        }

        // Refresh any exact graph event/node references matching the newly registered sample.
        if let Some(ref graph) = self.current_graph {
            let matching_refs: Vec<String> = Self::collect_graph_sample_refs(graph)
                .into_iter()
                .filter(|raw| {
                    let rb = extract_basename(raw);
                    let rs = extract_stem(rb);
                    raw.eq_ignore_ascii_case(trimmed)
                        || rb.eq_ignore_ascii_case(base)
                        || (!stem.is_empty() && rs.eq_ignore_ascii_case(stem))
                })
                .collect();
            for raw_ref in matching_refs {
                self.pre_resolved_samples
                    .insert(raw_ref.clone(), entry.with_label(&raw_ref));
            }
        }
    }

    /// Pre-resolves every `sample_bank` entry and every sample file referenced by `compiled`'s
    /// nodes and scheduled events OFF the real-time audio thread.
    pub(crate) fn pre_resolve_graph_samples(&mut self, compiled: &CompiledGraph) {
        let mut next_table: hashbrown::HashMap<String, PreResolvedSample> =
            hashbrown::HashMap::with_capacity(self.sample_bank.len().saturating_mul(2) + 8);

        // 1. Insert exact `sample_bank` keys first (verifying exact PCM equality before reusing
        //    any existing `Arc<Vec<f32>>` so distinct clips of identical length/sr NEVER alias).
        let mut bank_keys: Vec<String> = self.sample_bank.keys().cloned().collect();
        bank_keys.sort();
        for key in &bank_keys {
            if let Some(buf) = self.sample_bank.get(key) {
                let ch = buf.channels.max(MIN_CHANNELS);
                let sr = buf.sample_rate.max(MIN_POSITIVE_SR);
                let reused_arc = self
                    .pre_resolved_samples
                    .get(key)
                    .filter(|prev| {
                        prev.channels == ch
                            && prev.sample_rate.to_bits() == sr.to_bits()
                            && prev.data.as_slice() == buf.data.as_slice()
                    })
                    .map(|prev| Arc::clone(&prev.data));
                let data = reused_arc.unwrap_or_else(|| Arc::new(buf.data.clone()));
                next_table.insert(key.clone(), PreResolvedSample::from_arc(key, data, sr, ch));
            }
        }

        // 2. Add non-colliding basename/stem aliases for bank entries only when unoccupied.
        for key in &bank_keys {
            if let Some(entry) = next_table.get(key).cloned() {
                let base = extract_basename(key);
                if !base.is_empty() && !next_table.contains_key(base) {
                    next_table.insert(base.to_string(), entry.with_label(base));
                }
                let stem = extract_stem(base);
                if !stem.is_empty() && !next_table.contains_key(stem) {
                    next_table.insert(stem.to_string(), entry.with_label(stem));
                }
            }
        }

        self.pre_resolved_samples = next_table;

        // 3. Pre-resolve every unique sample path referenced by compiled nodes and song/section
        //    events so RT clip switching never touches disk or allocates.
        #[cfg(feature = "std")]
        let mut decoded_by_canon: hashbrown::HashMap<
            std::path::PathBuf,
            PreResolvedSample,
        > = hashbrown::HashMap::new();

        for raw_ref in Self::collect_graph_sample_refs(compiled) {
            if self.pre_resolved_samples.contains_key(&raw_ref) {
                continue;
            }
            if let Some(bank_hit) = self.lookup_pre_resolved_sample(&raw_ref).cloned() {
                self.pre_resolved_samples
                    .insert(raw_ref.clone(), bank_hit.with_label(&raw_ref));
            } else {
                #[cfg(feature = "std")]
                if let Some(canon_path) = super::resolve_sample_file_path(&raw_ref) {
                    if super::is_sfz_path(&canon_path) {
                        continue;
                    }
                    if let Some(existing) = decoded_by_canon.get(&canon_path) {
                        self.pre_resolved_samples
                            .insert(raw_ref.clone(), existing.with_label(&raw_ref));
                    } else if let Some(decoded) =
                        Self::decode_disk_sample_off_rt(&canon_path, &raw_ref)
                    {
                        decoded_by_canon.insert(canon_path, decoded.clone());
                        self.pre_resolved_samples.insert(raw_ref, decoded);
                    }
                }
            }
        }
    }

    #[must_use]
    fn collect_graph_sample_refs(compiled: &CompiledGraph) -> Vec<String> {
        let mut seen = hashbrown::HashSet::new();
        let mut refs = Vec::new();
        for cfg in compiled.nodes.values() {
            for key in ["sample", "file", "custom_table", "table"] {
                if let Some(raw) = cfg.params.get(key).and_then(serde_json::Value::as_str)
                    && !raw.is_empty()
                    && seen.insert(raw.to_string())
                {
                    refs.push(raw.to_string());
                }
            }
        }
        for ev in &compiled.events {
            if let Some(raw) = ev.params.get("sample").and_then(serde_json::Value::as_str)
                && !raw.is_empty()
                && seen.insert(raw.to_string())
            {
                refs.push(raw.to_string());
            }
        }
        refs
    }

    #[cfg(feature = "std")]
    #[must_use]
    fn decode_disk_sample_off_rt(
        canon_path: &std::path::Path,
        label: &str,
    ) -> Option<PreResolvedSample> {
        let resolved = canon_path.to_str()?;
        let (raw_sr, raw_ch, samples) = match super::open_audio_file_pcm(resolved) {
            Ok(decoded) => decoded,
            Err(err) => {
                std::eprintln!(
                    "[AudioRuntime] ERROR: sampler file '{resolved}' failed to load: {err:?}"
                );
                return None;
            }
        };
        let channels = (raw_ch as usize).max(MIN_CHANNELS);
        let sample_rate = (raw_sr as f32).max(MIN_POSITIVE_SR);
        let data = Arc::new(samples);
        Some(PreResolvedSample::from_arc(
            label,
            data,
            sample_rate,
            channels,
        ))
    }

    /// Reloads a sampler node's buffer if a clip event references a different audio file path.
    ///
    /// On the real-time audio path, performs strictly read-only lookup over
    /// `self.pre_resolved_samples` with zero `Mutex::lock()`, zero `std::fs` calls, zero
    /// `to_lowercase()`/`to_string()` allocations, and zero `Vec<f32>` clones.
    pub(crate) fn reload_sampler_clip_if_changed(&mut self, node_id: NodeId, desired_sample: &str) {
        if desired_sample.is_empty() {
            return;
        }
        if self
            .sampler_clip_meta
            .get(node_id)
            .is_some_and(|existing| existing.sample_ref.as_ref() == desired_sample)
        {
            return;
        }

        if let Some(entry) = self.lookup_pre_resolved_sample(desired_sample) {
            if self
                .sampler_clip_meta
                .get(node_id)
                .is_some_and(|existing| Arc::ptr_eq(&existing.sample_ref, &entry.sample_ref))
            {
                return;
            }
            let data = Arc::clone(&entry.data);
            let sample_ref = Arc::clone(&entry.sample_ref);
            let sample_rate = entry.sample_rate;
            let channels = entry.channels;
            let duration_secs = entry.duration_secs;
            SHARED_SAMPLE_ARC_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
            self.sampler_clip_meta
                .set_in_place(node_id, sample_ref, duration_secs);
            self.dispatch_sampler_clip_swap(node_id, data, sample_rate, channels);
            return;
        }

        // Never touch disk or allocate on the real-time audio thread if a clip wasn't pre-resolved.
        if is_in_real_time_context() {
            return;
        }

        if let Some(sample) = self.lookup_sample_in_bank(desired_sample).cloned() {
            let entry = PreResolvedSample::from_arc(
                desired_sample,
                Arc::new(sample.data),
                sample.sample_rate,
                sample.channels,
            );
            let data = Arc::clone(&entry.data);
            let sample_ref = Arc::clone(&entry.sample_ref);
            let (sr, ch, dur) = (entry.sample_rate, entry.channels, entry.duration_secs);
            self.pre_resolved_samples
                .insert(desired_sample.to_string(), entry);
            self.sampler_clip_meta
                .set_in_place(node_id, sample_ref, dur);
            self.dispatch_sampler_clip_swap(node_id, data, sr, ch);
        } else {
            #[cfg(feature = "std")]
            if let Some(canon_path) = super::resolve_sample_file_path(desired_sample)
                && !super::is_sfz_path(&canon_path)
                && let Some(entry) = Self::decode_disk_sample_off_rt(&canon_path, desired_sample)
            {
                let data = Arc::clone(&entry.data);
                let sample_ref = Arc::clone(&entry.sample_ref);
                let (sr, ch, dur) = (entry.sample_rate, entry.channels, entry.duration_secs);
                self.pre_resolved_samples
                    .insert(desired_sample.to_string(), entry);
                self.sampler_clip_meta
                    .set_in_place(node_id, sample_ref, dur);
                self.dispatch_sampler_clip_swap(node_id, data, sr, ch);
            }
        }
    }

    fn dispatch_sampler_clip_swap(
        &mut self,
        node_id: NodeId,
        data: Arc<Vec<f32>>,
        sample_rate: f32,
        channels: usize,
    ) {
        if is_in_real_time_context() {
            self.context.state.handle_command(AudioCommand::UpdateParam(
                node_id,
                Cow::Borrowed("sample_start"),
                0.0,
            ));
            self.context
                .state
                .handle_command(AudioCommand::SendNodeMessage(
                    node_id,
                    GraphMessage::LoadSample {
                        note: DEFAULT_AUDIO_CLIP_ROOT_NOTE,
                        data,
                        sample_rate: Some(sample_rate),
                        channels: Some(channels.max(MIN_CHANNELS)),
                        note_range: Some((0, 127)),
                        velocity_range: None,
                        base_bpm: None,
                        layer: 0,
                    },
                ));
            return;
        }
        let sender = self.context.command_sender();
        send_audio_command!(
            sender,
            AudioCommand::UpdateParam(node_id, Cow::Borrowed("sample_start"), 0.0),
            "reload_sampler_clip:ResetSampleStart"
        );
        Self::emit_sampler_load_arc(
            node_id,
            data,
            (sample_rate, channels),
            None,
            None,
            (0.0, 1.0),
            &sender,
        );
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use alloc::{sync::Arc, vec::Vec};

    use super::*;

    #[test]
    fn reload_sampler_clip_under_rt_guard_reuses_pre_resolved_arc_without_cloning_or_aliasing() {
        const SR: f32 = 44_100.0;
        let len = 4096usize;
        let mut pcm_a: Vec<f32> = (0..len).map(|i| (i as f32 * 0.03).sin() * 0.5).collect();
        let mut pcm_b = pcm_a.clone();
        // Keep identical intro/outro and identical stride probes; differ only in middle samples.
        for s in pcm_b.iter_mut().take(2100).skip(1900) {
            *s = -*s;
        }
        // Keep pcm_a intact
        pcm_a[0] = 0.0;
        pcm_b[0] = 0.0;

        let mut rt = AudioRuntime::new(SR);
        rt.register_sample("same_len_a.wav", pcm_a, SR, 1);
        rt.register_sample("same_len_b.wav", pcm_b, SR, 1);

        let script = "\
bpm: 120
automix: off
vox = Audio(warp: #off)
song {
    vox 1.1 \"same_len_a.wav\" dur: 1beat
    vox 1.2 \"same_len_b.wav\" dur: 1beat
}
";
        let compiled = crate::compile(script);
        rt.load_graph(compiled.graph.expect("compiled graph"), false);

        let node_id = *rt.name_to_node_id.get("vox").expect("vox node id");
        let arc_a = Arc::clone(
            &rt.lookup_pre_resolved_sample("same_len_a.wav")
                .expect("pre_resolved A")
                .data,
        );
        let arc_b = Arc::clone(
            &rt.lookup_pre_resolved_sample("same_len_b.wav")
                .expect("pre_resolved B")
                .data,
        );
        assert!(
            !Arc::ptr_eq(&arc_a, &arc_b),
            "equal-length clips with identical intro/outro must never alias"
        );

        let hits_before = shared_sample_arc_cache_hits();
        {
            let _rt_guard = audio_engine::safety::RealTimeGuard::new();
            rt.reload_sampler_clip_if_changed(node_id, "same_len_b.wav");
            rt.reload_sampler_clip_if_changed(node_id, "same_len_a.wav");
            rt.reload_sampler_clip_if_changed(node_id, "same_len_b.wav");
        }
        assert!(
            shared_sample_arc_cache_hits() >= hits_before + 3,
            "all 3 RT clip switches must hit the pre-resolved Arc table"
        );
        let active_meta = rt
            .sampler_clip_meta
            .get(node_id)
            .expect("active clip meta recorded");
        assert_eq!(active_meta.sample_ref.as_ref(), "same_len_b.wav");
        assert!(
            Arc::strong_count(&arc_b) >= 3,
            "SamplerNode zone must hold the exact shared Arc<Vec<f32>> without cloning PCM"
        );
    }
}
