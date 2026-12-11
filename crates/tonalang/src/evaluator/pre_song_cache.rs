//! Lossless Pre-Song / Pre-Mix [`Evaluator`] checkpoint cache (`M40.8`).
//!
//! Checkpoints [`Evaluator`] state right after declarations and `#section` definitions when `mix {}`
//! and/or `song {}` sit cleanly at the tail of a `.tona` program, so fader/pan tweaks and batched
//! arrangement clip edits skip re-evaluating unchanged declarations and section step patterns while
//! running the full downstream `eval_song_block`, `apply_mix_block`, strict diagnostics, topology
//! pruning, and source-span attachment verbatim.

use alloc::{
    collections::VecDeque,
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};

use super::{
    Environment, Evaluator, NODE_MASTER, RuntimeValue, STANDARD_ENVIRONMENT_NODES,
    TopLevelPatternRecord, expressions::section_morph::SectionSpan, harmony_and_lyrics,
    statements::OpeningSongSection, values::Rng,
};
use crate::types::{
    AudioConnection, AudioNodeConfig, Diagnostic, Expression, ScheduledEvent, Statement,
    constants::SEVERITY_ERROR,
};

const PRE_SONG_CACHE_SLOTS: usize = 4;

type RestoredPreSongState = (
    Environment,
    HashMap<String, HashMap<String, serde_json::Value>>,
    Vec<TopLevelPatternRecord>,
    Vec<Diagnostic>,
);

#[derive(Debug, Clone)]
pub(super) enum SyncRuntimeBinding {
    Number(f64),
    Bool(bool),
    Str(String),
    NodeRef(String),
    Array(Vec<Self>),
}

impl SyncRuntimeBinding {
    fn try_from_runtime(val: &RuntimeValue) -> Option<Self> {
        match val {
            RuntimeValue::Number(n) => Some(Self::Number(*n)),
            RuntimeValue::Bool(b) => Some(Self::Bool(*b)),
            RuntimeValue::Str(s) => Some(Self::Str(s.clone())),
            RuntimeValue::NodeRef(id) => Some(Self::NodeRef(id.clone())),
            RuntimeValue::Array(items) => items
                .iter()
                .map(Self::try_from_runtime)
                .collect::<Option<Vec<_>>>()
                .map(Self::Array),
            _ => None,
        }
    }

