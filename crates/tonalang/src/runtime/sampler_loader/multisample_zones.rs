//! Multi-zone `Multisample({ C4: "tone.wav", ... })` key-range partitioning and `Sampler` /
//! `Wavetable` node initialization during `AudioRuntime` graph setup.

use alloc::{
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};

#[cfg(feature = "super-nodes")]
use audio_engine::{commands::AudioCommand, graph::GraphMessage};
use audio_engine::{graph::NodeId, offline_renderer::OfflineCommandSender};

use super::super::{AudioRuntime, types::SamplerClipMeta};
use crate::types::{
    AudioNodeConfig,
    constants::{
        MODULE_AUDIO_CLIP, MODULE_GRANULAR, MODULE_WAVETABLE, PARAM_SAMPLE, PARAM_SLICE_COUNT,
    },
};

const MIDI_MIN_NOTE: u8 = 0;
const MIDI_MAX_NOTE: u8 = 127;
#[cfg(feature = "super-nodes")]
const MIDI_MIDPOINT_DIVISOR: u16 = 2;
#[cfg(feature = "super-nodes")]
const DEFAULT_ZONE_LAYER: u8 = 0;
const MIN_CHANNELS: usize = 1;
const MIN_POSITIVE_SR: f32 = 1.0;
const MIN_SLICE_COUNT_F64: f64 = 1.0;
const DEFAULT_TRIM_START: f64 = 0.0;
const DEFAULT_TRIM_END: f64 = 1.0;
const MAX_TRIM_START: f64 = 0.99;
const MIN_TRIM_SPAN: f64 = 0.01;
const FALLBACK_MONO_CHANNELS: usize = 1;

struct DecodedZoneBuffer {
    root_midi: u8,
    path: String,
    data: Arc<Vec<f32>>,
    sample_rate: f32,
    channels: usize,
}

struct FallbackSamplerLoad<'a> {
    node_id: NodeId,
    sample_ref: Option<&'a str>,
    is_granular: bool,
    effective_slice_count: Option<u64>,
    slice_strategy: &'a SamplerSliceStrategy,
    trim_range: (f64, f64),
}

#[must_use]
fn parse_zone_root_midi(key: &str) -> Option<u8> {
    let trimmed = key.trim().trim_start_matches('#');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return match trimmed.parse::<u8>() {
            Ok(midi_num) if midi_num <= MIDI_MAX_NOTE => Some(midi_num),
            Ok(_) => None,
            Err(err) => {
                tracing::trace!(key = %trimmed, error = %err, "MIDI zone key overflowed u8");
                None
            }
        };
    }
    crate::theory::parse_note(trimmed).map(|info| {
        info.midi
            .round()
            .clamp(f64::from(MIDI_MIN_NOTE), f64::from(MIDI_MAX_NOTE)) as u8
    })
}

#[must_use]
fn extract_zone_path_str(val: &serde_json::Value) -> Option<&str> {
    if let Some(s) = val.as_str() {
        return (!s.trim().is_empty()).then_some(s);
    }
    let obj = val.as_object()?;
    for key in ["sample", "file", "path"] {
        if let Some(s) = obj.get(key).and_then(serde_json::Value::as_str)
            && !s.trim().is_empty()
        {
            return Some(s);
        }
    }
    None
}

#[cfg(feature = "super-nodes")]
#[must_use]
fn partition_zone_note_ranges(roots: &[u8]) -> Vec<(u8, u8)> {
    let count = roots.len();
    let mut ranges = Vec::with_capacity(count);
    for idx in 0..count {
        let low = if idx == 0 {
            MIDI_MIN_NOTE
        } else {
            ((u16::from(roots[idx - 1]) + u16::from(roots[idx])) / MIDI_MIDPOINT_DIVISOR + 1) as u8
        };
        let high = if idx + 1 == count {
            MIDI_MAX_NOTE
        } else {
            ((u16::from(roots[idx]) + u16::from(roots[idx + 1])) / MIDI_MIDPOINT_DIVISOR) as u8
        };
        ranges.push((low, high));
    }
    ranges
}

