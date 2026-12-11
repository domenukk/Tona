//! High-Performance Modular AST Evaluator for `Tona`.

pub mod audio_clip_warp;
pub mod constants;
pub mod event_source_spans;
pub mod events_scheduling;
pub mod expressions;
pub mod fill_generators;
pub mod harmony_and_lyrics;
pub mod harmony_ssot;
pub mod kits;
pub mod methods;
pub mod mix_master;
pub mod modules;
mod pre_song_cache;
pub(crate) use methods::patterns;
pub mod preset_filters;
pub mod punch_in_fx;
pub mod rhythm_macros;
pub mod routing_graph;
pub mod theory_melody;
pub mod transitions;
pub mod values;
pub mod velocity_overshoot;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::dsp::{role_default_gain, role_from_name};
pub use constants::*;
use hashbrown::{HashMap, HashSet};
pub use values::{Environment, Rng, RuntimeValue, parse_musical_division};

use crate::{
    theory::midi_to_note_name,
    types::{
        AudioConnection, AudioNodeConfig, CompiledGraph, Diagnostic, Expression, PresetBody,
        Program, ScheduledEvent, SourceLocation, Statement,
    },
};

/// Numeric character preset parameter on the engine `MasterBus` node (`preset: #transparent`).
const MASTER_PRESET_PARAM: &str = "preset";

/// Borrowed view of a parsed `Statement::Declaration` passed to
/// [`Evaluator::eval_declaration`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Declaration<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub module_type: Option<&'a str>,
    pub init: Option<&'a Expression>,
    pub config: Option<&'a HashMap<String, Expression>>,
    pub loc: &'a crate::types::SourceLocation,
}

#[derive(Debug, Clone)]
pub(crate) struct TopLevelPatternRecord {
    pub target_id: String,
    pub pattern_dur: f64,
    pub event_indices: Vec<usize>,
    pub base_events: Vec<ScheduledEvent>,
}

#[derive(Debug, Clone)]
pub struct Evaluator {
    pub(crate) nodes: HashMap<String, AudioNodeConfig>,
    pub(crate) connections: Vec<AudioConnection>,
    pub(crate) events: Vec<ScheduledEvent>,
    pub(crate) diagnostics: Vec<crate::types::Diagnostic>,
    pub(crate) bpm: f64,
    pub(crate) root: String,
    pub(crate) scale: String,
    pub(crate) beats_per_bar: f64,
    pub(crate) current_loop_duration: f64,
    pub(crate) current_loop_offset: f64,
    pub(crate) current_section_duration: Option<f64>,
    pub(crate) current_time_scale: f64,
    pub(crate) rng: Rng,
    pub(crate) inline_counter: usize,
    pub(crate) recorded_sections: HashMap<String, (f64, f64)>,
    /// Time scale (section beats per song beat) of every recorded section.
    pub(crate) section_time_scales: HashMap<String, f64>,
    pub(crate) section_bodies: HashMap<String, Expression>,
    pub(crate) focused_section: Option<String>,
    pub(crate) focused_sections: Vec<String>,
    pub(crate) arrangement_order: Vec<(String, usize)>,
    pub(crate) cue_section: Option<String>,
    pub(crate) loop_region_beats: Option<(f64, f64)>,
    pub(crate) loop_enabled: bool,
    pub(crate) entry_beat: f64,
    pub(crate) entry_section: Option<String>,
    pub(crate) markers: Vec<(f64, String)>,
    pub(crate) global_groove: Option<String>,
    pub(crate) global_swing: Option<f64>,
    pub(crate) song_seed: Option<u64>,
    pub(crate) tuning_a4_hz: f64,
    pub(crate) last_section_end: f64,
    /// Most recently finished sequential section, the outgoing side of a `morph:`.
    pub(crate) last_section_span: Option<expressions::section_morph::SectionSpan>,
    pub(crate) explicitly_routed_sources: HashSet<String>,
    /// `automix: off` opt-out — disable auto mix/master interpose.
    pub(crate) automix_off: bool,
    /// `mastering: raw` opt-out — disable tonal `MasterBus` mastering.
    pub(crate) mastering_raw: bool,
    /// Optional mastering genre preset ID (`mastering: #club`, `#warm`, etc.).
    pub(crate) mastering_preset: Option<f64>,
    /// Optional mastering target profile (`deep_house`, `dub_techno`, `lofi`, `boom_bap`, `club`, etc.).
    pub(crate) mastering_target: Option<String>,
    pub(crate) custom_master_entry: Option<String>,
    /// Master fader gain in dB from `mix { master <gain>.db }`.
    pub(crate) mix_master_gain_db: Option<f64>,
    /// Active `mix { }` block AST node (`SPEC.md` §10).
    pub(crate) mix_block: Option<crate::ast::MixBlock>,
    /// Active `live { }` block AST node (`SPEC.md` §16).
    pub(crate) live_block: Option<crate::ast::LiveBlock>,
    pub(crate) current_call_loc: crate::types::SourceLocation,
    /// Optional drum voice MIDI note override when sequencing nested drum properties.
    pub(crate) current_drum_voice_midi: Option<f64>,
    /// Whether the sequencing call being evaluated wrote an explicit `vel:` / `vol:` velocity
    /// (see [`constants::locked_step_velocity`]).
    pub(crate) call_velocity_explicit: bool,
    pub last_audio_report: Option<crate::analysis::AudioAnalysisReport>,
    pub symbols: crate::types::SymbolInterner,
    #[cfg(feature = "std")]
    pub(crate) source_dir_stack: Vec<std::path::PathBuf>,
    #[cfg(feature = "std")]
    pub(crate) loaded_file_modules: HashMap<std::path::PathBuf, Environment>,
    #[cfg(feature = "std")]
    pub(crate) loading_file_stack: Vec<std::path::PathBuf>,
    pub(crate) virtual_files: alloc::collections::BTreeMap<String, String>,
    pub(crate) virtual_dir_stack: Vec<String>,
    pub(crate) loaded_virtual_modules: HashMap<String, Environment>,
    pub(crate) loading_virtual_stack: Vec<String>,
    pub sample_buffers: HashMap<String, crate::runtime::SampleBuffer>,
    pub(crate) song_harmony: Vec<harmony_and_lyrics::HarmonyChordSpan>,
    pub(crate) section_harmony: Option<Vec<harmony_and_lyrics::HarmonyChordSpan>>,
    pub(crate) section_harmonies_by_name:
        HashMap<String, Vec<harmony_and_lyrics::HarmonyChordSpan>>,
    pub(crate) section_harmony_offset: Option<f64>,
    pub(crate) harmony_readers: HashSet<String>,
    pub(crate) sections_reading_harmony: HashSet<String>,
    pub(crate) voice_configs: HashMap<String, audio_engine::dsp::vocal_synth::VoiceSynthConfig>,
    pub(crate) sung_voice_phrases: HashMap<u64, harmony_and_lyrics::SungVoicePhraseSpec>,
    pub(crate) pending_macro_specs: Vec<statements::macros::PendingMacroSpec>,
    /// Top-level `kit name = { ... }` definitions of the program being evaluated, keyed by
    /// lowercase name, so a `kit:` setting finds a kit defined later in the same file.
    pub(crate) hoisted_kit_definitions: HashMap<String, crate::types::MacroBody>,
    pub(crate) opening_song_section: statements::OpeningSongSection,
    pub(crate) opt_out_prescanned: bool,
    pub(crate) emitted_directive_diags: HashSet<(String, usize, usize, String)>,
    pub(crate) cached_pre_partitioned_sections: Option<
        alloc::sync::Arc<expressions::song_evaluation::section_buckets::PrePartitionedSongSections>,
    >,
    pub(crate) call_depth: usize,
    pub(crate) pattern_array_depth: usize,
    pub(crate) last_top_level_chord_cycle_dur: Option<f64>,
}

