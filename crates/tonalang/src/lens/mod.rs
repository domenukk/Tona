//! Direct-AST Surgical Span Lens & Bi-Directional Code Mutator for `Tona`.
//!
//! Projects `.tona` source code into touch-friendly interactive lenses (in-code value scrubbers,
//! melodic piano-roll sequences, drum/Euclidean matrices, arrangement sections, and FX chains)
//! with exact byte spans, and performs surgical byte-range mutations that preserve all comments,
//! formatting, and surrounding code.

pub mod arrangement_and_fx;
pub mod curves;
pub mod device_args;
pub mod devices;
pub mod drums;
mod imported_graph_lens;
pub(crate) mod incremental;
pub(crate) mod incremental_song;
pub mod mix;
pub mod modulators;
pub mod module_params;
pub mod pattern_vars;
pub mod piano_roll;
pub mod presets;
pub mod sidechain;
pub mod surgical_rewrites;
pub mod tonarack_patch;
pub mod track_groups;
pub mod track_stems;
pub mod values;
pub mod workspace;

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

pub use self::{
    arrangement_and_fx::{
        ChainedEffectLens, InstrumentRoutingLens, ModuleCatalogEntry, ModuleParameterSpec,
        SectionLens, add_section_in_script, bake_punch_in_fx, delete_section_in_script,
        duplicate_section, extract_meter_beats_per_bar, extract_sections_and_routing,
        get_module_library_catalog, insert_effect_into_chain, is_bus_module_type,
        remove_effect_from_chain, rename_section_in_script, reorder_sections, resize_section_beats,
        sanitize_section_slug, spawn_instrument_in_script,
    },
    curves::{
        EqBandId, EqBandLens, TrackAdsrLens, TrackEqLens, TrackFilterLens, extract_track_adsr_lens,
        extract_track_curves_with_tokens, extract_track_eq_lens, extract_track_filter_lens,
        format_dimensionless, format_frequency_hz, format_gain_db_value, format_time_ms,
        update_track_adsr, update_track_eq_band, update_track_filter,
    },
    device_args::{
        ArgValue, DeviceArgError, DeviceCall, format_arg_value, list_device_calls,
        reset_device_arg, set_device_arg,
    },
    devices::{
        ChainedDeviceLens, DeviceTarget, TrackDeviceChainLens, canonical_fx_chain_method,
        canonical_fx_constructor_name, extract_track_device_chain,
        extract_track_device_chain_with_tokens, insert_device_in_chain,
        is_base_constructor_bypassed, remove_device_from_chain, reorder_device_in_chain,
        toggle_device_bypass, toggle_device_bypass_at_studio_slot,
    },
    drums::{
        DrumPatternLens, DrumRackLens, DrumRackPadLens, DrumStepCell, DrumStepState,
        bind_drum_rack_pad_sample, extract_drum_patterns, extract_drum_racks, set_drum_euclidean,
        set_drum_groove_template, set_drum_pattern_bars, set_drum_pattern_swing,
        set_drum_rack_pad_mute_solo, set_drum_rack_pad_param, set_drum_step_cell,
        set_drum_step_flam,
    },
    mix::{
        TrackMixMutation, align_mix_rows, extract_active_track_idents, find_mix_block_span,
        find_mix_block_span_with_ast, format_clean_pan, format_gain_db, format_mix_block_rows,
        get_mix_block_rows, get_mix_block_rows_with_ast, materialize_and_update_mix,
        materialize_default_mix_block, parse_mix_rows_from_snippet, update_mix_row,
    },
    modulators::{
        ModulationRouteLens, ModulatorDeclarationLens, ModulatorKind, ModulatorSystemLens,
        TrackModulatorLens, add_modulation_cable, add_modulator_declaration,
        attach_modulator_to_param, extract_modulation_routes, extract_modulators,
        extract_track_modulators, extract_track_modulators_from_system, remove_modulation_cable,
        remove_modulation_route, remove_modulator, remove_modulator_declaration,
        set_modulation_depth,
    },
    module_params::{
        ModuleParamError, ModuleParamKind, ModuleParamSchema, NumberParam, NumberRange,
        NumberResolution, ParamScale, ParamValueUnit, PathKind, canonical_module_name,
        find_module_param, module_param_for_id, module_param_schema, param_name_for_id,
    },
    piano_roll::{
        MelodicSequenceLens, MidiRecordMode, PianoRollNoteEdit, PianoRollPitch, PianoRollStep,
        PolyphonicNoteFieldUpdate, RecordedMidiNote, append_piano_roll_step,
        compute_piano_roll_pitch_rows, extract_melodic_sequences, extract_script_root_and_scale,
        fix_progression_loops_in_source, record_polyphonic_midi_notes, remove_polyphonic_note,
        set_melodic_grid_division, set_melodic_sequence_bar_count, set_step_melodic_ratchet,
        set_step_micro_timing_nudge, sync_polyphonic_step, transpose_melodic_sequence,
        update_piano_roll_step, update_polyphonic_note_fields, upsert_polyphonic_note,
    },
    presets::{
        DevicePreset, DevicePresetTarget, apply_device_preset, apply_device_preset_at_studio_slot,
        extract_device_preset_args, extract_device_preset_args_from_chain,
        get_factory_device_presets, save_device_as_preset_snippet,
    },
    sidechain::{
        extract_all_pipe_sidechain_routes, extract_sidechain_from_args_text,
        extract_sidechain_source, list_available_sidechain_sources,
        list_available_sidechain_sources_with_ast, match_pipe_sidechain_route,
        set_sidechain_source,
    },
    surgical_rewrites::{
        SampleChopLens, set_sample_slice_markers_in_source, set_sample_warp_mode_in_source,
        slice_sample_to_drum_rack_in_source, swap_track_generator_in_source,
    },
    tonarack_patch::{
        SavedTonaRackPatch, extract_tonarack_patch_ref, is_tonarack_plugin_declaration,
        is_workspace_nam_model_key, is_workspace_patch_sidecar_key, is_workspace_sidecar_asset_key,
        preserve_workspace_companion_files, preserve_workspace_patch_files,
        resolve_compiled_graph_patches, resolve_compiled_graph_patches_in_memory,
        resolve_tonarack_patch_json, resolve_tonarack_patch_json_in_memory,
        save_tonarack_patch_sidecar, upsert_tonarack_patch_ref,
    },
    track_groups::{
        TrackGroupLens, create_section_variation_in_source, delete_tracks_in_source,
        extract_track_groups, group_tracks_into_folder_bus_ast, list_declared_buses_ast,
        remove_track_from_folder_bus_in_source, route_track_to_bus_in_source_multiline_safe,
        set_tracks_color_in_source, ungroup_folder_bus_in_source, unmute_all_tracks_in_source,
    },
    track_stems::{
        ScopedStatement, StatementMergeKey, apply_workspace_byte_range_edit_to_source,
        apply_workspace_file_edit_to_source, cleanup_removed_fx_declaration,
        delete_song_automation_point_in_source, diff_workspace_files,
        extract_lane_source_from_main, normalize_track_stem_key, remove_modulator_lfo_from_source,
        sanitize_inserted_fx_source, update_modulator_depth_in_source, update_scale_in_source,
        upsert_live_scene_follow_action_in_source, upsert_modulator_lfo_in_source,
        workspace_files_from_lane_workspace, workspace_files_from_source,
    },
    values::{
        InCodeTokenKind, InCodeValueLens, SUPPORTED_SCALES, apply_tag_selection, apply_value_scrub,
        extract_in_code_values, get_supported_scales, infer_parameter_bounds,
    },
    workspace::{
        FileSpanRef, TonaWorkspaceLens, move_audio_clip_start, slip_audio_clip_offset,
        split_audio_clip_at_beat,
    },
};
use crate::{
    CompileResult, compile,
    completion::{get_completions_at, get_semantic_tokens_with_tokens},
    lexer::Lexer,
    types::{CompletionItem, Diagnostic, SemanticToken},
};

