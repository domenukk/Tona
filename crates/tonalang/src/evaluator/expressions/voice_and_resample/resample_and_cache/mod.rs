//! In-script audio resampling (`resample(...)` and piped `source > Sample(...)` / `source > resample(...)`)
//! with content-addressed disk/RAM caching.

mod notes_schedule;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};

use crate::{
    evaluator::{
        Environment, Evaluator,
        constants::{
            MODULE_SAMPLER, NODE_MASTER, NODE_OUT, PARAM_DECAY, PARAM_DURATION_BEATS,
            PARAM_RELEASE, PARAM_SAMPLE, PARAM_SUSTAIN, PARAM_TYPE,
        },
        routing_graph,
        values::RuntimeValue,
    },
    types::{AudioConnection, AudioNodeConfig, Expression},
};

const MIN_NON_SILENT_PEAK: f32 = 1.0e-6;
const MIN_PRESERVED_PREROLL_SECS: f64 = 1.0e-6;
const RESAMPLE_CACHE_SR: u32 = 44_100;
const RESAMPLE_CACHE_SR_F32: f32 = RESAMPLE_CACHE_SR as f32;
const RESAMPLE_CACHE_CHANNELS: u16 = 2;
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;
const RESAMPLE_CACHE_SCHEMA_TAG: &[u8] = b"resample_v3_framed_float32_atomic";
const HASH_FIELD_SEP: u8 = 0xff;
const HASH_NONE_TAG: u8 = 0x00;
const HASH_SOME_TAG: u8 = 0x01;

#[cfg(feature = "std")]
const MAX_RESAMPLE_PCM_CACHE_ENTRIES: usize = 64;

#[cfg(feature = "std")]
static RESAMPLE_PCM_CACHE: std::sync::OnceLock<
    std::sync::Mutex<hashbrown::HashMap<u64, Vec<f32>>>,
> = std::sync::OnceLock::new();

impl Evaluator {
    /// Evaluates `resample(target, dur, ...)` (and `async_resample(...)`) to bounce any
    /// track, inline synth/voice/effect chain, section, or the master bus (`out` / `master`)
    /// into a cached stereo `SampleBuffer` and return a playable `Sampler` node reference.
    pub(crate) fn eval_builtin_resample(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let nodes_before: HashSet<String> = self.nodes.keys().cloned().collect();

        let track_target: Option<String> = if let Some(arg) = args.first() {
            match self.eval_expression(arg, env) {
                RuntimeValue::NodeRef(id) => Some(id),
                RuntimeValue::Str(s) if !s.is_empty() => Some(s),
                _ => match arg {
                    Expression::Identifier { name, .. } => Some(name.to_string()),
                    _ => None,
                },
            }
        } else if let Some(named) = named_args {
            named
                .get("track")
                .or_else(|| named.get("source"))
                .or_else(|| named.get("target"))
                .and_then(|e| match self.eval_expression(e, env) {
                    RuntimeValue::NodeRef(id) => Some(id),
                    RuntimeValue::Str(s) if !s.is_empty() => Some(s),
                    _ => match e {
                        Expression::Identifier { name, .. } => Some(name.to_string()),
                        _ => None,
                    },
                })
        } else {
            None
        };

        let inline_temp_nodes: Vec<String> = self
            .nodes
            .keys()
            .filter(|k| !nodes_before.contains(*k))
            .cloned()
            .collect();

        let is_master_target = track_target.as_deref().is_none_or(|t| {
            t.eq_ignore_ascii_case(NODE_OUT)
                || t.eq_ignore_ascii_case(NODE_MASTER)
                || crate::types::constants::is_terminal_node(t)
        });
        let effective_target = if is_master_target {
            None
        } else {
            track_target.as_deref()
        };

        let section_tag: Option<String> = named_args
            .and_then(|n| n.get("section"))
            .or_else(|| args.get(2))
            .and_then(|e| {
                let s = match self.eval_expression(e, env) {
                    RuntimeValue::Str(s) => s,
                    _ => match e {
                        Expression::Identifier { name, .. } => name.to_string(),
                        _ => String::new(),
                    },
                };
                let clean = s
                    .trim_start_matches('#')
                    .trim_start_matches(':')
                    .to_string();
                if clean.is_empty() { None } else { Some(clean) }
            });

        let start_beat_offset = named_args
            .and_then(|n| {
                n.get("from")
                    .or_else(|| n.get("start"))
                    .or_else(|| n.get("at"))
            })
            .map_or(0.0, |e| self.eval_timing_expr_to_beats(e, env).max(0.0));

        let dur_beats = if let Some(dur_expr) =
            named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
        {
            self.eval_timing_expr_to_beats(dur_expr, env)
        } else if let Some(bars_expr) = named_args.and_then(|n| n.get("bars")) {
            self.eval_expression(bars_expr, env).as_f64() * self.beats_per_bar
        } else if let Some(dur_expr) = args.get(1) {
            self.eval_timing_expr_to_beats(dur_expr, env)
        } else if let Some(ref tag) = section_tag
            && let Some((_, &(_, sec_dur))) = self
                .recorded_sections
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(tag))
        {
            sec_dur
        } else {
            4.0 * self.beats_per_bar
        };
        let dur_beats = if dur_beats > 0.0 {
            dur_beats
        } else {
            4.0 * self.beats_per_bar
        };