const CLIP_SLICE_MODE_TRANSIENTS: &str = "transients";
const CLIP_SLICE_MODE_TIMES: &str = "times";
const CLIP_SLICE_MODE_EXPLICIT: &str = "explicit";
const DEFAULT_TRANSIENT_SENSITIVITY: f32 = 0.5;

/// Post-decode PCM slicing strategy extracted from a `Sampler` node's config.
#[derive(Debug, Clone)]
pub(super) enum SamplerSliceStrategy {
    EqualCount(Option<u64>),
    Transients { sensitivity: f32 },
    ExplicitTimesSecs(Vec<f64>),
    ExplicitRatios(Vec<f64>),
}

impl SamplerSliceStrategy {
    #[must_use]
    pub(super) fn from_node_config(
        config: Option<&AudioNodeConfig>,
        effective_slice_count: Option<u64>,
        allow_slicing: bool,
    ) -> Self {
        if !allow_slicing {
            return Self::EqualCount(None);
        }
        let Some(cfg) = config else {
            return Self::EqualCount(effective_slice_count);
        };
        let mode = cfg
            .params
            .get("clip_slice_mode")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if mode.eq_ignore_ascii_case(CLIP_SLICE_MODE_TRANSIENTS) {
            let sensitivity = cfg
                .params
                .get("clip_transient_sensitivity")
                .and_then(serde_json::Value::as_f64)
                .map_or(DEFAULT_TRANSIENT_SENSITIVITY, |s| {
                    (s as f32).clamp(0.0, 1.0)
                });
            return Self::Transients { sensitivity };
        }
        if mode.eq_ignore_ascii_case(CLIP_SLICE_MODE_TIMES)
            && let Some(arr) = cfg
                .params
                .get("clip_slice_times_secs")
                .and_then(serde_json::Value::as_array)
        {
            let times: Vec<f64> = arr
                .iter()
                .filter_map(serde_json::Value::as_f64)
                .filter(|t| t.is_finite() && *t >= 0.0)
                .collect();
            if !times.is_empty() {
                return Self::ExplicitTimesSecs(times);
            }
        }
        if mode.eq_ignore_ascii_case(CLIP_SLICE_MODE_EXPLICIT)
            && let Some(arr) = cfg
                .params
                .get("clip_slice_ratios")
                .and_then(serde_json::Value::as_array)
        {
            let ratios: Vec<f64> = arr
                .iter()
                .filter_map(serde_json::Value::as_f64)
                .filter(|r| r.is_finite() && *r >= 0.0)
                .collect();
            if !ratios.is_empty() {
                return Self::ExplicitRatios(ratios);
            }
        }
        Self::EqualCount(effective_slice_count)
    }

    #[must_use]
    pub(super) fn uses_slice_root_note(&self) -> bool {
        match self {
            Self::EqualCount(c) => c.is_some_and(|n| n >= 1),
            Self::Transients { .. } | Self::ExplicitTimesSecs(_) | Self::ExplicitRatios(_) => true,
        }
    }