/// Exact byte-offset and 1-indexed line/column span in `.tona` source code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByteSpan {
    /// Inclusive 0-indexed start byte offset in UTF-8 source.
    pub start_byte: usize,
    /// Exclusive 0-indexed end byte offset in UTF-8 source.
    pub end_byte: usize,
    /// 1-indexed line number of the start of the span.
    pub line: usize,
    /// 1-indexed column number of the start of the span.
    pub column: usize,
}

/// Result of a surgical byte-span code edit on a `.tona` script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurgicalEditResult {
    /// Updated full `.tona` source text after applying the surgical replacement.
    pub new_source: String,
    /// Inclusive start byte offset in the prior source that was replaced.
    pub edit_start_byte: usize,
    /// Exclusive end byte offset in the prior source that was replaced.
    pub edit_end_byte: usize,
    /// Replacement snippet inserted into `[edit_start_byte..edit_end_byte]`.
    pub replacement_text: String,
    /// Compiler diagnostics produced by validating `new_source`.
    pub diagnostics: Vec<Diagnostic>,
}

/// Structured AST projection of a `VideoOut(...)` stage declaration (`SPEC.md` §15).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoStageLens {
    /// Active visual scene/preset identifier (e.g. `"synthwave_canyon"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// Spectrum analyzer layout mode (e.g. `"polar_ring"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spectrum_mode: Option<String>,
    /// Oscilloscope geometry mode (e.g. `"octagon_portal"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_mode: Option<String>,
    /// Color palette theme (e.g. `"cyberpunk"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_theme: Option<String>,
    /// Kaleidoscope/mirror symmetry mode (e.g. `"quad"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror_mode: Option<String>,
    /// Post-processing bloom intensity (`0.0..=1.0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bloom: Option<f64>,
    /// Kaleidoscope symmetry depth (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kaleidoscope: Option<f64>,
    /// Audio reactivity sensitivity (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactivity: Option<f64>,
    /// Stage camera zoom factor (`0.25..=4.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
    /// Chromatic aberration intensity (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aberration: Option<f64>,
    /// Beat-synced strobe intensity (`0.0..=1.0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strobe: Option<f64>,
}