/// Internal event marker identifying transition tail/reset events that must not inflate total song length.
pub(crate) const PARAM_TRANSITION_AUX: &str = "__transition_aux";
/// Internal event marker recording the defining `#section` key so early `.nudge()` / `.humanize()` pickups stay with their section.
pub(crate) const PARAM_SECTION_ORIGIN: &str = "__section_origin";

#[must_use]
fn is_non_extending_boundary_event(evt: &ScheduledEvent) -> bool {
    if evt.params.contains_key(PARAM_TRANSITION_AUX) {
        return true;
    }
    evt.event_type == crate::types::constants::EVENT_AUTOMATE
        && matches!(
            evt.params.get("parameter").and_then(|v| v.as_str()),
            Some("bpm" | "meter")
        )
        && evt
            .params
            .get("end_beat")
            .and_then(serde_json::Value::as_f64)
            .is_some_and(|eb| (eb - evt.time_in_beats).abs() < 1e-6)
}

/// Coerces musical note literals or note strings to Hz for pitch and frequency parameters.
#[inline]
pub(crate) fn coerce_freq_param_value(
    k: &str,
    expr: Option<&Expression>,
    mut val: RuntimeValue,
) -> RuntimeValue {
    if matches!(
        k,
        "cutoff" | "cut" | "freq" | "frequency" | "brightness" | "tone" | "pitch" | "lpf"
    ) {
        if matches!(expr, Some(Expression::NoteLiteral { .. })) {
            val = RuntimeValue::Number(crate::theory::midi_to_freq(val.as_f64()));
        } else if let RuntimeValue::Str(ref s) = val
            && let Some(n) = crate::theory::parse_note(s)
        {
            val = RuntimeValue::Number(n.freq);
        }
    }
    val
}

/// Recursively resolves module namespaces for dotted paths like `A.B.C`.
pub(crate) fn resolve_module_env(expr: &Expression, env: &Environment) -> Option<Environment> {
    match expr {
        Expression::Identifier { name, .. } => {
            if let Some(RuntimeValue::Module(m)) = env.get(name) {
                Some(m.as_ref().clone())
            } else {
                None
            }
        }
        Expression::MemberAccess {
            object, property, ..
        } => {
            let parent_env = resolve_module_env(object, env)?;
            if let Some(RuntimeValue::Module(m)) = parent_env.get(property) {
                Some(m.as_ref().clone())
            } else {
                None
            }
        }
        _ => None,
    }
}