    /// Computes concrete `(start_frame, end_frame)` slice pairs from decoded interleaved PCM.
    #[must_use]
    pub(super) fn resolve_frame_slices(
        &self,
        data: &[f32],
        sample_rate: f32,
        channels: usize,
    ) -> Option<Vec<(f32, f32)>> {
        let ch = channels.max(1);
        let frame_count = data.len() / ch;
        if frame_count == 0 {
            return None;
        }
        match self {
            Self::EqualCount(_) => None,
            Self::Transients { sensitivity } => {
                let mono_owned: Vec<f32>;
                let mono: &[f32] = if ch == 1 {
                    data
                } else {
                    let inv_ch = 1.0_f32 / (ch as f32);
                    mono_owned = (0..frame_count)
                        .map(|f| {
                            let base = f * ch;
                            let mut sum = 0.0_f32;
                            for c in 0..ch {
                                if let Some(&s) = data.get(base + c) {
                                    sum += s;
                                }
                            }
                            sum * inv_ch
                        })
                        .collect();
                    mono_owned.as_slice()
                };
                let markers = crate::evaluator::audio_tracks::compute_slice_markers(
                    mono,
                    sample_rate,
                    &crate::evaluator::audio_tracks::SliceSpec::Transients {
                        sensitivity: *sensitivity,
                    },
                );
                let mut starts: Vec<f32> = markers
                    .iter()
                    .map(|m| (m.sample_frame as f32).clamp(0.0, (frame_count - 1) as f32))
                    .collect();
                Some(build_contiguous_slice_pairs(&mut starts, frame_count))
            }
            Self::ExplicitTimesSecs(times) => {
                let sr = f64::from(sample_rate.max(1.0));
                let max_start = frame_count.saturating_sub(1) as f64;
                let mut starts: Vec<f32> = times
                    .iter()
                    .map(|&t| (t * sr).round().clamp(0.0, max_start) as f32)
                    .collect();
                Some(build_contiguous_slice_pairs(&mut starts, frame_count))
            }
            Self::ExplicitRatios(ratios) => {
                let max_start = frame_count.saturating_sub(1) as f64;
                let mut starts: Vec<f32> = ratios
                    .iter()
                    .map(|&r| {
                        (r.clamp(0.0, 1.0) * (frame_count as f64))
                            .round()
                            .clamp(0.0, max_start) as f32
                    })
                    .collect();
                Some(build_contiguous_slice_pairs(&mut starts, frame_count))
            }
        }
    }
}

#[must_use]
fn build_contiguous_slice_pairs(starts: &mut Vec<f32>, frame_count: usize) -> Vec<(f32, f32)> {
    const MIN_FRAME_SEP: f32 = 1.0;
    starts.sort_by(f32::total_cmp);
    starts.dedup_by(|a, b| (*a - *b).abs() < MIN_FRAME_SEP);
    if starts.is_empty() {
        return alloc::vec![(0.0, frame_count as f32)];
    }
    let total_f = frame_count as f32;
    let mut pairs = Vec::with_capacity(starts.len());
    for i in 0..starts.len() {
        let s = starts[i];
        let e = starts.get(i + 1).copied().unwrap_or(total_f);
        if e > s + 0.5 {
            pairs.push((s, e));
        }
    }
    if pairs.is_empty() {
        pairs.push((0.0, total_f));
    }
    pairs
}

impl AudioRuntime {
    #[must_use]
    fn decode_zone_sample(&self, path_str: &str) -> Option<(Arc<Vec<f32>>, f32, usize)> {
        if let Some(sample) = self.lookup_sample_in_bank(path_str) {
            return Some((
                Arc::new(sample.data.clone()),
                sample.sample_rate,
                sample.channels.max(MIN_CHANNELS),
            ));
        }
        #[cfg(feature = "std")]
        {
            let resolved_buf = super::resolve_sample_file_path(path_str);
            let resolved = resolved_buf
                .as_deref()
                .and_then(|p| p.to_str())
                .unwrap_or(path_str);
            match super::open_audio_file_pcm(resolved) {
                Ok((raw_sr, raw_ch, samples)) => {
                    let channels = (raw_ch as usize).max(MIN_CHANNELS);
                    let sample_rate = raw_sr as f32;
                    let data = Arc::new(samples);
                    Some((data, sample_rate, channels))
                }
                Err(err) => {
                    std::eprintln!(
                        "[AudioRuntime] ERROR: multisample zone file '{path_str}' failed to load: {err:?}"
                    );
                    None
                }
            }
        }
        #[cfg(not(feature = "std"))]
        {
            None
        }
    }