/// Unified Direct-AST Lens projecting a `.tona` document into interactive studio surfaces.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TonaDocumentLens {
    /// Active song tempo in BPM.
    pub bpm: f64,
    /// Active song root note (e.g. `"C3"`).
    pub root: String,
    /// Active song scale name (e.g. `"minor"` or `"dorian"`).
    pub scale: String,
    /// Dynamic scale-locked Piano Roll pitch rows (high-to-low) computed from `root` and `scale`.
    pub scale_pitches: Vec<PianoRollPitch>,
    /// Dynamic chromatic 12-TET Piano Roll pitch rows (high-to-low) centered around `root`.
    pub chromatic_pitches: Vec<PianoRollPitch>,
    /// Full semantic token stream for syntax highlighting.
    pub semantic_tokens: Vec<SemanticToken>,
    /// Compiler and linter diagnostics for inline gutter/squiggly display.
    pub diagnostics: Vec<Diagnostic>,
    /// All touch-scrubbable numeric literals, units, and `#tag` values in the script.
    pub in_code_values: Vec<InCodeValueLens>,
    /// All melodic sequences (`.play`, `.melody`, `.notes`, `.riff`, `.arp`, `.chords`, or bare `track [...]`) projected for the Piano Roll.
    pub melodic_sequences: Vec<MelodicSequenceLens>,
    /// All percussion/drum patterns (`.step`, `.four`, `.euclid`, or bare `track [...]`) projected for the Drum Matrix.
    pub drum_patterns: Vec<DrumPatternLens>,
    /// All multi-pad `DrumRack` declarations (`C1..D#2`, 16 pads each) projected for the Drum Pad Editor (`M39.8`).
    #[serde(default)]
    pub drum_racks: Vec<DrumRackLens>,
    /// All arrangement sections (`section`, `at`, `loop`, `intro`, `drop`, etc.) for the Live Arranger.
    pub sections: Vec<SectionLens>,
    /// All declared instruments and their piped FX chains (`>`) for the Live FX Rack.
    pub instruments: Vec<InstrumentRoutingLens>,
    /// Chained device chains (`lead = Saw().lpf().reverb()`) extracted per track (`M4.4`).
    #[serde(default)]
    pub device_chains: Vec<TrackDeviceChainLens>,
    /// 4-band Parametric EQ curves extracted per track (`M4.5`).
    #[serde(default)]
    pub eq_lenses: Vec<TrackEqLens>,
    /// Filter frequency response curves extracted per track (`M4.5`).
    #[serde(default)]
    pub filter_lenses: Vec<TrackFilterLens>,
    /// ADSR envelopes extracted per track (`M4.5`).
    #[serde(default)]
    pub adsr_lenses: Vec<TrackAdsrLens>,
    /// Modulator declarations and routing system (`M4.7`).
    #[serde(default)]
    pub modulators: ModulatorSystemLens,
    /// Active modulation routing cables (`M4.7`).
    #[serde(default)]
    pub modulation_routes: Vec<ModulationRouteLens>,
    /// Per-track modulator bindings (`M4.7`).
    #[serde(default)]
    pub track_modulators: Vec<TrackModulatorLens>,
    /// Canonical `mix { }` channel strip rows (`M4.6`).
    #[serde(default)]
    pub mix_rows: Vec<crate::ast::MixRow>,
    /// Folder `Bus(a, b, ...)` (single- or multi-line) and scoped `name = kit { ... }` groups.
    #[serde(default)]
    pub track_groups: Vec<TrackGroupLens>,
    /// Built-in factory device presets (`M4.8`).
    #[serde(default)]
    pub factory_presets: Vec<DevicePreset>,
    /// Active base preset arguments per track (`M4.8`).
    #[serde(default)]
    pub active_preset_args: Vec<(String, String)>,
    /// Active cross-track sidechain routes `(target_track, target_device, source_track)` (`M4.9`).
    #[serde(default)]
    pub sidechain_routes: Vec<(String, String, String)>,
    /// Declared tracks available as sidechain trigger sources (`M4.9`).
    #[serde(default)]
    pub available_sidechain_sources: Vec<String>,
    /// Optional loop region `(start_beat, end_beat)` from `song { loop start..end }` or `loop: start..end`.
    #[serde(default)]
    pub loop_region_beats: Option<(f64, f64)>,
    /// Whether looping is enabled (`song { loop start..end [off] }`).
    #[serde(default)]
    pub loop_enabled: bool,
    /// Authoritative entry beat from `song { marker <pos> "entry" }` or `entry: <bar>`.
    #[serde(default)]
    pub entry_beat: f64,
    /// Timeline markers `(beat, label)` from `song { marker <pos> "label" }`.
    #[serde(default)]
    pub markers: Vec<(f64, String)>,
    /// Optional `VideoOut(...)` stage configuration extracted from the AST (`SPEC.md` §15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_stage: Option<VideoStageLens>,
}

impl TonaDocumentLens {
    /// Projects custom `.slice([...])` markers and `warp:` modes per sampler/audio track (`M41.9`).
    #[must_use]
    pub fn sample_chops(&self) -> Vec<SampleChopLens> {
        surgical_rewrites::extract_sample_chop_lenses_from_doc(self)
    }
}

impl Serialize for TonaDocumentLens {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct as _;