impl Evaluator {
    #[must_use]
    pub fn new() -> Self {
        let mut eval = Self {
            nodes: HashMap::new(),
            connections: Vec::new(),
            events: Vec::new(),
            diagnostics: Vec::new(),
            bpm: DEFAULT_BPM,
            root: DEFAULT_ROOT_NOTE.to_string(),
            scale: "major".to_string(),
            beats_per_bar: 4.0,
            current_loop_duration: 4.0,
            current_loop_offset: 0.0,
            current_section_duration: None,
            current_time_scale: 1.0,
            rng: Rng::new(0x1337_cafe),
            inline_counter: 0,
            recorded_sections: HashMap::new(),
            section_time_scales: HashMap::new(),
            section_bodies: HashMap::new(),
            focused_section: None,
            focused_sections: Vec::new(),
            arrangement_order: Vec::new(),
            cue_section: None,
            loop_region_beats: None,
            loop_enabled: true,
            entry_beat: 0.0,
            entry_section: None,
            markers: Vec::new(),
            global_groove: None,
            global_swing: None,
            song_seed: None,
            tuning_a4_hz: 440.0,
            last_section_end: 0.0,
            last_section_span: None,
            explicitly_routed_sources: HashSet::new(),
            automix_off: false,
            mastering_raw: false,
            mastering_preset: None,
            mastering_target: None,
            custom_master_entry: None,
            mix_master_gain_db: None,
            mix_block: None,
            live_block: None,
            current_call_loc: crate::types::SourceLocation::default(),
            current_drum_voice_midi: None,
            call_velocity_explicit: false,
            last_audio_report: None,
            symbols: crate::types::SymbolInterner::with_capacity(128),
            #[cfg(feature = "std")]
            source_dir_stack: Vec::new(),
            #[cfg(feature = "std")]
            loaded_file_modules: HashMap::new(),
            #[cfg(feature = "std")]
            loading_file_stack: Vec::new(),
            virtual_files: alloc::collections::BTreeMap::new(),
            virtual_dir_stack: Vec::new(),
            loaded_virtual_modules: HashMap::new(),
            loading_virtual_stack: Vec::new(),
            sample_buffers: HashMap::new(),
            song_harmony: Vec::new(),
            section_harmony: None,
            section_harmonies_by_name: HashMap::new(),
            section_harmony_offset: None,
            harmony_readers: HashSet::new(),
            sections_reading_harmony: HashSet::new(),
            voice_configs: HashMap::new(),
            sung_voice_phrases: HashMap::new(),
            pending_macro_specs: Vec::new(),
            hoisted_kit_definitions: HashMap::new(),
            opening_song_section: statements::OpeningSongSection::Sequential,
            opt_out_prescanned: false,
            emitted_directive_diags: HashSet::new(),
            cached_pre_partitioned_sections: None,
            call_depth: 0,
            pattern_array_depth: 0,
            last_top_level_chord_cycle_dur: None,
        };
        eval.init_builtins();
        eval
    }

    pub(crate) fn init_builtins(&mut self) {
        kits::load_default_toolkit(&mut self.nodes, &mut self.connections);
    }