    #[cfg(feature = "super-nodes")]
    fn dispatch_multisample_zones(
        &mut self,
        node_id: NodeId,
        decoded: Vec<DecodedZoneBuffer>,
        sender: &OfflineCommandSender,
    ) {
        const MIN_NORM_VELOCITY: f32 = 0.0;
        const MAX_NORM_VELOCITY: f32 = 1.0;

        let roots: Vec<u8> = decoded.iter().map(|z| z.root_midi).collect();
        let ranges = partition_zone_note_ranges(&roots);
        let first_path = decoded.first().map_or_else(String::new, |z| z.path.clone());
        let mut max_dur = 0.0_f64;
        let mut zones = Vec::with_capacity(decoded.len());

        for (zone, &(low, high)) in decoded.into_iter().zip(&ranges) {
            let clean_channels = zone.channels.max(MIN_CHANNELS);
            let clean_sr = zone.sample_rate.max(MIN_POSITIVE_SR);
            let frames = zone.data.len() / clean_channels;
            let dur = (frames as f64) / f64::from(clean_sr);
            max_dur = max_dur.max(dur);
            zones.push(audio_engine::modules::sampler::SampleZone {
                data: audio_engine::modules::sampler::SampleData::Ram(zone.data),
                channels: clean_channels as u32,
                sample_rate: clean_sr,
                root_note: zone.root_midi,
                note_range: (low, high),
                velocity_range: (MIN_NORM_VELOCITY, MAX_NORM_VELOCITY),
                layer: DEFAULT_ZONE_LAYER,
                ..audio_engine::modules::sampler::SampleZone::default()
            });
        }

        send_audio_command!(
            sender,
            AudioCommand::SendNodeMessage(node_id, GraphMessage::LoadSampleZones { zones }),
            "load_graph:LoadMultisampleZones"
        );

        self.sampler_clip_meta.insert(
            node_id,
            SamplerClipMeta {
                sample_ref: Arc::from(first_path.as_str()),
                duration_secs: max_dur,
            },
        );
    }

    #[cfg(not(feature = "super-nodes"))]
    fn dispatch_multisample_zones(
        &mut self,
        node_id: NodeId,
        decoded: Vec<DecodedZoneBuffer>,
        _: &OfflineCommandSender,
    ) {
        let first_path = decoded.first().map_or_else(String::new, |z| z.path.clone());
        let mut max_dur = 0.0_f64;
        for zone in &decoded {
            let clean_channels = zone.channels.max(MIN_CHANNELS);
            let clean_sr = zone.sample_rate.max(MIN_POSITIVE_SR);
            let frames = zone.data.len() / clean_channels;
            max_dur = max_dur.max((frames as f64) / f64::from(clean_sr));
            tracing::warn!(
                node = ?node_id,
                runtime_sr = self.sample_rate,
                root_midi = zone.root_midi,
                path = %zone.path,
                samples = zone.data.len(),
                sample_rate = zone.sample_rate,
                channels = zone.channels,
                "Multisample zone loading requires the `super-nodes` feature in `tonalang`"
            );
        }
        self.sampler_clip_meta.insert(
            node_id,
            SamplerClipMeta {
                sample_ref: Arc::from(first_path.as_str()),
                duration_secs: max_dur,
            },
        );
    }

    fn load_multisample_zones_node(
        &mut self,
        node_id: NodeId,
        zones_obj: &serde_json::Map<String, serde_json::Value>,
        sender: &OfflineCommandSender,
    ) -> bool {
        let mut parsed: Vec<(u8, String, &str)> = Vec::with_capacity(zones_obj.len());
        for (key, val) in zones_obj {
            if let (Some(root_midi), Some(path_str)) =
                (parse_zone_root_midi(key), extract_zone_path_str(val))
            {
                parsed.push((root_midi, key.clone(), path_str));
            }
        }
        if parsed.is_empty() {
            return false;
        }
        parsed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        parsed.dedup_by_key(|entry| entry.0);

        let mut decoded = Vec::with_capacity(parsed.len());
        for &(root_midi, _, path_str) in &parsed {
            if let Some((data, sample_rate, channels)) = self.decode_zone_sample(path_str) {
                decoded.push(DecodedZoneBuffer {
                    root_midi,
                    path: path_str.to_string(),
                    data,
                    sample_rate,
                    channels,
                });
            }
        }

        if decoded.is_empty() {
            for &(root_midi, _, path_str) in &parsed {
                let pcm =
                    Self::synthesize_builtin_sample_pcm(Some(path_str), self.sample_rate, None);
                decoded.push(DecodedZoneBuffer {
                    root_midi,
                    path: path_str.to_string(),
                    data: Arc::new(pcm),
                    sample_rate: self.sample_rate,
                    channels: FALLBACK_MONO_CHANNELS,
                });
            }
        }

        self.dispatch_multisample_zones(node_id, decoded, sender);
        true
    }