        let sample_chops = self.sample_chops();
        let field_count = 28 + usize::from(self.video_stage.is_some());
        let mut s = serializer.serialize_struct("TonaDocumentLens", field_count)?;
        s.serialize_field("bpm", &self.bpm)?;
        s.serialize_field("root", &self.root)?;
        s.serialize_field("scale", &self.scale)?;
        s.serialize_field("scale_pitches", &self.scale_pitches)?;
        s.serialize_field("chromatic_pitches", &self.chromatic_pitches)?;
        s.serialize_field("semantic_tokens", &self.semantic_tokens)?;
        s.serialize_field("diagnostics", &self.diagnostics)?;
        s.serialize_field("in_code_values", &self.in_code_values)?;
        s.serialize_field("melodic_sequences", &self.melodic_sequences)?;
        s.serialize_field("drum_patterns", &self.drum_patterns)?;
        s.serialize_field("drum_racks", &self.drum_racks)?;
        s.serialize_field("sample_chops", &sample_chops)?;
        s.serialize_field("sections", &self.sections)?;
        s.serialize_field("instruments", &self.instruments)?;
        s.serialize_field("device_chains", &self.device_chains)?;
        s.serialize_field("eq_lenses", &self.eq_lenses)?;
        s.serialize_field("filter_lenses", &self.filter_lenses)?;
        s.serialize_field("adsr_lenses", &self.adsr_lenses)?;
        s.serialize_field("modulators", &self.modulators)?;
        s.serialize_field("modulation_routes", &self.modulation_routes)?;
        s.serialize_field("track_modulators", &self.track_modulators)?;
        s.serialize_field("mix_rows", &self.mix_rows)?;
        s.serialize_field("track_groups", &self.track_groups)?;
        s.serialize_field("factory_presets", &self.factory_presets)?;
        s.serialize_field("active_preset_args", &self.active_preset_args)?;
        s.serialize_field("sidechain_routes", &self.sidechain_routes)?;
        s.serialize_field(
            "available_sidechain_sources",
            &self.available_sidechain_sources,
        )?;
        s.serialize_field("loop_region_beats", &self.loop_region_beats)?;
        s.serialize_field("loop_enabled", &self.loop_enabled)?;
        s.serialize_field("entry_beat", &self.entry_beat)?;
        s.serialize_field("markers", &self.markers)?;
        if let Some(ref vs) = self.video_stage {
            s.serialize_field("video_stage", vs)?;
        }
        s.end()
    }
}

const COMPILE_AND_LENS_LRU_SLOTS: usize = 8;

#[cfg(feature = "std")]
std::thread_local! {
    static LAST_COMPILE_CACHE: core::cell::RefCell<
        alloc::collections::VecDeque<(String, alloc::sync::Arc<CompileResult>)>
    > = const { core::cell::RefCell::new(alloc::collections::VecDeque::new()) };

    static LAST_LENS_CACHE: core::cell::RefCell<
        alloc::collections::VecDeque<(String, alloc::sync::Arc<TonaDocumentLens>)>
    > = const { core::cell::RefCell::new(alloc::collections::VecDeque::new()) };
}

#[cfg(not(feature = "std"))]
static LAST_COMPILE_CACHE_NO_STD: spin::Mutex<
    alloc::collections::VecDeque<(String, alloc::sync::Arc<CompileResult>)>,
> = spin::Mutex::new(alloc::collections::VecDeque::new());

#[cfg(not(feature = "std"))]
static LAST_LENS_CACHE_NO_STD: spin::Mutex<
    alloc::collections::VecDeque<(String, alloc::sync::Arc<TonaDocumentLens>)>,
> = spin::Mutex::new(alloc::collections::VecDeque::new());

fn lru_get_arc<T>(
    q: &mut alloc::collections::VecDeque<(String, alloc::sync::Arc<T>)>,
    source: &str,
) -> Option<alloc::sync::Arc<T>> {
    let pos = q.iter().position(|(cached_src, _)| cached_src == source)?;
    let entry = q.remove(pos)?;
    let arc = alloc::sync::Arc::clone(&entry.1);
    q.push_back(entry);
    Some(arc)
}

fn lru_put_arc<T>(
    q: &mut alloc::collections::VecDeque<(String, alloc::sync::Arc<T>)>,
    source: &str,
    arc: &alloc::sync::Arc<T>,
) {
    q.retain(|(cached_src, _)| cached_src != source);
    if q.len() >= COMPILE_AND_LENS_LRU_SLOTS {
        q.pop_front();
    }
    q.push_back((source.to_string(), alloc::sync::Arc::clone(arc)));
}

/// Peeks at the bounded LRU compile cache without compiling on a miss (`M40.8`).
#[must_use]
pub(crate) fn peek_cached_compile(source: &str) -> Option<alloc::sync::Arc<CompileResult>> {
    #[cfg(feature = "std")]
    {
        LAST_COMPILE_CACHE.with(|cache| lru_get_arc(&mut cache.borrow_mut(), source))
    }
    #[cfg(not(feature = "std"))]
    {
        lru_get_arc(&mut LAST_COMPILE_CACHE_NO_STD.lock(), source)
    }
}

/// Fast-path surgical `mix { }` row mutator slicing only the `mix { }` block (`M40.8`).
///
/// # Errors
/// Returns an error message if `mix { }` cannot be located, materialized, or parsed.
pub fn update_mix_row_fast(
    source: &str,
    track_id: &str,
    mutation: &TrackMixMutation,
) -> Result<String, String> {
    incremental::update_mix_row_fast_slice(source, track_id, mutation)
}