    /// Resolves an explicit swing override (`Some(s)`) from `swing:` (or numeric `groove:`) or
    /// [`Self::global_swing`], returning `None` when no swing was specified so a named groove
    /// template retains its own swing (`SPEC.md` §4, `F6.3`).
    pub(crate) fn resolve_effective_swing_opt(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<f64> {
        if let Some(sw_expr) = named_args.and_then(|n| n.get("swing")) {
            return Some(self.eval_expression(sw_expr, env).as_f64());
        }
        if let Some(gr_expr) = named_args.and_then(|n| n.get("groove")) {
            let val = self.eval_expression(gr_expr, env);
            if let RuntimeValue::Number(num) = val {
                return Some(num);
            }
        }
        self.global_swing
    }

    /// Resolves the effective named groove preset (`#vintage_swing`, `#swing62`, `#shuffle`, `#funk`, `#dilla`, `#cumbia`)
    /// for a scheduler call, preferring an explicit string/symbol `groove:` named argument and
    /// falling back to [`Self::global_groove`].
    pub(crate) fn resolve_effective_groove(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<String> {
        if let Some(gr_expr) = named_args.and_then(|n| n.get("groove")) {
            let val = self.eval_expression(gr_expr, env);
            if let RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) = val {
                let clean = s
                    .trim()
                    .trim_start_matches('#')
                    .trim_start_matches(':')
                    .to_string();
                if !clean.is_empty() {
                    return Some(clean);
                }
            }
        }
        self.global_groove.clone()
    }

    /// Computes `(timing_offset_beats, velocity_multiplier)` at `step_base_beats` on `grid_step_dur`
    /// using the unified groove/swing helper (`SPEC.md` §4, `F6.3`, `F6.5`, `F8.2`).
    #[must_use]
    pub(crate) fn compute_swung_beat(
        &self,
        step_base_beats: f64,
        grid_step_dur: f64,
        local_swing: Option<f64>,
        local_groove: Option<&str>,
    ) -> (f64, f64) {
        theory_melody::compute_groove_and_swing_at_offset(
            step_base_beats,
            grid_step_dur,
            self.current_time_scale,
            local_swing.or(self.global_swing),
            local_groove.or(self.global_groove.as_deref()),
        )
    }

    fn resolve_top_level_bare_pattern_duration(
        &mut self,
        stmt: &Statement,
        env: &mut Environment,
    ) -> Option<f64> {
        let fallback_dur = self.inspect_top_level_bare_pattern_duration(stmt, env)?;
        let Statement::ExpressionStatement {
            expression: Expression::MethodCall {
                args, named_args, ..
            },
            ..
        } = stmt
        else {
            return Some(fallback_dur);
        };
        let first_arg = args.first()?;
        let saved_rng = self.rng.clone();
        let saved_diag_len = self.diagnostics.len();
        let val = self.eval_expression(first_arg, env);
        let step_dur = if let Some(s_expr) = named_args.as_ref().and_then(|n| n.get("step")) {
            self.eval_step_duration_beats(s_expr, env) / self.current_time_scale
        } else {
            0.25 / self.current_time_scale
        };
        self.rng = saved_rng;
        self.diagnostics.truncate(saved_diag_len);
        if let RuntimeValue::Array(arr) = val
            && !arr.is_empty()
        {
            let poly_sd = arr.first().and_then(|it| {
                if let RuntimeValue::ParamLocked { params, .. } = it {
                    params.get("step_dur").map(RuntimeValue::as_f64)
                } else {
                    None
                }
            });
            let eff_step = poly_sd.map_or(step_dur, |sd| sd / self.current_time_scale);
            return Some(self.compute_step_durs(&arr, eff_step).1);
        }
        Some(fallback_dur)
    }

    /// Evaluates every embedded standard-library unit ([`crate::stdlib`], SPEC §0.7) into `env`.
    /// Called from [`Self::compile`] before the user script so library definitions are available
    /// like builtins and user definitions of the same name shadow them. Units only register
    /// definitions (no nodes/events); genuine lex/parse errors surface as internal errors, while
    /// non-error diagnostics are discarded so a library entry never becomes a user-facing warning.
    pub(crate) fn load_stdlib(&mut self, env: &mut Environment) {
        for parsed in crate::stdlib::parsed_units() {
            self.diagnostics.extend(parsed.errors.iter().cloned());
            for stmt in &parsed.program.body {
                self.eval_statement(stmt, env);
            }
        }
    }

    pub fn compile(&mut self, ast: &Program) -> CompiledGraph {
        self.compile_with_source(ast, None)
    }

    pub(crate) fn compile_with_source(
        &mut self,
        ast: &Program,
        source_opt: Option<&str>,
    ) -> CompiledGraph {
        self.cached_pre_partitioned_sections = None;
        self.nodes.clear();
        self.connections.clear();
        self.events.clear();
        self.diagnostics.clear();
        self.bpm = DEFAULT_BPM;
        self.root = DEFAULT_ROOT_NOTE.to_string();
        self.scale = "major".to_string();
        self.beats_per_bar = 4.0;
        self.current_loop_duration = 0.0;
        self.current_loop_offset = 0.0;
        self.current_section_duration = None;
        self.current_time_scale = 1.0;
        self.recorded_sections.clear();
        self.section_time_scales.clear();
        self.section_bodies.clear();
        self.focused_section = None;
        self.focused_sections.clear();
        self.arrangement_order.clear();
        self.cue_section = None;
        self.loop_region_beats = None;
        self.loop_enabled = true;
        self.entry_beat = 0.0;
        self.entry_section = None;
        self.markers.clear();
        self.global_groove = None;
        self.global_swing = None;
        self.song_seed = None;
        self.tuning_a4_hz = 440.0;
        self.last_section_end = 0.0;
        self.last_section_span = None;
        self.explicitly_routed_sources.clear();
        self.automix_off = false;
        self.mastering_raw = false;
        self.mastering_preset = None;
        self.mastering_target = None;
        self.custom_master_entry = None;
        self.mix_master_gain_db = None;
        self.mix_block = None;
        self.live_block = None;
        self.current_drum_voice_midi = None;
        self.call_velocity_explicit = false;
        self.song_harmony.clear();
        self.section_harmony = None;
        self.section_harmonies_by_name.clear();
        self.section_harmony_offset = None;
        self.harmony_readers.clear();
        self.sections_reading_harmony.clear();
        self.voice_configs.clear();
        self.sung_voice_phrases.clear();
        self.pending_macro_specs.clear();
        self.hoisted_kit_definitions.clear();
        self.opening_song_section = statements::OpeningSongSection::Sequential;
        // Pre-scan opt-out directives BEFORE evaluation. `automix: off` gates auto role-gain
        // injection, which happens DURING evaluation (in `eval_declaration` and
        // `ensure_node_provisioned`); pre-scanning makes the flag authoritative no matter
        // where the directive appears in the file.
        self.symbols.clear();
        self.symbols.intern_program(ast);
        self.scan_opt_out_directives(ast);

        let desugared_body = patterns::desugar_swallowed_sections(&ast.body);
        self.hoist_kit_definitions(&desugared_body);
        let opening_sec = Self::scan_opening_song_section(&desugared_body, self.beats_per_bar);
        self.opening_song_section = opening_sec.clone();

        let split_opt = pre_song_cache::split_cacheable_prefix_and_tail(
            &desugared_body,
            #[cfg(feature = "std")]
            !self.source_dir_stack.is_empty(),
        );
        let (env, default_params, top_level_patterns, cached_prefix_diags) =
            if let Some((prefix_stmts, tail_stmts)) = split_opt {
                let has_song_in_tail = tail_stmts.iter().any(|s| matches!(s, Statement::Song(_)));
                if let Some((hit, needs_mix_diag)) =
                    pre_song_cache::lookup_pre_song_snapshot(prefix_stmts, &opening_sec, source_opt)
                {
                    let (mut env, default_params, mut top_pats, mut pre_diags) =
                        self.restore_pre_song_snapshot(hit, has_song_in_tail);
                    if needs_mix_diag {
                        let saved = core::mem::take(&mut self.diagnostics);
                        for stmt in prefix_stmts {
                            if matches!(stmt, Statement::Mix(_))
                                && let Statement::Mix(mb) =
                                    crate::parser::scoped_kits::maybe_rewrite_stmt(
                                        stmt,
                                        env.scoped_kits(),
                                        None,
                                    )
                                    .as_ref()
                            {
                                self.validate_mix_block_diag(mb);
                            }
                        }
                        pre_diags.append(&mut self.diagnostics);
                        self.diagnostics = saved;
                    }
                    for stmt in tail_stmts {
                        self.eval_single_desugared_stmt(stmt, &mut env, &mut top_pats);
                    }
                    (env, default_params, top_pats, Some((tail_stmts, pre_diags)))
                } else {
                    self.init_builtins();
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
                    let default_params: HashMap<String, HashMap<String, serde_json::Value>> = self
                        .nodes
                        .iter()
                        .map(|(k, v)| (k.clone(), v.params.clone()))
                        .collect();
                    self.load_stdlib(&mut env);
                    self.pending_macro_specs.clear();
                    env.clear_read_bindings();

                    let mut top_pats: Vec<TopLevelPatternRecord> = Vec::new();
                    for stmt in prefix_stmts {
                        self.eval_single_desugared_stmt(stmt, &mut env, &mut top_pats);
                    }
                    let pre_diags_opt = self
                        .build_pre_song_snapshot(
                            (prefix_stmts, opening_sec, source_opt),
                            &env,
                            &default_params,
                            &top_pats,
                        )
                        .map(|snap| {
                            let d = snap.validated_prefix_diagnostics.clone();
                            pre_song_cache::store_pre_song_snapshot(snap);
                            d
                        });
                    for stmt in tail_stmts {
                        self.eval_single_desugared_stmt(stmt, &mut env, &mut top_pats);
                    }
                    (
                        env,
                        default_params,
                        top_pats,
                        pre_diags_opt.map(|d| (tail_stmts, d)),
                    )
                }
            } else {
                self.init_builtins();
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
                let default_params: HashMap<String, HashMap<String, serde_json::Value>> = self
                    .nodes
                    .iter()
                    .map(|(k, v)| (k.clone(), v.params.clone()))
                    .collect();
                self.load_stdlib(&mut env);
                self.pending_macro_specs.clear();
                env.clear_read_bindings();

                let mut top_pats: Vec<TopLevelPatternRecord> = Vec::new();
                for stmt in &desugared_body {
                    self.eval_single_desugared_stmt(stmt, &mut env, &mut top_pats);
                }
                (env, default_params, top_pats, None)
            };
        self.opt_out_prescanned = false;

        self.tile_top_level_patterns(&top_level_patterns);
        let mut pre_mute_max_end_beat = self.current_loop_duration.max(self.beats_per_bar);
        for evt in &self.events {
            if is_non_extending_boundary_event(evt) {
                continue;
            }
            let dur = evt
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0);
            let end_beat = evt.time_in_beats + dur;
            if end_beat > pre_mute_max_end_beat {
                pre_mute_max_end_beat = end_beat;
            }
        }
        let events_len_at_pre_mute = self.events.len();
        self.apply_mix_block(&env);
        self.normalize_return_buses_and_sends();
        self.expand_bus_member_events();
        self.inject_song_idle_aux_carrier_triggers();

        // ML.5 strict compile diagnostics: constructors, params, section inheritance, scales, deprecations
        if let Some((tail_stmts, pre_diags)) = cached_prefix_diags {
            self.validate_tail_program_diagnostics(&desugared_body, tail_stmts, &env, &pre_diags);
        } else {
            self.validate_program_diagnostics(&desugared_body, &env);
        }
        self.mirror_envelope_modulator_triggers();

        // Identify all active seed nodes:
        // - Master bus (always active sink)
        // - Nodes with scheduled events
        // - User-declared nodes
        // - Default toolkit nodes with user parameter overrides
        // - Explicitly routed/connected nodes
        let mut active_nodes: HashSet<String> = HashSet::new();
        active_nodes.insert(NODE_MASTER.to_string());
        active_nodes.insert(NODE_OUT.to_string());

        {
            let event_targets: HashSet<&str> =
                self.events.iter().map(|e| e.target_id.as_str()).collect();
            for (node_id, config) in &self.nodes {
                let has_events = event_targets.contains(node_id.as_str());
                let is_explicitly_routed = self.explicitly_routed_sources.contains(node_id);
                let is_user_created = !default_params.contains_key(node_id);
                let is_param_overridden = default_params
                    .get(node_id)
                    .is_some_and(|dp| dp != &config.params);

                if has_events || is_explicitly_routed || is_user_created || is_param_overridden {
                    active_nodes.insert(node_id.clone());
                }
            }
        }

        for stmt in &ast.body {
            if let Statement::Declaration { name, .. } = stmt
                && name != "harmony"
            {
                active_nodes.insert(name.clone());
            }
        }
        active_nodes.remove("harmony");

        self.finalize_active_topology(&mut active_nodes);
        let resolved_macro_bindings = self.finalize_macro_bindings(&env);

        let mut max_end_beat =
            pre_mute_max_end_beat.max(self.current_loop_duration.max(self.beats_per_bar));
        if self.events.len() != events_len_at_pre_mute {
            for evt in &self.events {
                if is_non_extending_boundary_event(evt) {
                    continue;
                }
                let dur = evt
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                let end_beat = evt.time_in_beats + dur;
                if end_beat > max_end_beat {
                    max_end_beat = end_beat;
                }
            }
        }

        self.apply_arrangement_and_section_focus(&mut max_end_beat);

        self.finalize_section_bpm_restore_events(max_end_beat);
        self.clamp_negative_event_times_in_place();
        self.finalize_sung_voice_phrases();
        self.finalize_harmony_ssot_and_diagnostics(max_end_beat);
        if let Some(ref sec_target) = self.entry_section {
            let clean = sec_target.trim_start_matches('#').trim_start_matches(':');
            if let Some((_, &(start_b, _))) = self
                .recorded_sections
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(clean))
            {
                self.entry_beat = start_b;
            }
        }