    /// Loads sample data and slice boundaries for a `Sampler` or `Wavetable` node during graph setup.
    pub(in crate::runtime) fn load_sampler_or_wavetable_node(
        &mut self,
        node_id: NodeId,
        module_type: &str,
        config: Option<&AudioNodeConfig>,
        sender: &OfflineCommandSender,
    ) {
        let is_wavetable = module_type == MODULE_WAVETABLE;
        if !is_wavetable
            && let Some(zones_obj) = config
                .and_then(|cfg| cfg.params.get("zones"))
                .and_then(serde_json::Value::as_object)
            && !zones_obj.is_empty()
            && self.load_multisample_zones_node(node_id, zones_obj, sender)
        {
            return;
        }

        let sample_ref = config
            .and_then(|cfg| {
                cfg.params
                    .get(PARAM_SAMPLE)
                    .or_else(|| cfg.params.get("custom_table"))
                    .or_else(|| cfg.params.get("table"))
            })
            .and_then(serde_json::Value::as_str);
        let slice_count = config
            .and_then(|cfg| {
                cfg.params
                    .get(PARAM_SLICE_COUNT)
                    .or_else(|| cfg.params.get("slices"))
            })
            .and_then(|v| {
                v.as_u64().or_else(|| {
                    v.as_f64()
                        .filter(|&f| f >= MIN_SLICE_COUNT_F64 && f.is_finite())
                        .map(|f| f.round() as u64)
                })
            });
        let start_ratio = config
            .and_then(|cfg| {
                cfg.params
                    .get("start_ratio")
                    .or_else(|| cfg.params.get("start"))
            })
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(DEFAULT_TRIM_START)
            .clamp(DEFAULT_TRIM_START, MAX_TRIM_START);
        let end_ratio = config
            .and_then(|cfg| {
                cfg.params
                    .get("end_ratio")
                    .or_else(|| cfg.params.get("end"))
            })
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(DEFAULT_TRIM_END)
            .clamp(start_ratio + MIN_TRIM_SPAN, DEFAULT_TRIM_END);
        let trim_range = (start_ratio, end_ratio);

        let is_granular = module_type == MODULE_GRANULAR;
        let is_audio_clip = module_type == MODULE_AUDIO_CLIP;
        let allow_slicing = !(is_wavetable || is_granular || is_audio_clip);
        let effective_slice_count = if allow_slicing { slice_count } else { None };
        let slice_strategy =
            SamplerSliceStrategy::from_node_config(config, effective_slice_count, allow_slicing);

        self.load_single_sampler_buffer(
            node_id,
            sample_ref,
            (is_wavetable, is_granular, is_audio_clip),
            &slice_strategy,
            trim_range,
            sender,
        );
    }