/// Compiles `source` or returns a zero-copy [`alloc::sync::Arc<CompileResult>`] from the
/// bounded LRU cache (`M40.8`, active in both `std` and `no_std` builds).
#[must_use]
pub fn compile_cached_arc(source: &str) -> alloc::sync::Arc<CompileResult> {
    #[cfg(feature = "std")]
    {
        if crate::capabilities::frozen_tracks::has_active_scope() {
            return alloc::sync::Arc::new(compile(source));
        }
        LAST_COMPILE_CACHE.with(|cache| {
            let incr = {
                let mut q = cache.borrow_mut();
                if let Some(hit) = lru_get_arc(&mut q, source) {
                    return hit;
                }
                incremental::try_incremental_bpm_compile(&q, source)
                    .or_else(|| incremental::try_incremental_mix_compile(&q, source))
                    .or_else(|| incremental_song::try_incremental_song_compile(&q, source))
            };
            let arc = alloc::sync::Arc::new(incr.unwrap_or_else(|| compile(source)));
            lru_put_arc(&mut cache.borrow_mut(), source, &arc);
            arc
        })
    }
    #[cfg(not(feature = "std"))]
    {
        let incr = {
            let mut q = LAST_COMPILE_CACHE_NO_STD.lock();
            if let Some(hit) = lru_get_arc(&mut q, source) {
                return hit;
            }
            incremental::try_incremental_bpm_compile(&q, source)
                .or_else(|| incremental::try_incremental_mix_compile(&q, source))
                .or_else(|| incremental_song::try_incremental_song_compile(&q, source))
        };
        let arc = alloc::sync::Arc::new(incr.unwrap_or_else(|| compile(source)));
        lru_put_arc(&mut LAST_COMPILE_CACHE_NO_STD.lock(), source, &arc);
        arc
    }
}

/// Compiles `source` or returns a clone of the cached [`CompileResult`] when `source` matches.
#[must_use]
pub fn compile_cached(source: &str) -> CompileResult {
    (*compile_cached_arc(source)).clone()
}

/// Compiles `source` with optional in-memory virtual `.tona` companion files, delegating directly
/// to [`compile_cached_arc`] when `workspace_files` has no virtual import entries.
#[must_use]
pub fn compile_cached_arc_with_virtual_files(
    source: &str,
    workspace_files: &alloc::collections::BTreeMap<String, String>,
) -> alloc::sync::Arc<CompileResult> {
    if !crate::evaluator::modules::virtual_files::has_virtual_import_files(workspace_files) {
        return compile_cached_arc(source);
    }
    alloc::sync::Arc::new(crate::compile_with_virtual_files(source, workspace_files))
}

/// Extracts a [`TonaDocumentLens`] using `workspace_files` for in-memory virtual `use "..."`
/// imports, delegating directly to [`extract_document_lens_arc`] when no companion files exist.
#[must_use]
pub fn extract_document_lens_arc_with_virtual_files(
    source: &str,
    workspace_files: &alloc::collections::BTreeMap<String, String>,
) -> alloc::sync::Arc<TonaDocumentLens> {
    if !crate::evaluator::modules::virtual_files::has_virtual_import_files(workspace_files) {
        return extract_document_lens_arc(source);
    }
    let compile_res = compile_cached_arc_with_virtual_files(source, workspace_files);
    alloc::sync::Arc::new(extract_document_lens_with_compile_result(
        source,
        &compile_res,
    ))
}

/// Extracts or returns a zero-copy [`alloc::sync::Arc<TonaDocumentLens>`] from the bounded
/// LRU cache (`M40.8`), avoiding redundant tokenization and lens passes in both `std` and `no_std`.
#[must_use]
pub fn extract_document_lens_arc(source: &str) -> alloc::sync::Arc<TonaDocumentLens> {
    #[cfg(feature = "std")]
    {
        LAST_LENS_CACHE.with(|cache| {
            if let Some(hit) = lru_get_arc(&mut cache.borrow_mut(), source) {
                return hit;
            }
            let compile_res = compile_cached_arc(source);
            let incr =
                incremental::try_incremental_tail_lens(&cache.borrow(), source, &compile_res);
            let built = alloc::sync::Arc::new(incr.unwrap_or_else(|| {
                extract_document_lens_with_compile_result(source, &compile_res)
            }));
            lru_put_arc(&mut cache.borrow_mut(), source, &built);
            built
        })
    }
    #[cfg(not(feature = "std"))]
    {
        {
            let mut q = LAST_LENS_CACHE_NO_STD.lock();
            if let Some(hit) = lru_get_arc(&mut q, source) {
                return hit;
            }
        }
        let compile_res = compile_cached_arc(source);
        let incr = {
            let q = LAST_LENS_CACHE_NO_STD.lock();
            incremental::try_incremental_tail_lens(&q, source, &compile_res)
        };
        let built =
            alloc::sync::Arc::new(incr.unwrap_or_else(|| {
                extract_document_lens_with_compile_result(source, &compile_res)
            }));
        lru_put_arc(&mut LAST_LENS_CACHE_NO_STD.lock(), source, &built);
        built
    }
}

/// Extracts the complete [`TonaDocumentLens`] from a `.tona` script source string.
#[must_use]
pub fn extract_document_lens(source: &str) -> TonaDocumentLens {
    (*extract_document_lens_arc(source)).clone()
}