    fn into_runtime(self) -> RuntimeValue {
        match self {
            Self::Number(n) => RuntimeValue::Number(n),
            Self::Bool(b) => RuntimeValue::Bool(b),
            Self::Str(s) => RuntimeValue::Str(s),
            Self::NodeRef(id) => RuntimeValue::NodeRef(id),
            Self::Array(items) => {
                RuntimeValue::Array(items.into_iter().map(Self::into_runtime).collect())
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct PreSongCoreSnapshot {
    pub(super) prefix_stmts: Vec<Statement>,
    pub(super) stripped_prefix_key: Option<String>,
    pub(super) prefix_line_count: Option<usize>,
    pub(super) opening_song_section: OpeningSongSection,
    pub(super) nodes: HashMap<String, AudioNodeConfig>,
    pub(super) connections: Vec<AudioConnection>,
    pub(super) events: Arc<Vec<ScheduledEvent>>,
    pub(super) pre_partitioned:
        Arc<super::expressions::song_evaluation::section_buckets::PrePartitionedSongSections>,
    pub(super) runtime_diagnostics: Vec<Diagnostic>,
    pub(super) validated_prefix_diagnostics: Vec<Diagnostic>,
    pub(super) bpm: f64,
    pub(super) root: String,
    pub(super) scale: String,
    pub(super) beats_per_bar: f64,
    pub(super) current_loop_duration: f64,
    pub(super) current_loop_offset: f64,
    pub(super) current_section_duration: Option<f64>,
    pub(super) current_time_scale: f64,
    pub(super) rng: Rng,
    pub(super) inline_counter: usize,
    pub(super) recorded_sections: HashMap<String, (f64, f64)>,
    pub(super) section_time_scales: HashMap<String, f64>,
    pub(super) section_bodies: HashMap<String, Expression>,
    pub(super) focused_section: Option<String>,
    pub(super) focused_sections: Vec<String>,
    pub(super) arrangement_order: Vec<(String, usize)>,
    pub(super) cue_section: Option<String>,
    pub(super) loop_region_beats: Option<(f64, f64)>,
    pub(super) loop_enabled: bool,
    pub(super) entry_beat: f64,
    pub(super) entry_section: Option<String>,
    pub(super) markers: Vec<(f64, String)>,
    pub(super) global_groove: Option<String>,
    pub(super) global_swing: Option<f64>,
    pub(super) song_seed: Option<u64>,
    pub(super) tuning_a4_hz: f64,
    pub(super) last_section_end: f64,
    pub(super) last_section_span: Option<SectionSpan>,
    pub(super) explicitly_routed_sources: HashSet<String>,
    pub(super) automix_off: bool,
    pub(super) mastering_raw: bool,
    pub(super) mastering_preset: Option<f64>,
    pub(super) mastering_target: Option<String>,
    pub(super) custom_master_entry: Option<String>,
    pub(super) mix_master_gain_db: Option<f64>,
    pub(super) mix_block: Option<crate::ast::MixBlock>,
    pub(super) sample_buffers: HashMap<String, crate::runtime::SampleBuffer>,
    pub(super) song_harmony: Vec<harmony_and_lyrics::HarmonyChordSpan>,
    pub(super) section_harmonies_by_name:
        HashMap<String, Vec<harmony_and_lyrics::HarmonyChordSpan>>,
    pub(super) harmony_readers: HashSet<String>,
    pub(super) sections_reading_harmony: HashSet<String>,
    pub(super) voice_configs: HashMap<String, audio_engine::dsp::vocal_synth::VoiceSynthConfig>,
    pub(super) sung_voice_phrases: HashMap<u64, harmony_and_lyrics::SungVoicePhraseSpec>,
    pub(super) emitted_directive_diags: HashSet<(String, usize, usize, String)>,
    pub(super) top_level_patterns: Vec<TopLevelPatternRecord>,
    pub(super) default_params: HashMap<String, HashMap<String, serde_json::Value>>,
    pub(super) read_bindings: HashSet<String>,
    pub(super) local_bindings: Vec<(String, SyncRuntimeBinding)>,
    pub(super) aliases: HashMap<String, String>,
    pub(super) sample_packs: HashMap<String, String>,
}

static PRE_SONG_CACHE: spin::Mutex<VecDeque<PreSongCoreSnapshot>> =
    spin::Mutex::new(VecDeque::new());

/// Checks whether `desugared_body` has a clean prefix followed only by optional `Mix` and/or `Song`
/// blocks at the tail, with no modules, macros, presets, functions, or `live {}` blocks.
#[must_use]
pub(super) fn split_cacheable_prefix_and_tail(
    desugared_body: &[Statement],
    #[cfg(feature = "std")] has_source_dir: bool,
) -> Option<(&[Statement], &[Statement])> {
    #[cfg(feature = "std")]
    if has_source_dir || crate::capabilities::frozen_tracks::has_active_scope() {
        return None;
    }
    let mut tail_start: Option<usize> = None;
    let mut mix_count = 0usize;
    let mut song_count = 0usize;
    for (idx, stmt) in desugared_body.iter().enumerate() {
        match stmt {
            Statement::Mix(_) => {
                mix_count += 1;
                if mix_count > 1 || song_count > 0 {
                    return None;
                }
                tail_start.get_or_insert(idx);
            }
            Statement::Song(_) => {
                song_count += 1;
                if song_count > 1 {
                    return None;
                }
                tail_start.get_or_insert(idx);
            }
            Statement::GlobalSetting { .. }
            | Statement::Declaration { .. }
            | Statement::Assignment { .. }
            | Statement::PipeStatement { .. }
            | Statement::ExpressionStatement { .. } => {
                if song_count > 0 {
                    return None;
                }
                // Canonical `vibe fmt` places `mix {}` before `#section` blocks (`SPEC.md` §2):
                // reset `tail_start` so `song {}` at the end still forms a clean tail split.
                tail_start = None;
            }
            _ => return None,
        }
    }
    let split_idx = tail_start?;
    if split_idx < 4 {
        return None;
    }
    Some((&desugared_body[..split_idx], &desugared_body[split_idx..]))
}

#[must_use]
fn has_scalar_bpm_only(prefix_stmts: &[Statement]) -> bool {
    if prefix_stmts
        .iter()
        .any(crate::lens::incremental::stmt_uses_bpm_dependent_beats)
    {
        return false;
    }
    let mut bpm_settings = 0usize;
    for stmt in prefix_stmts {
        if let Statement::GlobalSetting { setting, value, .. } = stmt
            && setting.eq_ignore_ascii_case("bpm")
        {
            bpm_settings += 1;
            let Expression::NumberLiteral {
                value: v,
                unit: None,
                ..
            } = value
            else {
                return false;
            };
            if !(20.0..=300.0).contains(v) {
                return false;
            }
        }
    }
    bpm_settings <= 1
}

#[must_use]
fn compute_stripped_prefix_key(
    source_opt: Option<&str>,
    prefix_stmts: &[Statement],
) -> Option<(String, usize)> {
    let src = source_opt?;
    if src.contains("// @") {
        return None;
    }
    let tail_start = crate::lens::incremental::find_clean_tail_block_byte_start(src)?;
    if tail_start == 0 || !src[tail_start..].trim_start().starts_with("song") {
        return None;
    }
    let prefix_src = &src[..tail_start];
    let line_count = prefix_src.bytes().filter(|&b| b == b'\n').count();
    let step1 = if has_scalar_bpm_only(prefix_stmts) {
        let mut out = String::with_capacity(prefix_src.len());
        let mut replaced_bpm = false;
        for line in prefix_src.split_inclusive('\n') {
            let trimmed = line.trim_start_matches([' ', '\t']);
            if !replaced_bpm && trimmed.starts_with("bpm:") {
                out.push_str("bpm: 0\n");
                replaced_bpm = true;
            } else {
                out.push_str(line);
            }
        }
        out
    } else {
        String::from(prefix_src)
    };
    let step2 =
        if let Some((ms, me)) = crate::lens::incremental::find_single_mix_block_byte_span(&step1) {
            let mut out = String::with_capacity(step1.len() - (me - ms) + 6);
            out.push_str(&step1[..ms]);
            out.push_str("mix {}");
            out.push_str(&step1[me..]);
            out
        } else {
            step1
        };
    Some((step2, line_count))
}

#[must_use]
fn snapshot_has_bpm_dependent_state(snap: &PreSongCoreSnapshot) -> bool {
    if !snap.sample_buffers.is_empty()
        || !snap.song_harmony.is_empty()
        || !snap.section_harmonies_by_name.is_empty()
        || !snap.voice_configs.is_empty()
        || !snap.sung_voice_phrases.is_empty()
        || snap.nodes.values().any(|n| {
            matches!(
                n.module_type.as_str(),
                "Audio" | "AudioIn" | "Warp" | "Voice" | "Lfo" | "Sampler"
            )
        })
    {
        return true;
    }
    snap.events.iter().any(|e| {
        e.event_type == crate::types::constants::EVENT_NOTE_GLIDE
            || (e.event_type == crate::types::constants::EVENT_AUTOMATE
                && e.params.get("parameter").and_then(|v| v.as_str()) == Some("bpm"))
    })
}

#[must_use]
pub(super) fn lookup_pre_song_snapshot(
    prefix_stmts: &[Statement],
    opening: &OpeningSongSection,
    source_opt: Option<&str>,
) -> Option<(PreSongCoreSnapshot, bool)> {
    {
        let mut q = PRE_SONG_CACHE.lock();
        if let Some(pos) = q.iter().position(|e| {
            e.opening_song_section == *opening && e.prefix_stmts.as_slice() == prefix_stmts
        }) {
            let entry = q.remove(pos)?;
            let cloned = entry.clone();
            q.push_back(entry);
            return Some((cloned, false));
        }
    }

    let (new_key, new_lines) = compute_stripped_prefix_key(source_opt, prefix_stmts)?;
    let src = source_opt?;
    let base_snap = {
        let q = PRE_SONG_CACHE.lock();
        q.iter()
            .rev()
            .find(|e| {
                e.opening_song_section == *opening
                    && e.prefix_stmts.len() == prefix_stmts.len()
                    && e.validated_prefix_diagnostics.is_empty()
                    && e.prefix_line_count == Some(new_lines)
                    && e.stripped_prefix_key.as_deref() == Some(new_key.as_str())
                    && !snapshot_has_bpm_dependent_state(e)
            })
            .cloned()?
    };

    let mut snap = base_snap;
    snap.prefix_stmts = prefix_stmts.to_vec();
    snap.stripped_prefix_key = Some(new_key);
    snap.prefix_line_count = Some(new_lines);
    snap.mix_block = None;
    snap.mix_master_gain_db = None;
    for stmt in prefix_stmts {
        match stmt {
            Statement::GlobalSetting {
                setting,
                value:
                    Expression::NumberLiteral {
                        value: v,
                        unit: None,
                        ..
                    },
                ..
            } if setting.eq_ignore_ascii_case("bpm") => {
                snap.bpm = *v;
            }
            Statement::Mix(mb) => {
                snap.mix_master_gain_db = mb
                    .rows
                    .iter()
                    .find(|r| r.is_master())
                    .and_then(|r| r.gain_db);
                snap.mix_block = Some(mb.clone());
            }
            _ => {}
        }
    }
    let mut refreshed_events = (*snap.events).clone();
    super::event_source_spans::attach_pre_song_base_event_spans(
        src,
        prefix_stmts,
        &mut refreshed_events,
        &snap.recorded_sections,
        &snap.section_time_scales,
        snap.current_loop_duration.max(16.0),
        snap.beats_per_bar,
    );
    snap.pre_partitioned = Arc::new(
        super::expressions::song_evaluation::section_buckets::partition_recorded_section_events_struct(
            &snap.recorded_sections,
            refreshed_events.clone(),
        ),
    );
    snap.events = Arc::new(refreshed_events);
    store_pre_song_snapshot(snap.clone());
    Some((snap, true))
}

pub(super) fn store_pre_song_snapshot(snap: PreSongCoreSnapshot) {
    let mut q = PRE_SONG_CACHE.lock();
    q.retain(|e| {
        !(e.opening_song_section == snap.opening_song_section
            && e.prefix_stmts == snap.prefix_stmts)
    });
    if q.len() >= PRE_SONG_CACHE_SLOTS {
        q.pop_front();
    }
    q.push_back(snap);
}

impl Evaluator {
    pub(crate) fn eval_single_desugared_stmt(
        &mut self,
        stmt: &Statement,
        env: &mut Environment,
        top_level_patterns: &mut Vec<TopLevelPatternRecord>,
    ) {
        let pat_dur_opt = self.resolve_top_level_bare_pattern_duration(stmt, env);
        let events_before = self.events.len();
        let loop_dur_before = self.current_loop_duration;
        self.last_top_level_chord_cycle_dur = None;
        env.set(
            crate::visual_shader::ENV_BEATS_PER_BAR_KEY.to_string(),
            RuntimeValue::Number(self.beats_per_bar),
        );
        self.eval_statement(stmt, env);
        let chord_cycle_dur = self.last_top_level_chord_cycle_dur.take();
        env.set(
            crate::visual_shader::ENV_BEATS_PER_BAR_KEY.to_string(),
            RuntimeValue::Number(self.beats_per_bar),
        );
        if self.current_section_duration.is_none()
            && (self.beats_per_bar - 4.0).abs() > 1e-6
            && (self.current_loop_duration - 16.0).abs() < 1e-6
            && loop_dur_before < 16.0
        {
            self.current_loop_duration = loop_dur_before.max(4.0 * self.beats_per_bar);
        }
        if let Some(pattern_dur) = chord_cycle_dur.or(pat_dur_opt)
            && pattern_dur > 0.0
            && self.events.len() > events_before
        {
            let mut by_target: HashMap<String, (Vec<usize>, Vec<ScheduledEvent>)> = HashMap::new();
            for (idx, ev) in self.events[events_before..].iter().enumerate() {
                let is_empty_return_bus = self
                    .nodes
                    .get(&ev.target_id)
                    .and_then(|n| n.params.get("bus_members"))
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(Vec::is_empty);
                if matches!(
                    ev.event_type.as_str(),
                    crate::types::constants::EVENT_NOTE_ON
                        | crate::types::constants::EVENT_NOTE_GLIDE
                        | "play_chord"
                ) && !is_empty_return_bus
                {
                    let entry = by_target.entry(ev.target_id.clone()).or_default();
                    entry.0.push(events_before + idx);
                    entry.1.push(ev.clone());
                }
            }
            for (target_id, (event_indices, base_events)) in by_target {
                top_level_patterns.push(TopLevelPatternRecord {
                    target_id,
                    pattern_dur,
                    event_indices,
                    base_events,
                });
            }
        }
    }

    pub(super) fn build_pre_song_snapshot(
        &mut self,
        prefix_ctx: (&[Statement], OpeningSongSection, Option<&str>),
        env: &Environment,
        default_params: &HashMap<String, HashMap<String, serde_json::Value>>,
        top_level_patterns: &[TopLevelPatternRecord],
    ) -> Option<PreSongCoreSnapshot> {
        let (prefix_stmts, opening_song_section, source_opt) = prefix_ctx;
        let mut local_bindings: Vec<(String, SyncRuntimeBinding)> = Vec::new();
        for (k, v) in env.local_frame_entries() {
            if let Some(sync_v) = SyncRuntimeBinding::try_from_runtime(v) {
                local_bindings.push((String::from(k), sync_v));
            } else if matches!(
                v,
                RuntimeValue::Module(_)
                    | RuntimeValue::Function { .. }
                    | RuntimeValue::Lambda { .. }
            ) {
                return None;
            }
        }

        if let Some(src) = source_opt {
            super::event_source_spans::attach_pre_song_base_event_spans(
                src,
                prefix_stmts,
                &mut self.events,
                &self.recorded_sections,
                &self.section_time_scales,
                self.current_loop_duration.max(16.0),
                self.beats_per_bar,
            );
        }

        let saved_diags = self.diagnostics.clone();
        self.diagnostics.clear();
        let sections = self.collect_declared_section_names(prefix_stmts);
        let diag_env = Self::build_diag_env_with_active_kits(prefix_stmts, env);
        for stmt in prefix_stmts {
            self.validate_statement_diagnostics(stmt, &diag_env, &sections, false);
        }
        let validated_prefix_diagnostics = core::mem::replace(&mut self.diagnostics, saved_diags);
        let events_arc = Arc::new(self.events.clone());
        let pre_partitioned = Arc::new(
            super::expressions::song_evaluation::section_buckets::partition_recorded_section_events_struct(
                &self.recorded_sections,
                self.events.clone(),
            ),
        );

        let stripped_meta = compute_stripped_prefix_key(source_opt, prefix_stmts);
        let (stripped_prefix_key, prefix_line_count) = match stripped_meta {
            Some((k, lc)) => (Some(k), Some(lc)),
            None => (None, None),
        };

        Some(PreSongCoreSnapshot {
            prefix_stmts: prefix_stmts.to_vec(),
            stripped_prefix_key,
            prefix_line_count,
            opening_song_section,
            nodes: self.nodes.clone(),
            connections: self.connections.clone(),
            events: events_arc,
            pre_partitioned,
            runtime_diagnostics: self.diagnostics.clone(),
            validated_prefix_diagnostics,
            bpm: self.bpm,
            root: self.root.clone(),
            scale: self.scale.clone(),
            beats_per_bar: self.beats_per_bar,
            current_loop_duration: self.current_loop_duration,
            current_loop_offset: self.current_loop_offset,
            current_section_duration: self.current_section_duration,
            current_time_scale: self.current_time_scale,
            rng: self.rng.clone(),
            inline_counter: self.inline_counter,
            recorded_sections: self.recorded_sections.clone(),
            section_time_scales: self.section_time_scales.clone(),
            section_bodies: self.section_bodies.clone(),
            focused_section: self.focused_section.clone(),
            focused_sections: self.focused_sections.clone(),
            arrangement_order: self.arrangement_order.clone(),
            cue_section: self.cue_section.clone(),
            loop_region_beats: self.loop_region_beats,
            loop_enabled: self.loop_enabled,
            entry_beat: self.entry_beat,
            entry_section: self.entry_section.clone(),
            markers: self.markers.clone(),
            global_groove: self.global_groove.clone(),
            global_swing: self.global_swing,
            song_seed: self.song_seed,
            tuning_a4_hz: self.tuning_a4_hz,
            last_section_end: self.last_section_end,
            last_section_span: self.last_section_span.clone(),
            explicitly_routed_sources: self.explicitly_routed_sources.clone(),
            automix_off: self.automix_off,
            mastering_raw: self.mastering_raw,
            mastering_preset: self.mastering_preset,
            mastering_target: self.mastering_target.clone(),
            custom_master_entry: self.custom_master_entry.clone(),
            mix_master_gain_db: self.mix_master_gain_db,
            mix_block: self.mix_block.clone(),
            sample_buffers: self.sample_buffers.clone(),
            song_harmony: self.song_harmony.clone(),
            section_harmonies_by_name: self.section_harmonies_by_name.clone(),
            harmony_readers: self.harmony_readers.clone(),
            sections_reading_harmony: self.sections_reading_harmony.clone(),
            voice_configs: self.voice_configs.clone(),
            sung_voice_phrases: self.sung_voice_phrases.clone(),
            emitted_directive_diags: self.emitted_directive_diags.clone(),
            top_level_patterns: top_level_patterns.to_vec(),
            default_params: default_params.clone(),
            read_bindings: env.snapshot_read_bindings(),
            local_bindings,
            aliases: env.aliases().clone(),
            sample_packs: env.sample_packs().clone(),
        })
    }

    pub(super) fn restore_pre_song_snapshot(
        &mut self,
        snap: PreSongCoreSnapshot,
        has_song_in_tail: bool,
    ) -> RestoredPreSongState {
        let mut env = Environment::new();
        env.set(
            NODE_MASTER.to_string(),
            RuntimeValue::NodeRef(NODE_MASTER.to_string()),
        );
        env.set(
            "master".to_string(),
            RuntimeValue::NodeRef(NODE_MASTER.to_string()),
        );
        for &name in STANDARD_ENVIRONMENT_NODES {
            env.set(name.to_string(), RuntimeValue::NodeRef(name.to_string()));
        }
        let mut active_kits = Vec::new();
        Self::collect_kit_names_in_stmts(&snap.prefix_stmts, &mut active_kits);
        let has_custom_node_type = snap.nodes.iter().any(|(id, cfg)| {
            id != NODE_MASTER
                && !crate::audio_engine_bridge::is_known_audio_module(&cfg.module_type)
        });
        if !active_kits.is_empty() || has_custom_node_type {
            self.load_stdlib(&mut env);
        }
        self.pending_macro_specs.clear();
        env.clear_read_bindings();
        for (k, v) in snap.local_bindings {
            env.set(k, v.into_runtime());
        }
        for (alias_key, canonical_val) in snap.aliases {
            env.set_alias(&canonical_val, &alias_key);
        }
        for (k, v) in snap.sample_packs {
            env.register_sample_pack(k, v);
        }
        env.restore_read_bindings(&snap.read_bindings);

        self.nodes = snap.nodes;
        self.connections = snap.connections;
        if has_song_in_tail {
            self.events = Vec::new();
            self.cached_pre_partitioned_sections = Some(snap.pre_partitioned);
        } else {
            self.events = (*snap.events).clone();
            self.cached_pre_partitioned_sections = None;
        }
        self.diagnostics = snap.runtime_diagnostics;
        self.bpm = snap.bpm;
        self.root = snap.root;
        self.scale = snap.scale;
        self.beats_per_bar = snap.beats_per_bar;
        self.current_loop_duration = snap.current_loop_duration;
        self.current_loop_offset = snap.current_loop_offset;
        self.current_section_duration = snap.current_section_duration;
        self.current_time_scale = snap.current_time_scale;
        self.rng = snap.rng;
        self.inline_counter = snap.inline_counter;
        self.recorded_sections = snap.recorded_sections;
        self.section_time_scales = snap.section_time_scales;
        self.section_bodies = snap.section_bodies;
        self.focused_section = snap.focused_section;
        self.focused_sections = snap.focused_sections;
        self.arrangement_order = snap.arrangement_order;
        self.cue_section = snap.cue_section;
        self.loop_region_beats = snap.loop_region_beats;
        self.loop_enabled = snap.loop_enabled;
        self.entry_beat = snap.entry_beat;
        self.entry_section = snap.entry_section;
        self.markers = snap.markers;
        self.global_groove = snap.global_groove;
        self.global_swing = snap.global_swing;
        self.song_seed = snap.song_seed;
        self.tuning_a4_hz = snap.tuning_a4_hz;
        self.last_section_end = snap.last_section_end;
        self.last_section_span = snap.last_section_span;
        self.explicitly_routed_sources = snap.explicitly_routed_sources;
        self.automix_off = snap.automix_off;
        self.mastering_raw = snap.mastering_raw;
        self.mastering_preset = snap.mastering_preset;
        self.mastering_target = snap.mastering_target;
        self.custom_master_entry = snap.custom_master_entry;
        self.mix_master_gain_db = snap.mix_master_gain_db;
        self.mix_block = snap.mix_block;
        self.sample_buffers = snap.sample_buffers;
        self.song_harmony = snap.song_harmony;
        self.section_harmonies_by_name = snap.section_harmonies_by_name;
        self.harmony_readers = snap.harmony_readers;
        self.sections_reading_harmony = snap.sections_reading_harmony;
        self.voice_configs = snap.voice_configs;
        self.sung_voice_phrases = snap.sung_voice_phrases;
        self.emitted_directive_diags = snap.emitted_directive_diags;
        self.opening_song_section = snap.opening_song_section;

        (
            env,
            snap.default_params,
            snap.top_level_patterns,
            snap.validated_prefix_diagnostics,
        )
    }

    pub(crate) fn collect_declared_section_names(&self, stmts: &[Statement]) -> HashSet<String> {
        let mut sections: HashSet<String> = HashSet::new();
        for k in self.section_bodies.keys() {
            sections.insert(k.clone());
        }
        for stmt in stmts {
            if let Statement::FunctionDef { name, .. } = stmt {
                sections.insert(name.clone());
            }
            if let Statement::ExpressionStatement {
                expression: Expression::FunctionCall { callee, args, .. },
                ..
            } = stmt
                && (callee == "section"
                    || crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str()))
                && let Some(first) = args.first()
            {
                match first {
                    Expression::StringLiteral { value, .. } => {
                        sections.insert(value.trim_start_matches('#').to_string());
                    }
                    Expression::Identifier { name, .. } => {
                        sections.insert(name.as_str().trim_start_matches('#').to_string());
                    }
                    Expression::SymbolTag { tag, .. } => {
                        sections.insert(tag.trim_start_matches('#').to_string());
                    }
                    _ => {}
                }
            }
        }
        sections
    }

    pub(crate) fn validate_tail_program_diagnostics(
        &mut self,
        full_stmts: &[Statement],
        tail_stmts: &[Statement],
        env: &Environment,
        cached_prefix_diags: &[Diagnostic],
    ) {
        let sections = self.collect_declared_section_names(full_stmts);
        for cfg in self.nodes.values_mut() {
            if crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type)
                .eq_ignore_ascii_case("Convolution")
                && !cfg
                    .params
                    .contains_key(crate::types::constants::PARAM_PLUGIN_PATH)
                && let Some(ir_str) = cfg
                    .params
                    .get("ir")
                    .or_else(|| cfg.params.get("ir_path"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            {
                cfg.params.insert(
                    crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                    serde_json::Value::String(ir_str),
                );
            }
        }
        for pd in cached_prefix_diags {
            let dup_removed = pd.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
                && self.diagnostics.iter().any(|d| {
                    d.line == pd.line
                        && d.column == pd.column
                        && d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
                });
            if !dup_removed {
                self.diagnostics.push(pd.clone());
            }
        }
        let diag_env = Self::build_diag_env_with_active_kits(full_stmts, env);
        for stmt in tail_stmts {
            self.validate_statement_diagnostics(stmt, &diag_env, &sections, false);
        }
        self.validate_song_and_live_blocks(full_stmts, &sections, &diag_env);
        self.validate_unused_bindings(full_stmts, env);
        self.validate_unconnected_modulators(full_stmts);
        let node_types: Vec<String> = self
            .nodes
            .iter()
            .filter(|(id, _)| *id != NODE_MASTER)
            .map(|(_, config)| config.module_type.clone())
            .collect();
        let reported_messages: HashSet<String> = self
            .diagnostics
            .iter()
            .map(|d| d.message.to_string())
            .collect();
        for m_type in node_types {
            if !crate::audio_engine_bridge::is_known_audio_module(&m_type)
                && !Self::is_known_ctor(&m_type, env)
            {
                let sug = crate::audio_engine_bridge::closest_module_name(&m_type);
                let message =
                    crate::audio_engine_bridge::unknown_module_message(&m_type, sug.as_deref());
                if !reported_messages.contains(&message) {
                    self.emit_strict_diag(message, 1, 1, SEVERITY_ERROR, sug, None);
                }
            }
        }
        let mut seen = HashSet::new();
        let mut seen_removed_method_spans = HashSet::new();
        self.diagnostics.retain(|d| {
            if d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
                && let Some(rest) = d.message.strip_prefix("RemovedSpelling: '.")
                && let Some((m_name, _)) = rest.split_once("()'")
                && !seen_removed_method_spans.insert((
                    d.line,
                    d.column,
                    m_name.to_ascii_lowercase(),
                ))
            {
                return false;
            }
            seen.insert((d.line, d.column, d.message.clone(), d.severity.clone()))
        });
    }
}