        let mut compiled = CompiledGraph {
            bpm: self.bpm,
            root: self.root.clone(),
            scale: self.scale.clone(),
            nodes: self.nodes.clone(),
            connections: self.connections.clone(),
            events: core::mem::take(&mut self.events),
            loop_length_beats: max_end_beat,
            loop_region_beats: self.loop_region_beats,
            loop_enabled: self.loop_enabled,
            entry_beat: self.entry_beat,
            markers: self.markers.clone(),
            sections: self.recorded_sections.clone(),
            section_time_scales: self.section_time_scales.clone(),
            sample_buffers: self.sample_buffers.clone(),
        };
        compiled.set_macro_bindings(&resolved_macro_bindings);
        if let Some(ref live_block) = self.live_block {
            compiled.set_live_block(live_block);
        }
        compiled
    }

    /// Guarantees that every compiled graph terminates in a `MasterBus` with an active
    /// DC-blocker and true-peak safety limiter, even when a script assigns a non-`MasterBus`
    /// node to `master` (e.g. `master = Amplifier(...)`, `master = TapeEffect(...)`) or
    /// chains effects downstream of `master` (`master = MasterBus().eq(...)`, `k -> master -> fx`).
    ///
    /// Returns `Some(alias_id)` when a custom `master` node was re-aliased ahead of a transparent
    /// terminal safety `MasterBus`, or `None` when `master` was already a terminal `MasterBus`.
    fn collect_audio_downstream(&self, seed_id: &str) -> HashSet<String> {
        let mut set: HashSet<String> = HashSet::new();
        set.insert(seed_id.to_string());
        let mut grew = true;
        while grew {
            grew = false;
            for conn in &self.connections {
                if !conn.is_modulation
                    && (conn.target_param.is_none()
                        || matches!(conn.target_param.as_deref(), Some("carrier" | "modulator")))
                    && !self
                        .nodes
                        .get(&conn.target_id)
                        .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type))
                    && set.contains(&conn.source_id)
                    && set.insert(conn.target_id.clone())
                {
                    grew = true;
                }
            }
        }
        set
    }

    fn ensure_terminal_master_safety_limiter(&mut self) -> Option<String> {
        let user_master_prefix = crate::types::constants::NODE_USER_MASTER_PREFIX;

        let master_needs_wrap = self.nodes.get(NODE_MASTER).is_some_and(|master_cfg| {
            let is_non_master_bus =
                crate::audio_engine_bridge::resolve_canonical_module(&master_cfg.module_type)
                    != crate::types::constants::MODULE_MASTER_BUS;
            let has_audio_downstream = self.connections.iter().any(|c| {
                c.source_id == NODE_MASTER
                    && !c.is_modulation
                    && c.target_id != NODE_MASTER
                    && (c.target_param.is_none()
                        || matches!(c.target_param.as_deref(), Some("carrier" | "modulator")))
                    && !self
                        .nodes
                        .get(&c.target_id)
                        .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type))
            });
            is_non_master_bus || has_audio_downstream
        });
        let chained_entry = if master_needs_wrap {
            None
        } else {
            self.custom_master_entry
                .as_ref()
                .filter(|id| id.as_str() != NODE_MASTER && self.nodes.contains_key(*id))
                .cloned()
        };
        if !master_needs_wrap && chained_entry.is_none() {
            return None;
        }

        let mut alias_id = user_master_prefix.to_string();
        let mut suffix: usize = 1;
        while self.nodes.contains_key(&alias_id) {
            alias_id = alloc::format!("{user_master_prefix}_{suffix}");
            suffix += 1;
        }

        let source_to_alias = chained_entry.as_deref().unwrap_or(NODE_MASTER);
        let entry_downstream = chained_entry
            .as_deref()
            .map(|id| self.collect_audio_downstream(id));
        if let Some(mut user_master) = self.nodes.remove(source_to_alias) {
            user_master.id.clone_from(&alias_id);
            self.nodes.insert(alias_id.clone(), user_master);
        }
        for conn in &mut self.connections {
            if conn.source_id == source_to_alias {
                conn.source_id.clone_from(&alias_id);
            }
            if conn.target_id == source_to_alias {
                conn.target_id.clone_from(&alias_id);
            } else if let Some(ref down) = entry_downstream
                && conn.target_id == NODE_MASTER
                && !conn.is_modulation
                && !down.contains(&conn.source_id)
            {
                conn.target_id.clone_from(&alias_id);
            }
        }
        for evt in &mut self.events {
            if evt.target_id == source_to_alias {
                evt.target_id.clone_from(&alias_id);
            }
        }

        // Neutral tonal params: zero EQ/comp/loudness coloration, only DC-block + safety limiter.
        kits::neutralize_master_tonal(&mut self.nodes);
        Some(alias_id)
    }

    pub(crate) fn finalize_active_topology(&mut self, active_nodes: &mut HashSet<String>) {
        if let Some(ref entry_id) = self.custom_master_entry
            && self.nodes.contains_key(entry_id)
        {
            active_nodes.insert(entry_id.clone());
        }
        let mut changed = true;
        while changed {
            changed = false;
            for conn in &self.connections {
                if active_nodes.contains(&conn.source_id)
                    && !conn.is_modulation
                    && active_nodes.insert(conn.target_id.clone())
                {
                    changed = true;
                }
                if active_nodes.contains(&conn.target_id)
                    && conn.is_modulation
                    && active_nodes.insert(conn.source_id.clone())
                {
                    changed = true;
                }
                if active_nodes.contains(&conn.source_id)
                    && conn.is_modulation
                    && active_nodes.insert(conn.target_id.clone())
                {
                    changed = true;
                }
                if active_nodes.contains(&conn.target_id)
                    && conn.target_param.is_some()
                    && !conn.is_modulation
                    && active_nodes.insert(conn.source_id.clone())
                {
                    changed = true;
                }
            }
        }

        self.nodes.retain(|id, _| active_nodes.contains(id));
        self.connections
            .retain(|c| active_nodes.contains(&c.source_id) && active_nodes.contains(&c.target_id));

        let wrapped_custom_master_id = self.ensure_terminal_master_safety_limiter();
        let wrapped_custom_master = wrapped_custom_master_id.is_some();

        // Any node downstream of the user's custom master (including `__user_master` itself) must
        // terminate at the safety `MasterBus` (`NODE_MASTER`); all other dangling tracks/buses must
        // feed `__user_master` so implicit routing never bypasses a custom `master`/`out` stage.
        let downstream_of_user_master = wrapped_custom_master_id
            .as_deref()
            .map_or_else(HashSet::new, |alias_id| {
                self.collect_audio_downstream(alias_id)
            });

        let mut sorted_node_ids: Vec<String> = self.nodes.keys().cloned().collect();
        sorted_node_ids.sort();
        for node_id in &sorted_node_ids {
            let Some(config) = self.nodes.get(node_id) else {
                continue;
            };
            let canonical =
                crate::audio_engine_bridge::resolve_canonical_module(&config.module_type);
            if node_id != NODE_MASTER
                && !crate::audio_engine_bridge::is_control_or_utility_module(&canonical)
                && !self.connections.iter().any(|c| {
                    &c.source_id == node_id
                        && !c.is_modulation
                        && (c.target_param.is_none()
                            || matches!(c.target_param.as_deref(), Some("carrier" | "modulator")))
                        && !c.target_id.contains("_send_")
                        && !self.nodes.get(&c.target_id).is_some_and(|n| {
                            routing_graph::is_non_audio_sink_module(&n.module_type)
                        })
                })
            {
                let target_sink = match wrapped_custom_master_id.as_deref() {
                    Some(alias_id) if !downstream_of_user_master.contains(node_id) => alias_id,
                    _ => NODE_MASTER,
                };
                self.connections.push(AudioConnection {
                    source_id: node_id.clone(),
                    source_port: None,
                    target_id: target_sink.to_string(),
                    is_modulation: false,
                    target_param: None,
                    mod_amount: None,
                    mod_offset: None,
                    mod_via: None,
                });
            }
        }

        if !wrapped_custom_master {
            if self.mastering_raw || self.automix_off {
                kits::neutralize_master_tonal(&mut self.nodes);
            } else if let Some(preset) = self.mastering_preset {
                kits::ensure_master_bus(&mut self.nodes);
                // An explicit `master = MasterBus(preset: ...)` always wins over the character
                // preset implied by `mastering:`; the directive then only selects the gate target.
                if let Some(master) = self.nodes.get_mut(NODE_MASTER)
                    && !master.params.contains_key(MASTER_PRESET_PARAM)
                {
                    master
                        .params
                        .insert(MASTER_PRESET_PARAM.to_string(), serde_json::json!(preset));
                }
            }
        }
        if let Some(ref target) = self.mastering_target
            && let Some(master) = self.nodes.get_mut(NODE_MASTER)
        {
            master
                .params
                .insert("mastering_target".to_string(), serde_json::json!(target));
        }

        let skip_automix = wrapped_custom_master
            || self.automix_off
            || (self.mastering_raw && self.mix_block.is_some());
        if !skip_automix {
            mix_master::interpose_default_mix_master_with_options(
                &mut self.nodes,
                &mut self.connections,
                &mut self.diagnostics,
                self.bpm,
                self.mix_block.is_some(),
            );
        }
        self.finalize_mix_master_gain();
        if (self.tuning_a4_hz - 440.0).abs() > 1e-6
            && let Some(master) = self.nodes.get_mut(NODE_MASTER)
        {
            master.params.insert(
                "tuning_a4_hz".to_string(),
                serde_json::json!(self.tuning_a4_hz),
            );
        }
        if let Some(seed) = self.song_seed {
            let seed_param = crate::audio_engine_bridge::drum_params::PARAM_SEED;
            let normalized_seed =
                f64::from(crate::audio_engine_bridge::drum_params::normalize_drum_seed_u64(seed));
            for config in self.nodes.values_mut() {
                if crate::audio_engine_bridge::resolve_canonical_module(&config.module_type)
                    == crate::types::constants::MODULE_DRUM_MACHINE
                    && !config.params.contains_key(seed_param)
                {
                    config
                        .params
                        .insert(seed_param.to_string(), serde_json::json!(normalized_seed));
                }
            }
        }
    }

    /// Builds a [`CompiledGraph`] snapshot of the evaluator's current audio state.
    /// If `target_name` is `Some(target)` (and not "master"/"out"), isolates that specific target:
    /// keeping only events targeting that node and downstream connections from it.
    #[must_use]
    pub fn build_compiled_graph_for_target(&self, target_name: Option<&str>) -> CompiledGraph {
        let mut cloned = self.clone();
        cloned.expand_bus_member_events();
        cloned.inject_song_idle_aux_carrier_triggers();
        cloned.mirror_envelope_modulator_triggers();

        let clean_target = target_name.and_then(|t| {
            let clean = t.trim_start_matches('#').trim_start_matches(':');
            if clean.eq_ignore_ascii_case("master") || clean.eq_ignore_ascii_case("out") {
                None
            } else {
                Some(clean.to_string())
            }
        });

        let mut default_nodes = HashMap::new();
        let mut default_conns = Vec::new();
        kits::load_default_toolkit(&mut default_nodes, &mut default_conns);
        let default_params: HashMap<String, HashMap<String, serde_json::Value>> = default_nodes
            .iter()
            .map(|(k, v)| (k.clone(), v.params.clone()))
            .collect();

        let mut active_nodes: HashSet<String> = HashSet::new();
        active_nodes.insert(NODE_MASTER.to_string());
        active_nodes.insert(NODE_OUT.to_string());

        if let Some(ref target) = clean_target {
            let root_gen =
                routing_graph::find_root_generator(target, &cloned.nodes, &cloned.connections);
            let mut target_chain: HashSet<String> = HashSet::from([root_gen, target.clone()]);
            let mut changed = true;
            while changed {
                changed = false;
                for conn in &cloned.connections {
                    if !conn.is_modulation
                        && conn.target_param.is_none()
                        && target_chain.contains(&conn.source_id)
                        && !crate::types::constants::is_terminal_node(&conn.target_id)
                        && target_chain.insert(conn.target_id.clone())
                    {
                        changed = true;
                    }
                }
            }
            let mut upstream_aux: HashSet<String> = HashSet::new();
            for conn in &cloned.connections {
                if target_chain.contains(&conn.target_id)
                    && !target_chain.contains(&conn.source_id)
                    && (conn.is_modulation
                        || matches!(
                            conn.target_param.as_deref(),
                            Some("carrier" | "modulator" | "sidechain" | "sc")
                        ))
                {
                    upstream_aux.insert(conn.source_id.clone());
                }
            }
            let mut up_changed = !upstream_aux.is_empty();
            while up_changed {
                up_changed = false;
                for conn in &cloned.connections {
                    if upstream_aux.contains(&conn.target_id)
                        && !target_chain.contains(&conn.source_id)
                        && upstream_aux.insert(conn.source_id.clone())
                    {
                        up_changed = true;
                    }
                }
            }
            let mut chain_nodes = target_chain.clone();
            chain_nodes.extend(upstream_aux);
            cloned.connections.retain(|c| {
                let dst_ok = chain_nodes.contains(&c.target_id)
                    || (target_chain.contains(&c.source_id)
                        && crate::types::constants::is_terminal_node(&c.target_id));
                chain_nodes.contains(&c.source_id) && dst_ok
            });
            cloned.events.retain(|e| chain_nodes.contains(&e.target_id));
            active_nodes.extend(chain_nodes);
        } else {
            for (node_id, config) in &cloned.nodes {
                let has_events = cloned.events.iter().any(|e| &e.target_id == node_id);
                let is_explicitly_routed = cloned.explicitly_routed_sources.contains(node_id);
                let is_user_created = !default_params.contains_key(node_id);
                let is_param_overridden = default_params
                    .get(node_id)
                    .is_some_and(|dp| dp != &config.params);

                if has_events || is_explicitly_routed || is_user_created || is_param_overridden {
                    active_nodes.insert(node_id.clone());
                }
            }
        }

        cloned.finalize_active_topology(&mut active_nodes);
        cloned.clamp_negative_event_times_in_place();

        let mut max_end_beat = cloned.current_loop_duration;
        for evt in &cloned.events {
            if is_non_extending_boundary_event(evt) {
                continue;
            }
            let dur = evt
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0);
            let end_beat = evt.time_in_beats + dur;
            if end_beat > max_end_beat {
                max_end_beat = end_beat;
            }
        }

        cloned.finalize_sung_voice_phrases();

        CompiledGraph {
            bpm: cloned.bpm,
            root: cloned.root,
            scale: cloned.scale,
            nodes: cloned.nodes,
            connections: cloned.connections,
            events: cloned.events,
            loop_length_beats: max_end_beat.max(cloned.beats_per_bar),
            loop_region_beats: cloned.loop_region_beats,
            loop_enabled: cloned.loop_enabled,
            entry_beat: cloned.entry_beat,
            markers: cloned.markers,
            sections: cloned.recorded_sections,
            section_time_scales: cloned.section_time_scales,
            sample_buffers: cloned.sample_buffers,
        }
    }

    /// Builds a [`CompiledGraph`] snapshot of the evaluator's current audio state,
    /// running active node pruning, auto-connect to master, and master mix interposition.
    #[must_use]
    pub fn build_compiled_graph(&self) -> CompiledGraph {
        self.build_compiled_graph_for_target(None)
    }

    /// Emit a located warning for a deprecated construct (SPEC §0.3 D1/D2/D3) or a misused glyph
    /// context (SPEC §0.6).
    pub(crate) fn push_deprecation_warning(&mut self, message: &str, loc: &SourceLocation) {
        self.diagnostics.push(Diagnostic::new(
            message.to_string(),
            loc.line,
            loc.column,
            SEVERITY_WARNING,
        ));
    }
}

pub(crate) mod strict_diagnostics;

pub mod audio_tracks;
mod aux_carrier_triggers;
pub mod bounce;
pub mod consolidate_and_freeze;
pub(crate) mod decibels;
pub(crate) mod declarations_and_pipes;
pub(crate) mod mix;
pub use bounce::*;
pub mod live;
pub(crate) mod pipes;
pub(crate) mod positional_args;
pub(crate) mod statements;

#[cfg(test)]
mod tests;