/// Extracts the complete [`TonaDocumentLens`] from `source` and a pre-computed [`CompileResult`].
#[must_use]
pub fn extract_document_lens_with_compile_result(
    source: &str,
    compile_res: &CompileResult,
) -> TonaDocumentLens {
    let (mut bpm, root, mut scale, loop_region_beats, loop_enabled, entry_beat, markers) =
        compile_res.graph.as_ref().map_or_else(
            || {
                (
                    128.0,
                    "C3".to_string(),
                    "minor".to_string(),
                    None,
                    true,
                    0.0,
                    Vec::new(),
                )
            },
            |g| {
                (
                    g.bpm,
                    g.root.clone(),
                    g.scale.clone(),
                    g.loop_region_beats,
                    g.loop_enabled,
                    g.entry_beat,
                    g.markers.clone(),
                )
            },
        );

    let mut lexer = Lexer::new(source);
    let tokens = match lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Document lens lexer failed on partial source");
            Vec::new()
        }
    };
    let semantic_tokens = get_semantic_tokens_with_tokens(source, &tokens);

    let in_code_values = extract_in_code_values(source, &tokens);
    if compile_res.graph.is_none() {
        for val in &in_code_values {
            if val.param_name.eq_ignore_ascii_case("bpm")
                && let Some(n) = val.numeric_value
                && (20.0..=300.0).contains(&n)
            {
                bpm = n;
            } else if val.param_name.eq_ignore_ascii_case("scale") {
                scale = val.raw_text.trim_start_matches('#').to_string();
            }
        }
    }
    let (scale_pitches, chromatic_pitches) =
        piano_roll::compute_piano_roll_pitch_rows(&root, &scale);
    let melodic_sequences = extract_melodic_sequences(source, &tokens, &root, &scale);
    let (mut sections, mut instruments) = arrangement_and_fx::extract_sections_and_routing_with_ast(
        source,
        &tokens,
        compile_res.ast.as_ref(),
    );
    if let Some(ref graph) = compile_res.graph {
        imported_graph_lens::supplement_imported_sections_and_instruments(
            source,
            graph,
            &mut sections,
            &mut instruments,
        );
    }
    let drum_patterns =
        drums::extract_drum_patterns_with_instruments(source, &tokens, &instruments, 0);
    let drum_racks = extract_drum_racks(source, &tokens);
    let has_modulator_syntax = source.contains("lfo")
        || source.contains("Lfo")
        || source.contains("LFO")
        || source.contains("env_follow")
        || source.contains("EnvelopeFollower")
        || source.contains("macro ")
        || source.contains("Mod(")
        || source.contains("->");
    let modulators = if has_modulator_syntax {
        extract_modulators(source)
    } else {
        ModulatorSystemLens::default()
    };

    let mut device_chains = Vec::with_capacity(instruments.len());
    let mut eq_lenses = Vec::with_capacity(instruments.len());
    let mut filter_lenses = Vec::with_capacity(instruments.len());
    let mut adsr_lenses = Vec::with_capacity(instruments.len());
    let mut track_modulators = Vec::new();
    let mut active_preset_args = Vec::with_capacity(instruments.len());
    let mut sidechain_routes = Vec::new();
    let available_sidechain_sources =
        list_available_sidechain_sources_with_ast(source, compile_res.ast.as_ref(), "");

    let pipe_sidechain_routes = if source.contains("->") {
        extract_all_pipe_sidechain_routes(source)
    } else {
        Vec::new()
    };
    let has_any_sidechain_kw = !pipe_sidechain_routes.is_empty()
        || source.contains("sidechain")
        || source.contains("sc:")
        || source.contains("sc :");

    let decl_index = devices::index_top_level_track_decls(&tokens);
    let curve_index = curves::index_track_curve_declarations(source, &tokens);

    for inst in &instruments {
        let tid = &inst.instrument_id;
        match devices::extract_track_device_chain_indexed(source, &tokens, &decl_index, tid) {
            Ok(chain) => {
                if has_any_sidechain_kw {
                    for dev in &chain.devices {
                        if let Some(sc) = match_pipe_sidechain_route(
                            &pipe_sidechain_routes,
                            tid,
                            &dev.method_name,
                        )
                        .or_else(|| extract_sidechain_from_args_text(&dev.args_text))
                        {
                            sidechain_routes.push((tid.clone(), dev.method_name.clone(), sc));
                        }
                    }
                }
                match extract_device_preset_args_from_chain(&chain, tid, DevicePresetTarget::Base) {
                    Ok(args) => active_preset_args.push((tid.clone(), args)),
                    Err(err) => {
                        tracing::debug!(track = %tid, error = %err, "Skipped base device preset args");
                    }
                }
                device_chains.push(chain);
            }
            Err(err) => {
                if let Some(ref graph) = compile_res.graph
                    && inst.declaration_span.line == 0
                    && inst.declaration_span.end_byte == 0
                {
                    device_chains.push(imported_graph_lens::synthesize_imported_device_chain(
                        inst, graph,
                    ));
                } else {
                    tracing::debug!(track = %tid, error = %err, "Skipped track device chain extraction");
                }
            }
        }
        if let Some((eq, flt, adsr)) = curves::extract_track_curves_indexed(&curve_index, tid) {
            eq_lenses.push(eq);
            filter_lenses.push(flt);
            adsr_lenses.push(adsr);
        }
        if !modulators.declarations.is_empty() {
            track_modulators.extend(extract_track_modulators_from_system(&modulators, tid));
        }
        if has_any_sidechain_kw {
            for fx in &inst.effects {
                if let Some(sc) =
                    match_pipe_sidechain_route(&pipe_sidechain_routes, tid, &fx.module_type)
                        .or_else(|| extract_sidechain_source(source, tid, &fx.module_type))
                {
                    sidechain_routes.push((tid.clone(), fx.module_type.clone(), sc));
                }
            }
        }
    }

    let modulation_routes = modulators.routes.clone();
    let mix_rows = get_mix_block_rows_with_ast(source, compile_res.ast.as_ref())
        .map_or_else(Vec::new, |(rows, _)| rows);
    let track_groups = extract_track_groups(source, compile_res.ast.as_ref());
    let factory_presets = get_factory_device_presets("Reverb");
    let video_stage = surgical_rewrites::extract_video_stage_lens(source, compile_res.ast.as_ref());

    TonaDocumentLens {
        bpm,
        root,
        scale,
        scale_pitches,
        chromatic_pitches,
        semantic_tokens,
        diagnostics: compile_res.diagnostics.clone(),
        in_code_values,
        melodic_sequences,
        drum_patterns,
        drum_racks,
        sections,
        instruments,
        device_chains,
        eq_lenses,
        filter_lenses,
        adsr_lenses,
        modulators,
        modulation_routes,
        track_modulators,
        mix_rows,
        track_groups,
        factory_presets,
        active_preset_args,
        sidechain_routes,
        available_sidechain_sources,
        loop_region_beats,
        loop_enabled,
        entry_beat,
        markers,
        video_stage,
    }
}