        let tail_seconds = named_args.and_then(|n| n.get("tail")).map_or(0.0, |e| {
            self.eval_duration_to_seconds(e, env).clamp(0.0, 10.0)
        });

        let bounce_target: Option<String> = effective_target
            .map(|tgt| routing_graph::find_chain_tail(tgt, &self.nodes, &self.connections));
        let mut target_graph = self.build_compiled_graph_for_target(effective_target);
        self.ensure_graph_voice_samples_materialized(&mut target_graph);

        let window_start = if let Some(ref tag) = section_tag
            && let Some((_, &(sec_start, _))) = self
                .recorded_sections
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(tag))
        {
            sec_start + start_beat_offset
        } else {
            start_beat_offset
        };

        if window_start > 0.0 || section_tag.is_some() {
            let window_end = window_start + dur_beats;
            let mut latest_phrase_by_target: HashMap<String, f64> = HashMap::new();
            for e in &target_graph.events {
                if e.event_type == "load_voice_phrase" && e.time_in_beats <= window_start + 1e-6 {
                    let entry = latest_phrase_by_target
                        .entry(e.target_id.clone())
                        .or_insert(e.time_in_beats);
                    if e.time_in_beats > *entry {
                        *entry = e.time_in_beats;
                    }
                }
            }
            let sec_per_beat = 60.0 / target_graph.bpm.max(1.0);
            let mut voice_trim_updates: Vec<(String, String, f64)> = Vec::new();
            target_graph.events.retain_mut(|e| {
                if e.event_type == "load_voice_phrase"
                    && e.time_in_beats <= window_start + 1e-6
                    && latest_phrase_by_target
                        .get(&e.target_id)
                        .is_some_and(|&t| (e.time_in_beats - t).abs() < 1e-6)
                {
                    let orig_beat = e.time_in_beats;
                    let skip_secs = (window_start - orig_beat).max(0.0) * sec_per_beat;
                    e.time_in_beats = 0.0;
                    let preroll_key = crate::evaluator::harmony_and_lyrics::phrase_render::PARAM_VOICE_PREROLL_SECS;
                    if let Some(old_preroll) = e
                        .params
                        .get(preroll_key)
                        .and_then(serde_json::Value::as_f64)
                    {
                        let rem_preroll = (old_preroll - skip_secs).max(0.0);
                        if rem_preroll > MIN_PRESERVED_PREROLL_SECS {
                            e.params.insert(
                                preroll_key.to_string(),
                                serde_json::Value::from(rem_preroll),
                            );
                        } else {
                            e.params.remove(preroll_key);
                        }
                    }
                    if orig_beat < window_start - 1.0e-6
                        && let Some(old_sample) = e
                            .params
                            .get(PARAM_SAMPLE)
                            .and_then(serde_json::Value::as_str)
                            .map(String::from)
                    {
                        let trimmed_key =
                            format!("{old_sample}_wtrim_{:016x}", window_start.to_bits());
                        e.params.insert(
                            PARAM_SAMPLE.to_string(),
                            serde_json::Value::from(trimmed_key.as_str()),
                        );
                        if let Some(old_dur) = e
                            .params
                            .get("voice_duration_secs")
                            .and_then(serde_json::Value::as_f64)
                        {
                            let new_dur = (old_dur - skip_secs).max(0.05);
                            e.params.insert(
                                "voice_duration_secs".to_string(),
                                serde_json::Value::from(new_dur),
                            );
                        }
                        voice_trim_updates.push((e.target_id.clone(), old_sample, skip_secs));
                    }
                    return true;
                }
                let ev_dur = e
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .or_else(|| e.params.get("duration"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                if e.time_in_beats >= window_start && e.time_in_beats < window_end {
                    e.time_in_beats -= window_start;
                    if let Some(sb) = e
                        .params
                        .get("start_beat")
                        .and_then(serde_json::Value::as_f64)
                    {
                        e.params.insert(
                            "start_beat".to_string(),
                            serde_json::Value::from((sb - window_start).max(0.0)),
                        );
                    }
                    if let Some(eb) = e.params.get("end_beat").and_then(serde_json::Value::as_f64) {
                        e.params.insert(
                            "end_beat".to_string(),
                            serde_json::Value::from((eb - window_start).max(0.0)),
                        );
                    }
                    true
                } else if e.time_in_beats < window_start && e.time_in_beats + ev_dur > window_start
                {
                    let elapsed = window_start - e.time_in_beats;
                    let remaining = (ev_dur - elapsed).max(0.05);
                    e.time_in_beats = 0.0;
                    if e.params.contains_key(PARAM_DURATION_BEATS) {
                        e.params.insert(
                            PARAM_DURATION_BEATS.to_string(),
                            serde_json::Value::from(remaining),
                        );
                    }
                    if e.params.contains_key("duration") {
                        e.params
                            .insert("duration".to_string(), serde_json::Value::from(remaining));
                    }
                    if e.params.contains_key("start_beat") {
                        e.params
                            .insert("start_beat".to_string(), serde_json::Value::from(0.0));
                    }
                    if e.params.contains_key("end_beat") {
                        e.params
                            .insert("end_beat".to_string(), serde_json::Value::from(remaining));
                    }
                    true
                } else {
                    false
                }
            });
            for (target_id, old_sample, skip_secs) in voice_trim_updates {
                let trimmed_key = format!("{old_sample}_wtrim_{:016x}", window_start.to_bits());
                if let Some(orig_sb) = target_graph.sample_buffers.get(&old_sample).cloned() {
                    let ch = orig_sb.channels.max(1);
                    let sr = f64::from(orig_sb.sample_rate.max(1.0));
                    let total_frames = orig_sb.data.len() / ch;
                    let skip_frames =
                        (libm::round(skip_secs * sr).max(0.0) as usize).min(total_frames);
                    let trimmed_data = orig_sb.data[skip_frames * ch..].to_vec();
                    target_graph.sample_buffers.insert(
                        trimmed_key.clone(),
                        crate::runtime::SampleBuffer {
                            data: trimmed_data,
                            sample_rate: orig_sb.sample_rate,
                            channels: orig_sb.channels,
                            slices: Vec::new(),
                        },
                    );
                    if let Some(node) = target_graph.nodes.get_mut(&target_id) {
                        node.params.insert(
                            PARAM_SAMPLE.to_string(),
                            serde_json::Value::from(trimmed_key),
                        );
                    }
                }
            }
        }

        let has_explicit_trigger_arg = named_args.is_some_and(|n| {
            n.contains_key("chord")
                || n.contains_key("notes")
                || n.contains_key("melody")
                || n.contains_key("pattern")
                || n.contains_key("note")
        });
        let section_was_recorded = section_tag.as_ref().is_some_and(|tag| {
            self.recorded_sections
                .keys()
                .any(|k| k.eq_ignore_ascii_case(tag))
        });
        if let Some(tgt) = effective_target
            && (!section_was_recorded || has_explicit_trigger_arg)
        {
            let root_gen = routing_graph::find_root_generator(
                tgt,
                &target_graph.nodes,
                &target_graph.connections,
            );
            self.inject_resample_trigger_events(
                &mut target_graph,
                tgt,
                &root_gen,
                dur_beats,
                named_args,
                env,
            );
            self.inject_idle_aux_carrier_triggers(&mut target_graph, dur_beats, named_args, env);
            self.ensure_graph_voice_samples_materialized(&mut target_graph);
        }

        let dur_seconds = dur_beats * (60.0 / self.bpm.max(1.0)) + tail_seconds;
        let normalize = named_args.and_then(|n| n.get("normalize")).is_none_or(|e| {
            let v = self.eval_expression(e, env);
            match v {
                RuntimeValue::Bool(b) => b,
                RuntimeValue::Number(num) => num > 0.0,
                _ => true,
            }
        });

        let has_scheduled_triggers = !target_graph.events.is_empty();
        let cache_hash = Self::compute_resample_graph_hash(
            &target_graph,
            bounce_target.as_deref(),
            dur_seconds,
            normalize,
        );
        let valid_cached = Self::load_cached_resample_pcm(cache_hash).filter(|pcm| {
            !has_scheduled_triggers || pcm.iter().any(|s| s.abs() > MIN_NON_SILENT_PEAK)
        });
        let data = if let Some(cached_pcm) = valid_cached {
            cached_pcm
        } else {
            let mut runtime = crate::runtime::AudioRuntime::new(RESAMPLE_CACHE_SR_F32);
            runtime.bpm = self.bpm;
            runtime.load_graph(target_graph, false);
            let (left, right) =
                runtime.render_offline_target(dur_seconds as f32, bounce_target.as_deref());

            let num_frames = left.len().min(right.len());
            let mut rendered = Vec::with_capacity(num_frames * 2);
            let mut peak = 0.0f32;
            for i in 0..num_frames {
                let l = left[i];
                let r = right[i];
                peak = peak.max(l.abs()).max(r.abs());
                rendered.push(l);
                rendered.push(r);
            }
            if normalize && peak > 1e-5 && !(0.25..=0.98).contains(&peak) {
                let scale = 0.89 / peak;
                for sample in &mut rendered {
                    *sample = (*sample * scale).clamp(-1.0, 1.0);
                }
            }
            if !has_scheduled_triggers || peak > MIN_NON_SILENT_PEAK {
                Self::store_cached_resample_pcm(cache_hash, &rendered);
            }
            rendered
        };

        if !inline_temp_nodes.is_empty() {
            self.connections.retain(|c| {
                !(inline_temp_nodes.contains(&c.source_id)
                    && crate::types::constants::is_terminal_node(&c.target_id))
            });
            for temp_id in &inline_temp_nodes {
                self.nodes.remove(temp_id);
                self.connections
                    .retain(|c| c.source_id != *temp_id && c.target_id != *temp_id);
            }
        }

        let sample_buf = crate::runtime::SampleBuffer {
            data,
            sample_rate: RESAMPLE_CACHE_SR_F32,
            channels: usize::from(RESAMPLE_CACHE_CHANNELS),
            slices: Vec::new(),
        };

        let sample_id = format!("resample_{}", self.inline_counter);
        self.inline_counter += 1;
        let resample_name = format!("@resample/{sample_id}_{cache_hash:016x}");
        self.sample_buffers
            .insert(resample_name.clone(), sample_buf.clone());
        self.sample_buffers
            .insert(format!("@resample/{sample_id}"), sample_buf.clone());
        self.sample_buffers.insert(sample_id.clone(), sample_buf);

        let mut params = HashMap::new();
        params.insert(
            PARAM_SAMPLE.to_string(),
            serde_json::Value::from(resample_name),
        );
        params.insert(
            PARAM_TYPE.to_string(),
            serde_json::Value::from(PARAM_SAMPLE),
        );
        params.insert(
            PARAM_DECAY.to_string(),
            serde_json::Value::from((dur_seconds + 2.0).max(6.0)),
        );
        params.insert(PARAM_SUSTAIN.to_string(), serde_json::Value::from(1.0));
        params.insert(PARAM_RELEASE.to_string(), serde_json::Value::from(0.05));
        params.insert(
            "sample_duration_beats".to_string(),
            serde_json::Value::from(dur_beats),
        );
        if let Some(sc_expr) =
            named_args.and_then(|n| n.get("slices").or_else(|| n.get("slice_count")))
        {
            let sc = self.eval_expression(sc_expr, env).as_f64().round().max(1.0) as usize;
            params.insert(
                crate::types::constants::PARAM_SLICE_COUNT.to_string(),
                serde_json::Value::from(sc),
            );
        }
        self.nodes.insert(
            sample_id.clone(),
            AudioNodeConfig {
                id: sample_id.clone(),
                module_type: MODULE_SAMPLER.to_string(),
                params,
            },
        );
        self.connections
            .push(AudioConnection::audio(&sample_id, NODE_OUT));
        RuntimeValue::NodeRef(sample_id)
    }

    /// Returns `true` when `callee(args, named_args)` on the right-hand side of `>` is a
    /// `resample(...)` call or a `Sample(...)` sink that bounces the upstream piped signal.
    #[must_use]
    pub(crate) fn is_piped_resample_or_sample_sink(
        callee: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
    ) -> bool {
        let lower = callee.to_ascii_lowercase();
        if matches!(lower.as_str(), "resample" | "async_resample") {
            return true;
        }
        if matches!(lower.as_str(), "sample" | "sampler") {
            let first_is_path = matches!(args.first(), Some(Expression::StringLiteral { .. }));
            let has_resample_kwargs = named_args.is_some_and(|n| {
                n.contains_key("bars")
                    || n.contains_key("dur")
                    || n.contains_key("duration")
                    || n.contains_key("slices")
                    || n.contains_key("slice_count")
                    || n.contains_key("chord")
                    || n.contains_key("notes")
            });
            return !first_is_path
                && (args.is_empty()
                    || has_resample_kwargs
                    || matches!(args.first(), Some(Expression::NumberLiteral { .. })));
        }
        false
    }

    /// Evaluates `source > resample(1bar, slices: 8)` or `source > Sample(bars: 1, slices: 8)`,
    /// bouncing `src_id` into a cached stereo `SampleBuffer`, cleaning up any temporary inline
    /// nodes created in the pipe expression, and returning the resulting playable `Sampler` node.
    pub(crate) fn eval_piped_resample_sink(
        &mut self,
        src_id: &str,
        nodes_before: &HashSet<String>,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let src_expr = Expression::Identifier {
            name: crate::types::CompactIdent::new(src_id),
            loc: crate::types::SourceLocation::default(),
        };
        let mut combined_args = Vec::with_capacity(args.len() + 1);
        combined_args.push(src_expr);
        combined_args.extend_from_slice(args);
        let res = self.eval_builtin_resample(&combined_args, named_args, env);
        let res_id = match &res {
            RuntimeValue::NodeRef(id) => id.as_str(),
            _ => "",
        };
        let temp_nodes: Vec<String> = self
            .nodes
            .keys()
            .filter(|k| !nodes_before.contains(*k) && k.as_str() != res_id)
            .cloned()
            .collect();
        for temp_id in temp_nodes {
            self.nodes.remove(&temp_id);
            self.connections
                .retain(|c| c.source_id != temp_id && c.target_id != temp_id);
        }
        res
    }

    fn collect_json_sample_refs<'a>(
        val: &'a serde_json::Value,
        sample_buffers: &'a HashMap<String, crate::runtime::SampleBuffer>,
        lower_to_key: &HashMap<String, &'a str>,
        out: &mut HashSet<&'a str>,
    ) {
        match val {
            serde_json::Value::String(s) => {
                if let Some((k, _)) = sample_buffers.get_key_value(s.as_str()) {
                    out.insert(k.as_str());
                } else if let Some(&orig_k) = lower_to_key.get(&s.to_ascii_lowercase()) {
                    out.insert(orig_k);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    Self::collect_json_sample_refs(item, sample_buffers, lower_to_key, out);
                }
            }
            serde_json::Value::Object(map) => {
                for v in map.values() {
                    Self::collect_json_sample_refs(v, sample_buffers, lower_to_key, out);
                }
            }
            _ => {}
        }
    }

    #[must_use]
    fn compute_resample_graph_hash(
        graph: &crate::types::CompiledGraph,
        bounce_target: Option<&str>,
        dur_seconds: f64,
        normalize: bool,
    ) -> u64 {
        let mut h: u64 = FNV1A_OFFSET_BASIS;
        let mix = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h ^= u64::from(b);
                *h = h.wrapping_mul(FNV1A_PRIME);
            }
        };
        let mix_str = |h: &mut u64, s: &str| {
            mix(h, &[HASH_FIELD_SEP]);
            mix(h, &(s.len() as u64).to_le_bytes());
            mix(h, s.as_bytes());
        };
        let mix_opt_str = |h: &mut u64, opt: Option<&str>| match opt {
            Some(s) => {
                mix(h, &[HASH_SOME_TAG]);
                mix_str(h, s);
            }
            None => mix(h, &[HASH_NONE_TAG]),
        };
        let canon_f64 = |v: f64| -> u64 {
            if !v.is_finite() || v == 0.0 {
                0.0_f64.to_bits()
            } else {
                v.to_bits()
            }
        };
        let mix_opt_f64 = |h: &mut u64, opt: Option<f64>| match opt {
            Some(v) => {
                mix(h, &[HASH_SOME_TAG]);
                mix(h, &canon_f64(v).to_le_bytes());
            }
            None => mix(h, &[HASH_NONE_TAG]),
        };

        mix(&mut h, RESAMPLE_CACHE_SCHEMA_TAG);
        mix(&mut h, &canon_f64(graph.bpm).to_le_bytes());
        mix(&mut h, &canon_f64(dur_seconds).to_le_bytes());
        mix(&mut h, &canon_f64(graph.entry_beat).to_le_bytes());
        mix(&mut h, &canon_f64(graph.loop_length_beats).to_le_bytes());
        mix(&mut h, &[u8::from(normalize), u8::from(graph.loop_enabled)]);
        match graph.loop_region_beats {
            Some((l0, l1)) => {
                mix(&mut h, &[HASH_SOME_TAG]);
                mix(&mut h, &canon_f64(l0).to_le_bytes());
                mix(&mut h, &canon_f64(l1).to_le_bytes());
            }
            None => mix(&mut h, &[HASH_NONE_TAG]),
        }
        mix_opt_str(&mut h, bounce_target);

        let mut ts_keys: Vec<&String> = graph.section_time_scales.keys().collect();
        ts_keys.sort();
        mix(&mut h, &(ts_keys.len() as u64).to_le_bytes());
        for tk in ts_keys {
            mix_str(&mut h, tk);
            if let Some(&tv) = graph.section_time_scales.get(tk) {
                mix(&mut h, &canon_f64(tv).to_le_bytes());
            }
        }

        let lower_to_key: HashMap<String, &str> = graph
            .sample_buffers
            .keys()
            .map(|k| (k.to_ascii_lowercase(), k.as_str()))
            .collect();
        let mut referenced_buf_keys: HashSet<&str> = HashSet::new();

        let mut node_keys: Vec<&String> = graph.nodes.keys().collect();
        node_keys.sort();
        mix(&mut h, &(node_keys.len() as u64).to_le_bytes());
        for k in node_keys {
            mix_str(&mut h, k);
            if let Some(n) = graph.nodes.get(k) {
                mix_str(&mut h, &n.module_type);
                let mut p_keys: Vec<&String> = n.params.keys().collect();
                p_keys.sort();
                mix(&mut h, &(p_keys.len() as u64).to_le_bytes());
                for pk in p_keys {
                    mix_str(&mut h, pk);
                    if let Some(pv) = n.params.get(pk) {
                        Self::collect_json_sample_refs(
                            pv,
                            &graph.sample_buffers,
                            &lower_to_key,
                            &mut referenced_buf_keys,
                        );
                        mix_str(&mut h, &pv.to_string());
                    }
                }
            }
        }
        mix(&mut h, &(graph.connections.len() as u64).to_le_bytes());
        for conn in &graph.connections {
            mix_str(&mut h, &conn.source_id);
            mix_str(&mut h, &conn.target_id);
            mix_opt_str(&mut h, conn.source_port.as_deref());
            mix_opt_str(&mut h, conn.target_param.as_deref());
            mix(&mut h, &[u8::from(conn.is_modulation)]);
            mix_opt_f64(&mut h, conn.mod_amount);
            mix_opt_f64(&mut h, conn.mod_offset);
            mix_opt_str(&mut h, conn.mod_via.as_deref());
        }
        mix(&mut h, &(graph.events.len() as u64).to_le_bytes());
        for ev in &graph.events {
            mix(&mut h, &canon_f64(ev.time_in_beats).to_le_bytes());
            mix_str(&mut h, &ev.target_id);
            mix_str(&mut h, &ev.event_type);
            let mut ep_keys: Vec<&String> = ev.params.keys().collect();
            ep_keys.sort();
            mix(&mut h, &(ep_keys.len() as u64).to_le_bytes());
            for ek in ep_keys {
                mix_str(&mut h, ek);
                if let Some(ev_val) = ev.params.get(ek) {
                    Self::collect_json_sample_refs(
                        ev_val,
                        &graph.sample_buffers,
                        &lower_to_key,
                        &mut referenced_buf_keys,
                    );
                    mix_str(&mut h, &ev_val.to_string());
                }
            }
        }
        let mut sorted_buf_keys: Vec<&str> = referenced_buf_keys.into_iter().collect();
        sorted_buf_keys.sort_unstable();
        mix(&mut h, &(sorted_buf_keys.len() as u64).to_le_bytes());
        for buf_key in sorted_buf_keys {
            mix_str(&mut h, buf_key);
            if let Some(sb) = graph.sample_buffers.get(buf_key) {
                mix(&mut h, &sb.sample_rate.to_bits().to_le_bytes());
                mix(&mut h, &(sb.channels as u64).to_le_bytes());
                mix(&mut h, &(sb.slices.len() as u64).to_le_bytes());
                for &(s0, s1) in &sb.slices {
                    mix(&mut h, &s0.to_bits().to_le_bytes());
                    mix(&mut h, &s1.to_bits().to_le_bytes());
                }
                mix(&mut h, &(sb.data.len() as u64).to_le_bytes());
                let (pairs, rem) = sb.data.as_chunks::<2>();
                for &[a, b] in pairs {
                    let word = u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32);
                    h ^= word;
                    h ^= h >> 30;
                    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
                    h ^= h >> 27;
                    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
                    h ^= h >> 31;
                }
                for &s in rem {
                    mix(&mut h, &s.to_bits().to_le_bytes());
                }
            }
        }
        h
    }

    #[cfg(feature = "std")]
    fn lock_resample_cache() -> std::sync::MutexGuard<'static, hashbrown::HashMap<u64, Vec<f32>>> {
        match RESAMPLE_PCM_CACHE
            .get_or_init(|| std::sync::Mutex::new(hashbrown::HashMap::new()))
            .lock()
        {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    #[must_use]
    fn resolve_resample_cache_dir() -> std::path::PathBuf {
        const ENV_CANDIDATES: &[(&str, &[&str])] = &[
            ("FLM_VOICE_CACHE_DIR", &[]),
            ("XDG_CACHE_HOME", &["tona", "flm_voice_cache"]),
            ("HOME", &[".cache", "tona", "flm_voice_cache"]),
            ("LOCALAPPDATA", &["tona", "flm_voice_cache"]),
            ("USERPROFILE", &[".cache", "tona", "flm_voice_cache"]),
        ];
        for &(env_key, segments) in ENV_CANDIDATES {
            match std::env::var(env_key) {
                Ok(val) if !val.trim().is_empty() => {
                    let mut path = std::path::PathBuf::from(val);
                    for seg in segments {
                        path.push(seg);
                    }
                    return path;
                }
                Ok(_) | Err(std::env::VarError::NotPresent) => {}
                Err(std::env::VarError::NotUnicode(_)) => {
                    tracing::debug!(env_key, "Resample cache env var is not valid UTF-8");
                }
            }
        }
        std::path::PathBuf::from("target").join("flm_voice_cache")
    }

    #[cfg(feature = "std")]
    #[must_use]
    fn load_cached_resample_pcm(hash: u64) -> Option<Vec<f32>> {
        let cached_opt = Self::lock_resample_cache().get(&hash).cloned();
        if let Some(cached) = cached_opt {
            return Some(cached);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = Self::resolve_resample_cache_dir();
            let path = dir.join(format!("resample_{hash:016x}.wav"));
            if let Some(path_str) = path.to_str()
                && path.is_file()
            {
                match audio_engine::io::WavReader::open(path_str) {
                    Ok(reader) => {
                        if reader.sample_rate != RESAMPLE_CACHE_SR
                            || reader.channels != RESAMPLE_CACHE_CHANNELS
                        {
                            tracing::debug!(
                                path = path_str,
                                sample_rate = reader.sample_rate,
                                channels = reader.channels,
                                "Ignoring cached resample WAV with mismatched format"
                            );
                            return None;
                        }
                        let samples = reader.read_samples();
                        if !samples.is_empty() {
                            {
                                let mut map = Self::lock_resample_cache();
                                if map.len() >= MAX_RESAMPLE_PCM_CACHE_ENTRIES {
                                    map.clear();
                                }
                                map.insert(hash, samples.clone());
                            }
                            return Some(samples);
                        }
                    }
                    Err(err) => {
                        tracing::debug!(
                            path = path_str,
                            error = ?err,
                            "Failed opening cached resample WAV"
                        );
                    }
                }
            }
        }
        None
    }

    #[cfg(not(feature = "std"))]
    #[must_use]
    const fn load_cached_resample_pcm(_hash: u64) -> Option<Vec<f32>> {
        None
    }

    #[cfg(feature = "std")]
    fn store_cached_resample_pcm(hash: u64, stereo_pcm: &[f32]) {
        if !stereo_pcm.is_empty() {
            {
                let mut map = Self::lock_resample_cache();
                if map.len() >= MAX_RESAMPLE_PCM_CACHE_ENTRIES {
                    map.clear();
                }
                map.insert(hash, stereo_pcm.to_vec());
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                static RESAMPLE_TMP_SEQ: core::sync::atomic::AtomicU64 =
                    core::sync::atomic::AtomicU64::new(0);
                let dir = Self::resolve_resample_cache_dir();
                if let Err(err) = std::fs::create_dir_all(&dir) {
                    tracing::debug!(
                        dir = %dir.display(),
                        error = %err,
                        "Failed creating resample cache directory"
                    );
                    return;
                }
                let cursor =
                    audio_engine::io::Cursor::new(Vec::with_capacity(64 + stereo_pcm.len() * 4));
                let mut writer = match audio_engine::io::WavWriter::new(
                    cursor,
                    RESAMPLE_CACHE_SR,
                    RESAMPLE_CACHE_CHANNELS,
                    audio_engine::io::DitherType::None,
                    audio_engine::io::BitDepth::Float32,
                ) {
                    Ok(w) => w,
                    Err(err) => {
                        tracing::debug!(
                            error = ?err,
                            "Failed initializing resample cache WavWriter"
                        );
                        return;
                    }
                };
                if let Err(err) = writer.write_samples(stereo_pcm) {
                    tracing::debug!(
                        error = ?err,
                        "Failed writing resample cache WAV samples"
                    );
                    return;
                }
                if let Err(err) = writer.finalize() {
                    tracing::debug!(
                        error = ?err,
                        "Failed finalizing resample cache WAV"
                    );
                    return;
                }
                let wav_bytes = writer.into_inner().into_inner();
                let pid = std::process::id();
                let seq = RESAMPLE_TMP_SEQ.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                let final_path = dir.join(format!("resample_{hash:016x}.wav"));
                let tmp_path = dir.join(format!(".resample_{hash:016x}.{pid}.{seq}.tmp"));
                if let Err(err) = std::fs::write(&tmp_path, wav_bytes) {
                    tracing::debug!(
                        path = %tmp_path.display(),
                        error = %err,
                        "Failed writing temporary resample cache WAV"
                    );
                    return;
                }
                if let Err(err) = std::fs::rename(&tmp_path, &final_path) {
                    tracing::debug!(
                        src = %tmp_path.display(),
                        dst = %final_path.display(),
                        error = %err,
                        "Failed renaming cached resample WAV"
                    );
                    if let Err(rm_err) = std::fs::remove_file(&tmp_path) {
                        tracing::debug!(
                            path = %tmp_path.display(),
                            error = %rm_err,
                            "Failed cleaning temporary resample WAV"
                        );
                    }
                }
            }
        }
    }

    #[cfg(not(feature = "std"))]
    const fn store_cached_resample_pcm(_hash: u64, _stereo_pcm: &[f32]) {}
}