    fn load_single_sampler_buffer(
        &mut self,
        node_id: NodeId,
        sample_ref: Option<&str>,
        (is_wavetable, is_granular, is_audio_clip): (bool, bool, bool),
        slice_strategy: &SamplerSliceStrategy,
        trim_range: (f64, f64),
        sender: &OfflineCommandSender,
    ) {
        if let Some(req) = sample_ref
            && let Some(entry) = self.lookup_pre_resolved_sample(req)
        {
            let data = Arc::clone(&entry.data);
            let shared_ref = Arc::clone(&entry.sample_ref);
            let sample_rate = entry.sample_rate;
            let channels = entry.channels;
            let dur = entry.duration_secs;
            let bank_slices = if is_wavetable || is_granular || is_audio_clip {
                None
            } else {
                self.lookup_sample_in_bank(req).map(|s| s.slices.as_slice())
            };
            Self::emit_sampler_load_arc_with_strategy(
                node_id,
                data,
                (sample_rate, channels),
                slice_strategy,
                bank_slices,
                trim_range,
                sender,
            );
            self.sampler_clip_meta.insert(
                node_id,
                SamplerClipMeta {
                    sample_ref: shared_ref,
                    duration_secs: dur,
                },
            );
            return;
        }

        if let Some(sample) = sample_ref.and_then(|r| self.lookup_sample_in_bank(r)) {
            let explicit_slices = if is_wavetable || is_granular || is_audio_clip {
                None
            } else {
                Some(sample.slices.as_slice())
            };
            let ch = sample.channels.max(MIN_CHANNELS);
            let dur = (sample.data.len() / ch) as f64
                / f64::from(sample.sample_rate.max(MIN_POSITIVE_SR));
            Self::emit_sampler_load_arc_with_strategy(
                node_id,
                Arc::new(sample.data.clone()),
                (sample.sample_rate, sample.channels),
                slice_strategy,
                explicit_slices,
                trim_range,
                sender,
            );
            self.sampler_clip_meta.insert(
                node_id,
                SamplerClipMeta {
                    sample_ref: Arc::from(sample_ref.unwrap_or("")),
                    duration_secs: dur,
                },
            );
            return;
        }

        #[cfg(feature = "std")]
        let loaded_dur = sample_ref.and_then(|path| {
            Self::load_sampler_from_file_with_strategy(
                node_id,
                path,
                slice_strategy,
                trim_range,
                sender,
            )
        });
        #[cfg(not(feature = "std"))]
        let loaded_dur: Option<f64> = None;

        if let Some(dur) = loaded_dur {
            self.sampler_clip_meta.insert(
                node_id,
                SamplerClipMeta {
                    sample_ref: Arc::from(sample_ref.unwrap_or("")),
                    duration_secs: dur,
                },
            );
        } else if !is_wavetable {
            let effective_slice_count = match slice_strategy {
                SamplerSliceStrategy::EqualCount(c) => *c,
                _ => None,
            };
            let fallback = FallbackSamplerLoad {
                node_id,
                sample_ref,
                is_granular,
                effective_slice_count,
                slice_strategy,
                trim_range,
            };
            self.load_unnamed_or_synthetic_fallback(&fallback, sender);
        }
    }

    fn load_unnamed_or_synthetic_fallback(
        &mut self,
        request: &FallbackSamplerLoad<'_>,
        sender: &OfflineCommandSender,
    ) {
        let unnamed_bank = if request.sample_ref.is_none() && self.sample_bank.len() == 1 {
            self.sample_bank.values().next()
        } else {
            None
        };
        if let Some(sample) = unnamed_bank {
            let explicit_slices = (!request.is_granular).then_some(sample.slices.as_slice());
            let ch = sample.channels.max(MIN_CHANNELS);
            let dur = (sample.data.len() / ch) as f64
                / f64::from(sample.sample_rate.max(MIN_POSITIVE_SR));
            Self::emit_sampler_load_arc_with_strategy(
                request.node_id,
                Arc::new(sample.data.clone()),
                (sample.sample_rate, sample.channels),
                request.slice_strategy,
                explicit_slices,
                request.trim_range,
                sender,
            );
            self.sampler_clip_meta.insert(
                request.node_id,
                SamplerClipMeta {
                    sample_ref: Arc::from(""),
                    duration_secs: dur,
                },
            );
        } else {
            let fallback_pcm = Self::synthesize_builtin_sample_pcm(
                request.sample_ref,
                self.sample_rate,
                request.effective_slice_count,
            );
            let dur =
                (fallback_pcm.len() as f64) / f64::from(self.sample_rate.max(MIN_POSITIVE_SR));
            Self::emit_sampler_load_arc_with_strategy(
                request.node_id,
                Arc::new(fallback_pcm),
                (self.sample_rate, FALLBACK_MONO_CHANNELS),
                request.slice_strategy,
                None,
                request.trim_range,
                sender,
            );
            self.sampler_clip_meta.insert(
                request.node_id,
                SamplerClipMeta {
                    sample_ref: Arc::from(request.sample_ref.unwrap_or("")),
                    duration_secs: dur,
                },
            );
        }
    }
}