pub(crate) fn floor_utf8_boundary(s: &str, index: usize) -> usize {
    let mut b = index.min(s.len());
    while b > 0 && !s.is_char_boundary(b) {
        b -= 1;
    }
    b
}

#[cfg(feature = "server")]
pub(crate) fn ceil_utf8_boundary(s: &str, index: usize) -> usize {
    let mut b = index.min(s.len());
    while b < s.len() && !s.is_char_boundary(b) {
        b += 1;
    }
    b
}

/// Computes context-aware touch completions at a 0-indexed byte cursor offset in `source`.
#[must_use]
pub fn get_touch_completions(source: &str, cursor_byte: usize) -> Vec<CompletionItem> {
    let clamped = floor_utf8_boundary(source, cursor_byte);
    let prefix = &source[..clamped];
    let mut line = 1usize;
    let mut col = 0usize;
    for ch in prefix.chars() {
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += ch.len_utf8();
        }
    }
    get_completions_at(source, line, col)
}

/// Replaces the byte range `[start_byte..end_byte]` in `source` with `replacement_text`
/// and validates the resulting script through `compile`.
///
/// # Errors
///
/// Returns an error string if the byte range is out of bounds or does not lie on UTF-8
/// character boundaries.
pub fn apply_surgical_replacement(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    replacement_text: String,
) -> Result<SurgicalEditResult, String> {
    if start_byte > end_byte || end_byte > source.len() {
        return Err(alloc::format!(
            "Invalid byte span [{start_byte}..{end_byte}] for source of length {}",
            source.len()
        ));
    }
    if !source.is_char_boundary(start_byte) || !source.is_char_boundary(end_byte) {
        return Err(alloc::format!(
            "Byte span [{start_byte}..{end_byte}] does not align to UTF-8 character boundaries"
        ));
    }

    let mut new_source =
        String::with_capacity(source.len() - (end_byte - start_byte) + replacement_text.len());
    new_source.push_str(&source[..start_byte]);
    new_source.push_str(&replacement_text);
    new_source.push_str(&source[end_byte..]);

    let compile_res = compile_cached_arc(&new_source);
    Ok(SurgicalEditResult {
        new_source,
        edit_start_byte: start_byte,
        edit_end_byte: end_byte,
        replacement_text,
        diagnostics: compile_res.diagnostics.clone(),
    })
}