#[cfg(test)]
mod tests {
    use alloc::{
        string::{String, ToString},
        vec,
    };

    use hashbrown::HashMap;

    use super::*;
    use crate::{runtime::SampleBuffer, types::CompiledGraph};

    #[test]
    fn compute_resample_graph_hash_tracks_referenced_sample_buffer_pcm() {
        let mut graph = CompiledGraph {
            bpm: 120.0,
            root: String::from("C"),
            scale: String::from("minor"),
            nodes: HashMap::new(),
            connections: Vec::new(),
            events: Vec::new(),
            loop_length_beats: 4.0,
            loop_region_beats: None,
            loop_enabled: false,
            entry_beat: 0.0,
            markers: Vec::new(),
            sections: HashMap::new(),
            section_time_scales: HashMap::new(),
            sample_buffers: HashMap::new(),
        };
        let mut params = HashMap::new();
        params.insert(
            PARAM_SAMPLE.to_string(),
            serde_json::Value::from("@voice/lead_v1"),
        );
        graph.nodes.insert(
            String::from("lead_vox"),
            AudioNodeConfig {
                id: String::from("lead_vox"),
                module_type: MODULE_SAMPLER.to_string(),
                params,
            },
        );
        graph.sample_buffers.insert(
            String::from("@voice/lead_v1"),
            SampleBuffer {
                data: vec![0.1_f32, -0.2, 0.3, -0.4],
                sample_rate: 44_100.0,
                channels: 2,
                slices: Vec::new(),
            },
        );
        graph.sample_buffers.insert(
            String::from("@voice/unused"),
            SampleBuffer {
                data: vec![0.5_f32, 0.5],
                sample_rate: 44_100.0,
                channels: 2,
                slices: Vec::new(),
            },
        );
        let h_base = Evaluator::compute_resample_graph_hash(&graph, Some("lead_vox"), 2.0, false);

        // Mutating an unreferenced buffer must not bust the cache.
        if let Some(unused) = graph.sample_buffers.get_mut("@voice/unused") {
            unused.data[0] = -0.9;
        }
        let h_unused = Evaluator::compute_resample_graph_hash(&graph, Some("lead_vox"), 2.0, false);
        assert_eq!(h_base, h_unused);

        // Mutating the referenced buffer's PCM must immediately invalidate the cache key.
        if let Some(used) = graph.sample_buffers.get_mut("@voice/lead_v1") {
            used.data[2] = 0.35;
        }
        let h_mutated =
            Evaluator::compute_resample_graph_hash(&graph, Some("lead_vox"), 2.0, false);
        assert_ne!(h_base, h_mutated);
    }
}