pub(crate) fn dispatch_track_device_action(
    source: &str,
    target_id: &str,
    fx_method: &str,
    args_code: &str,
) -> Option<Result<SurgicalEditResult, String>> {
    let trimmed_args = args_code.trim();
    match fx_method {
        "toggle_bypass" => Some(devices::toggle_device_bypass(
            source,
            target_id,
            trimmed_args,
            !trimmed_args.contains("false"),
        )),
        "eq_band" => {
            let gain = match trimmed_args.parse::<f64>() {
                Ok(g) => g,
                Err(e) => {
                    return Some(Err(alloc::format!(
                        "Invalid eq_band gain '{trimmed_args}': {e}"
                    )));
                }
            };
            Some(curves::update_track_eq_band(
                source,
                target_id,
                curves::EqBandId::Low,
                None,
                Some(gain),
                None,
            ))
        }
        "filter_curve" => {
            let cutoff = match trimmed_args.parse::<f64>() {
                Ok(c) => c,
                Err(e) => {
                    return Some(Err(alloc::format!(
                        "Invalid filter_curve cutoff '{trimmed_args}': {e}"
                    )));
                }
            };
            Some(curves::update_track_filter(
                source,
                target_id,
                Some(cutoff),
                None,
            ))
        }
        "adsr_curve" => {
            let attack = match trimmed_args.parse::<f64>() {
                Ok(a) => a,
                Err(e) => {
                    return Some(Err(alloc::format!(
                        "Invalid adsr_curve attack '{trimmed_args}': {e}"
                    )));
                }
            };
            Some(curves::update_track_adsr(
                source,
                target_id,
                Some(attack),
                None,
                None,
                None,
            ))
        }
        "apply_preset" => Some(presets::apply_device_preset(
            source,
            target_id,
            presets::DevicePresetTarget::Base,
            trimmed_args,
        )),
        "save_preset" => {
            let snippet = match presets::save_device_as_preset_snippet(
                source,
                target_id,
                presets::DevicePresetTarget::Base,
                trimmed_args,
            ) {
                Ok(s) => s,
                Err(e) => return Some(Err(e)),
            };
            Some(apply_surgical_replacement(
                source,
                source.len(),
                source.len(),
                alloc::format!("\n{snippet}\n"),
            ))
        }
        "sidechain" => {
            let sc_src = (!trimmed_args.is_empty()).then_some(trimmed_args);
            Some(sidechain::set_sidechain_source(
                source, target_id, "compress", sc_src,
            ))
        }
        "swap_track_generator" => Some(surgical_rewrites::swap_track_generator_in_source(
            source,
            target_id,
            trimmed_args,
        )),
        "set_sample_slice_markers" => {
            let markers = surgical_rewrites::parse_csv_f64_markers(trimmed_args);
            Some(surgical_rewrites::set_sample_slice_markers_in_source(
                source, target_id, &markers,
            ))
        }
        "set_sample_warp_mode" => Some(surgical_rewrites::set_sample_warp_mode_in_source(
            source,
            target_id,
            trimmed_args,
        )),
        "slice_to_drum_rack" => {
            let count = match trimmed_args.parse::<usize>() {
                Ok(n) => n,
                Err(err) => {
                    tracing::debug!(args = %trimmed_args, error = %err, "Defaulting slice_to_drum_rack count");
                    16
                }
            };
            Some(surgical_rewrites::slice_sample_to_drum_rack_in_source(
                source, target_id, count,
            ))
        }
        "set_drum_rack_pad_mute_solo" => {
            match surgical_rewrites::parse_pad_mute_solo_args(trimmed_args) {
                Ok((pad_idx, muted, soloed)) => Some(drums::set_drum_rack_pad_mute_solo(
                    source, target_id, pad_idx, muted, soloed,
                )),
                Err(e) => Some(Err(e)),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_pass_document_lens_parity() {
        let source = r#"
bpm: 132
root: F2
scale: #minor

kick = Drum(kit: #punchy_dance, gain: 0.9)
bass = Saw(cutoff: 420hz, resonance: 0.65, attack: 8ms, release: 240ms)
    .lpf(cutoff: 900hz, res: 0.5)
    .eq(low: 2.5db, mid1: -1.5db, high: 1db)
    .compress(ratio: 4.0, sidechain: kick)

wobble = Lfo(rate: 1/4, shape: #sine)
wobble * 600hz -> bass.lpf.cutoff

#intro 4bars {
    kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _]
    bass [F2 _ C3 _ Ab2 _ G2 _]
}

mix {
    kick    0db     pan: 0.0
    bass   -2.5db   pan: -0.1
    master  0db
}
"#;
        let compiled = compile(source);
        let lens_direct = extract_document_lens(source);
        let lens_reused = extract_document_lens_with_compile_result(source, &compiled);
        assert_eq!(lens_direct, lens_reused);
        assert_eq!(lens_reused.instruments.len(), 2);
        assert_eq!(lens_reused.eq_lenses.len(), 2);
        assert_eq!(lens_reused.filter_lenses.len(), 2);
        assert_eq!(lens_reused.adsr_lenses.len(), 2);
        assert_eq!(lens_reused.mix_rows.len(), 3);
        assert!(
            !lens_reused.track_modulators.is_empty(),
            "expected non-empty"
        );
        assert!(
            !lens_reused.sidechain_routes.is_empty(),
            "expected non-empty"
        );
    }

    #[test]
    fn test_concrete_monolith_50_iterations_lens_throughput() {
        let preset = crate::presets::get_presets()
            .into_iter()
            .find(|p| p.id == "concrete_monolith")
            .expect("concrete_monolith preset should exist");
        let source = &preset.code;
        let start = std::time::Instant::now();
        let compiled = compile_cached(source);
        for _ in 0..50 {
            let lens = extract_document_lens_with_compile_result(source, &compiled);
            assert!(lens.instruments.len() >= 6);
        }
        let elapsed = start.elapsed();
        std::eprintln!(
            "[bench] 50x extract_document_lens_with_compile_result(concrete_monolith): {:?} ({:.2} ms/iter)",
            elapsed,
            elapsed.as_secs_f64() * 1000.0 / 50.0
        );
        assert!(elapsed.as_secs_f64() < 5.0);
    }

    #[test]
    fn test_extract_document_lens_video_stage_and_markers() {
        let source = r#"
bpm: 132
meter: 4/4
kick = Drum(#kick, punch: 0.85)
stage = VideoOut(scene: #synthwave_canyon, spectrum_mode: #horizon_bars, scope_mode: #portal_octagon, color_theme: #cyberpunk, mirror_mode: #quad, bloom: 0.55)
#intro 4bars {
    kick [x _ _ _]
}
song {
    #intro
    marker 1 "Intro"
}
"#;
        let lens = extract_document_lens(source);
        let vs = lens.video_stage.expect("video_stage must be populated");
        assert_eq!(vs.scene.as_deref(), Some("synthwave_canyon"));
        assert_eq!(vs.spectrum_mode.as_deref(), Some("horizon_bars"));
        assert_eq!(vs.scope_mode.as_deref(), Some("portal_octagon"));
        assert_eq!(vs.color_theme.as_deref(), Some("cyberpunk"));
        assert_eq!(vs.mirror_mode.as_deref(), Some("quad"));
        assert_eq!(vs.bloom, Some(0.55));
        assert_eq!(lens.markers, vec![(0.0, String::from("Intro"))]);
    }
}
