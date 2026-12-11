//! Multi-File Modular `Tona` Workspace Engine (`TonaWorkspace`).

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

pub mod audio_lock;
pub mod composition;
pub mod deep_link;
pub mod export_als_midi;
pub mod export_and_bundle;
pub mod freeze;
#[cfg(feature = "std")]
pub mod host_resolution;
pub mod jj_vcs;
pub mod lanes;
pub mod manifest;
pub mod node_tap;
pub mod ownership;
pub mod project_tree;
pub mod session_env;
pub mod tona_bundle_v3;
pub mod track_dependency_digest;

pub use audio_lock::{
    AudioLockAudit, AudioLockManifest, AudioVersionDrift, AudioVersionDriftKind,
    FROZEN_STEMS_SUBDIR_PREFIX, FrozenStemAuditEntry, FrozenStemLock, FrozenStemStatus,
    LockedVocalModel, TONA_ENGINE_VERSION, TONA_VOCAL_DSP_PROFILE_VERSION,
    compute_project_source_digest,
};
pub use deep_link::{DeepLinkMode, TonaDeepLink, format_duration_compact, parse_duration_seconds};
pub use export_and_bundle::{
    ABLETON_ALS_GZIP_MAGIC, ExtractedGrooveTemplate, MAX_RETROACTIVE_MIDI_EVENTS, MidiImportMode,
    ParallelStemsOutput, RetroactiveMidiCaptureBuffer, RetroactiveMidiEvent, StereoAudioPair,
    TONA_BUNDLE_MAGIC_V2, TonaBundleArchive, TonaBundleArchivePayload, append_midi_smf_to_source,
    compute_full_song_video_duration_seconds, compute_sha256_bytes_hex,
    decompress_ableton_als_bytes, export_workspace_to_ableton_als_bytes,
    export_workspace_to_ableton_als_xml, export_workspace_to_midi_smf,
    extract_groove_offsets_ms_from_pcm, extract_groove_template_from_pcm,
    import_midi_smf_to_source, import_midi_smf_to_workspace, render_workspace_stems_parallel,
};
pub use freeze::{
    apply_verified_frozen_stems_for_unavailable_tracks, audit_tree_audio_lock,
    build_audio_lock_for_capabilities, freeze_tracks_into_tree, package_project_tree_bundle_v3,
    parse_tree_manifest, project_source_digest, select_nonportable_track_ids,
    stamp_tree_audio_lock, tracks_unavailable_on_host,
};
#[cfg(feature = "std")]
pub use host_resolution::resolve_host_requirements;
pub use jj_vcs::{
    ForkOriginMetadata, JjChangeId, JjCommit, JjCommitId, JjMerge, JjOpLogEntry, JjTreeEntry,
    RemixProposal, TonaJjRepo,
};
pub use lanes::{
    LaneFile, LaneWorkspace, add_lane, delete_lane, explode_into_lane_files, join_lane_files,
    lane_file_path, owning_file_for_track, rename_lane, reorder_lanes,
};
pub use manifest::{
    DEFAULT_MASTER_BUS, DEFAULT_MASTER_SOURCE, DEFAULT_PROJECT_VERSION, MasterTrackManifest,
    ProjectManifest, ProjectMetadata, SendReturnManifestEntry, TrackManifestEntry,
};
pub use ownership::{
    FileDiagnostic, FileSpan, LaneWorkspaceError, OwnedElement, OwnershipEntry, OwnershipMap,
    SongPosition, build_ownership_map,
};
pub use project_tree::{
    AUDIO_SUBDIR_PREFIX, PROJECT_MANIFEST_FILENAME, ProjectTreeSnapshot, SAMPLES_SUBDIR_PREFIX,
    TonaInputKind, build_canonical_project_tree, is_tona_bundle_v3_bytes, is_zip_archive_bytes,
    normalize_sample_tree_path, package_project_tree_zip, project_tree_from_workspace,
    sanitize_project_tree_slug, unpack_project_tree_zip, unpack_tona_bundle_v3_to_tree,
    validate_relative_tree_path,
};
#[cfg(feature = "std")]
pub use project_tree::{
    LoadedTonaInput, TempProjectDirGuard, collect_asset_subdir_bytes, load_and_compile_input_path,
    read_project_tree_from_dir, write_project_tree_to_dir,
};
pub use session_env::{
    ENV_TONA_ACTIVE_SECTION, ENV_TONA_ACTIVE_TRACK_FILE, ENV_TONA_ACTIVE_TRACK_ID,
    ENV_TONA_CUE_SOLO_BEAT, ENV_TONA_CURSOR_BYTE, ENV_TONA_IS_PLAYING, ENV_TONA_LOOP_ENABLED,
    ENV_TONA_LOOP_END_BEAT, ENV_TONA_LOOP_START_BEAT, ENV_TONA_PLAYHEAD_BAR,
    ENV_TONA_PLAYHEAD_BEAT, ENV_TONA_SYNC_MODE, SESSION_ENV_FILENAME, TonaSessionEnv,
};
pub use tona_bundle_v3::{
    SeekableTonaBundle, TONA_BUNDLE_MAGIC_V3, TONA_BUNDLE_V3_HEADER_SIZE, TonaBundleCompression,
    TonaBundleIndex, TonaBundleReader, TonaBundleTocEntry,
};
pub use track_dependency_digest::compute_track_dependency_digest;

pub use crate::capabilities::MissingPolicy;
use crate::{
    evaluator::Evaluator,
    lexer::Lexer,
    optimizer::optimize_program,
    parser::Parser,
    types::{CompileResult, CompiledGraph, Diagnostic},
};

const DEFAULT_TRACK_COLORS: &[&str] = &[
    "#00E5FF", "#7C4DFF", "#FF007F", "#FFD600", "#10B981", "#F43F5E",
];

/// Beats per bar used to measure section lengths while merging workspace files.
const WORKSPACE_BEATS_PER_BAR: f64 = 4.0;

/// Complete in-memory multi-file `Tona` workspace.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TonaWorkspace {
    pub manifest: ProjectManifest,
    pub master_source: String,
    pub track_sources: BTreeMap<String, String>, // Keyed by track_id
    pub scene_sources: BTreeMap<String, String>, // Keyed by scene_id
    /// Per-track `(sha256_hex, CompiledGraph)` cache so unchanged tracks skip re-parsing (`Track S.1`).
    #[serde(skip)]
    pub track_cache: BTreeMap<String, (String, CompiledGraph)>,
}

/// File extension of `Tona` sources (without the leading dot).
pub const VS_FILE_EXTENSION: &str = "tona";
/// File extension of `Tona` sources, including the leading dot.
pub const VS_FILE_EXTENSION_WITH_DOT: &str = ".tona";

fn has_vs_extension(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        ext.eq_ignore_ascii_case(VS_FILE_EXTENSION) || ext.eq_ignore_ascii_case("vs")
    })
}

/// Discovers `(relative_path, track_id)` pairs from `import "tracks/<slug>.tona" as <track_id>`
/// or `use "tracks/<slug>.tona" as <track_id>` statements in `main.tona` (`Track S.1`).
#[must_use]
pub fn discover_tracks_from_main_imports(master_source: &str) -> Vec<(String, String)> {
    let mut discovered: Vec<(String, String)> = Vec::new();

    match Lexer::new(master_source).tokenize() {
        Ok(tokens) => {
            let mut parser = Parser::new(tokens);
            let program = parser.parse();
            for stmt in program.body {
                if let crate::types::Statement::Use {
                    source: crate::types::Expression::StringLiteral { value, .. },
                    alias,
                    ..
                } = stmt
                    && composition::is_lane_track_import_path(&value)
                {
                    let track_id = alias
                        .filter(|a| !a.trim().is_empty())
                        .unwrap_or_else(|| derive_track_id_from_path(&value));
                    if !discovered.iter().any(|(_, id)| id == &track_id) {
                        discovered.push((value, track_id));
                    }
                }
            }
        }
        Err(err) => {
            tracing::debug!(error = %err, "Import discovery lexer failed; falling back to line scan");
        }
    }

    for line in master_source.lines() {
        let trimmed = line.trim().trim_end_matches(';').trim();
        let rest = trimmed
            .strip_prefix("import ")
            .or_else(|| trimmed.strip_prefix("use "));
        if let Some(after_kw) = rest {
            let after_kw = after_kw.trim();
            if let Some(after_quote) = after_kw.strip_prefix('"')
                && let Some((path, tail)) = after_quote.split_once('"')
                && composition::is_lane_track_import_path(path)
            {
                let tail = tail.trim();
                let track_id = if let Some(alias_part) = tail.strip_prefix("as ") {
                    let clean = alias_part.trim();
                    if clean.is_empty() {
                        derive_track_id_from_path(path)
                    } else {
                        String::from(clean)
                    }
                } else {
                    derive_track_id_from_path(path)
                };
                if !discovered.iter().any(|(_, id)| id == &track_id) {
                    discovered.push((String::from(path), track_id));
                }
            }
        }
    }

    discovered
}

impl TonaWorkspace {
    /// Creates a new empty workspace with a starter project manifest and master bus template.
    #[must_use]
    pub fn new_starter(title: &str, bpm: f64) -> Self {
        let manifest = ProjectManifest::new_starter(title, bpm);
        let master_source = format!(
            r#"// Master Bus & Routing Chain
bpm: {}
root: {}
scale: #{}

master_limiter = Limiter(ceiling: -1.0, release: 50ms)
master_limiter > out
"#,
            manifest.metadata.bpm, manifest.metadata.root_key, manifest.metadata.scale
        );
        Self {
            manifest,
            master_source,
            track_sources: BTreeMap::new(),
            scene_sources: BTreeMap::new(),
            track_cache: BTreeMap::new(),
        }
    }

    /// Zero-config bare-directory constructor (`Track S.1`): parses `import "tracks/<slug>.tona" as <track_id>`
    /// statements in `master_source` (`main.tona`) and populates [`ProjectManifest`] tracks automatically
    /// without requiring a `project.json` file.
    #[must_use]
    pub fn from_bare_sources(master_source: String, track_files: BTreeMap<String, String>) -> Self {
        let master_lens = crate::lens::extract_document_lens(&master_source);
        let title = extract_comment_directive(&master_source, "@title:")
            .unwrap_or_else(|| String::from("Bare Directory Workspace"));
        let mut ws = Self::new_starter(&title, master_lens.bpm);
        ws.manifest.metadata.root_key = master_lens.root;
        ws.manifest.metadata.scale = master_lens.scale;
        ws.master_source.clone_from(&master_source);

        let discovered = discover_tracks_from_main_imports(&master_source);
        let mut consumed_keys: Vec<String> = Vec::new();

        for (idx, (import_path, track_id)) in discovered.iter().enumerate() {
            let import_stem = derive_track_id_from_path(import_path);
            let matched = track_files
                .get_key_value(import_path)
                .or_else(|| track_files.get_key_value(track_id))
                .or_else(|| track_files.get_key_value(&import_stem))
                .or_else(|| {
                    track_files
                        .iter()
                        .find(|(k, _)| k.ends_with(import_path.as_str()))
                })
                .or_else(|| {
                    track_files.iter().find(|(k, _)| {
                        derive_track_id_from_path(k) == import_stem
                            || derive_track_id_from_path(k) == *track_id
                    })
                });
            let src = if let Some((k, s)) = matched {
                consumed_keys.push(k.clone());
                s.as_str()
            } else {
                ""
            };
            let track_name = extract_comment_directive(src, "@track_name:")
                .unwrap_or_else(|| humanize_track_id(track_id));
            let color_hex = extract_comment_directive(src, "@track_color:").unwrap_or_else(|| {
                String::from(DEFAULT_TRACK_COLORS[idx % DEFAULT_TRACK_COLORS.len()])
            });
            ws.upsert_track_with_path(track_id, &track_name, &color_hex, import_path, src);
        }

        for (path, src) in &track_files {
            if consumed_keys.contains(path) {
                continue;
            }
            let idx = ws.manifest.tracks.len();
            let track_id = derive_track_id_from_path(path);
            if ws.track_sources.contains_key(&track_id) {
                continue;
            }
            let track_name = extract_comment_directive(src, "@track_name:")
                .unwrap_or_else(|| humanize_track_id(&track_id));
            let color_hex = extract_comment_directive(src, "@track_color:").unwrap_or_else(|| {
                String::from(DEFAULT_TRACK_COLORS[idx % DEFAULT_TRACK_COLORS.len()])
            });
            let rel_path = if has_vs_extension(path) {
                path.clone()
            } else {
                format!("tracks/{:02}_{}.tona", idx + 1, track_id)
            };
            ws.upsert_track_with_path(&track_id, &track_name, &color_hex, &rel_path, src);
        }

        ws
    }

    /// Loads a [`TonaWorkspace`] from `main.tona`, `tracks/*.tona` pairs, and an optional `project.json`
    /// manifest. When `manifest_json` is `None` (bare directory load), synthesizes [`ProjectManifest`]
    /// from `main.tona` and per-track `/// @track_name:` / `/// @track_color:` comments (`Track S.2`).
    ///
    /// # Errors
    ///
    /// Returns an error string if an explicit `manifest_json` is malformed.
    pub fn from_directory_sources(
        master_source: &str,
        track_files: &[(&str, &str)],
        manifest_json: Option<&str>,
    ) -> Result<Self, String> {
        if let Some(raw_json) = manifest_json.filter(|s| !s.trim().is_empty()) {
            let manifest: ProjectManifest = serde_json::from_str(raw_json)
                .map_err(|e| format!("Failed to parse project.json manifest: {e}"))?;
            let mut track_sources = BTreeMap::new();
            for &(path, src) in track_files {
                let id = derive_track_id_from_path(path);
                track_sources.insert(id, String::from(src));
            }
            return Ok(Self {
                manifest,
                master_source: String::from(master_source),
                track_sources,
                scene_sources: BTreeMap::new(),
                track_cache: BTreeMap::new(),
            });
        }

        let mut map = BTreeMap::new();
        for &(path, src) in track_files {
            map.insert(String::from(path), String::from(src));
        }
        Ok(Self::from_bare_sources(String::from(master_source), map))
    }

    /// Adds or updates a track in the workspace with an explicit `source_file` relative path.
    pub fn upsert_track_with_path(
        &mut self,
        track_id: &str,
        track_name: &str,
        color_hex: &str,
        source_file: &str,
        source_code: &str,
    ) {
        if let Some(entry) = self.manifest.find_track_mut(track_id) {
            entry.name = String::from(track_name);
            entry.color_hex = String::from(color_hex);
            entry.source_file = String::from(source_file);
        } else {
            let index = self.manifest.tracks.len();
            self.manifest.tracks.push(TrackManifestEntry {
                id: String::from(track_id),
                index,
                name: String::from(track_name),
                color_hex: String::from(color_hex),
                source_file: String::from(source_file),
                is_muted: false,
                is_soloed: false,
                is_armed: false,
                volume_db: 0.0,
                pan: 0.0,
                output_routing: String::from(DEFAULT_MASTER_BUS),
            });
        }
        self.track_sources
            .insert(String::from(track_id), String::from(source_code));
    }

    /// Adds or updates a track in the workspace.
    pub fn upsert_track(
        &mut self,
        track_id: &str,
        track_name: &str,
        color_hex: &str,
        source_code: &str,
    ) {
        let index = self.manifest.tracks.len();
        let source_file = self
            .manifest
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .map_or_else(
                || format!("tracks/{:02}_{}.tona", index + 1, track_id),
                |t| t.source_file.clone(),
            );
        self.upsert_track_with_path(track_id, track_name, color_hex, &source_file, source_code);
    }

    /// Retrieves the source code for a specific file or track.
    #[must_use]
    pub fn get_track_source(&self, track_id: &str) -> Option<&str> {
        self.track_sources.get(track_id).map(String::as_str)
    }

    /// Sets the source code for a specific track.
    pub fn set_track_source(&mut self, track_id: &str, source: &str) {
        self.track_sources
            .insert(String::from(track_id), String::from(source));
    }

    /// The shared `bpm` / `root` / `scale` header every compiled unit starts with.
    fn metadata_header(&self) -> String {
        let metadata = &self.manifest.metadata;
        format!(
            r#"bpm: {}
root: {}
scale: #{}

"#,
            metadata.bpm, metadata.root_key, metadata.scale
        )
    }

    fn parse_track_sources(
        &self,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<composition::ParsedTrackFile> {
        let mut parsed_tracks = Vec::new();
        for track in &self.manifest.tracks {
            if let Some(src) = self.track_sources.get(&track.id) {
                let mut lexer = Lexer::new(src);
                let tokens = match lexer.tokenize() {
                    Ok(t) => t,
                    Err(err_msg) => {
                        diagnostics.push(Diagnostic::new(
                            err_msg,
                            1,
                            1,
                            crate::types::constants::SEVERITY_ERROR,
                        ));
                        continue;
                    }
                };
                diagnostics.extend(lexer.diagnostics);
                let mut parser = Parser::new(tokens);
                let program = parser.parse();
                diagnostics.extend(parser.diagnostics);
                parsed_tracks.push(composition::ParsedTrackFile {
                    track_id: track.id.clone(),
                    source_file: track.source_file.clone(),
                    program,
                });
            }
        }
        parsed_tracks
    }

    /// `song` / `mix` blocks and declared names of `main.tona` and every track file.
    fn workspace_file_blocks<'a>(
        master_ast: Option<&'a crate::types::Program>,
        parsed_tracks: &'a [composition::ParsedTrackFile],
    ) -> Vec<ownership::FileBlocks<'a>> {
        let master = master_ast.map(|m_ast| {
            ownership::FileBlocks::from_program(
                DEFAULT_MASTER_SOURCE,
                ownership::FileRole::Main,
                m_ast,
            )
        });
        let tracks = parsed_tracks.iter().map(|track| {
            ownership::FileBlocks::from_program(
                &track.source_file,
                ownership::FileRole::Track,
                &track.program,
            )
        });
        master.into_iter().chain(tracks).collect()
    }

    /// Validates track bindings, section lengths and `song` / `mix` ownership across all files
    /// (`SPEC.md` §13, §17).
    fn validate_workspace_files(
        master_ast: Option<&crate::types::Program>,
        parsed_tracks: &[composition::ParsedTrackFile],
    ) -> Vec<Diagnostic> {
        let master_bindings = master_ast
            .map(|m_ast| composition::collect_file_track_bindings(DEFAULT_MASTER_SOURCE, m_ast));
        let all_bindings: Vec<_> = master_bindings
            .into_iter()
            .flatten()
            .chain(parsed_tracks.iter().flat_map(|track| {
                composition::collect_file_track_bindings(&track.source_file, &track.program)
            }))
            .collect();
        let mut diagnostics = composition::detect_duplicate_track_bindings(&all_bindings);
        let inputs = Self::workspace_file_blocks(master_ast, parsed_tracks);
        diagnostics.extend(
            ownership::validate_block_ownership(&inputs)
                .into_iter()
                .map(|file_diagnostic| file_diagnostic.diagnostic),
        );
        diagnostics
    }

    /// `song` / `mix` ownership diagnostics with the file each one points into (`SPEC.md` §17).
    #[must_use]
    pub fn ownership_diagnostics(&self) -> Vec<FileDiagnostic> {
        let mut parse_diagnostics = Vec::new();
        let master_ast = composition::parse_master_source(self, &mut parse_diagnostics);
        let parsed_tracks = self.parse_track_sources(&mut parse_diagnostics);
        let inputs = Self::workspace_file_blocks(master_ast.as_ref(), &parsed_tracks);
        ownership::validate_block_ownership(&inputs)
    }

    /// Ownership map of every file (`main.tona` and track files): element -> owning file span.
    ///
    /// # Errors
    ///
    /// Returns [`LaneWorkspaceError::Lex`] when a file does not tokenize.
    pub fn ownership_map(&self) -> Result<OwnershipMap, LaneWorkspaceError> {
        let mut files: Vec<(&str, &str)> =
            alloc::vec![(DEFAULT_MASTER_SOURCE, self.master_source.as_str())];
        for track in &self.manifest.tracks {
            if let Some(src) = self.track_sources.get(&track.id) {
                files.push((track.source_file.as_str(), src.as_str()));
            }
        }
        build_ownership_map(&files)
    }

    /// Compiles the complete multi-file workspace into a unified `CompiledGraph`. Lane files
    /// (`tracks/<track>.tona` declaring `<track>`) are spliced into the program the way
    /// `join_lane_files` writes them, with all `song` / `mix` blocks merged; other track files are
    /// evaluated inside their own module scope (`{track_id}__{node_id}`) so identical local node
    /// names across tracks never collide (`Track S.1`).
    #[must_use]
    pub fn compile_full_workspace(&self) -> CompileResult {
        self.compile_full_workspace_internal(None)
    }

    /// Compiles the workspace while seeding relative asset/import resolution with `base_dir`.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn compile_full_workspace_with_base_dir(
        &self,
        base_dir: Option<&std::path::Path>,
    ) -> CompileResult {
        self.compile_full_workspace_internal(base_dir)
    }

    fn compile_full_workspace_internal(
        &self,
        #[cfg(feature = "std")] base_dir: Option<&std::path::Path>,
        #[cfg(not(feature = "std"))] _base_dir: Option<()>,
    ) -> CompileResult {
        let mut diagnostics = Vec::new();
        let header_src = self.metadata_header();
        let mut combined_ast = match Lexer::new(&header_src).tokenize() {
            Ok(tokens) => Parser::new(tokens).parse(),
            Err(err_msg) => {
                return CompileResult {
                    ast: None,
                    graph: None,
                    diagnostics: alloc::vec![Diagnostic::new(
                        err_msg,
                        1,
                        1,
                        crate::types::constants::SEVERITY_ERROR,
                    )],
                };
            }
        };

        let master_ast = composition::parse_master_source(self, &mut diagnostics);
        let parsed_tracks = self.parse_track_sources(&mut diagnostics);
        diagnostics.extend(Self::validate_workspace_files(
            master_ast.as_ref(),
            &parsed_tracks,
        ));

        // Collect and merge section occurrences across master and all track files
        let bpm = self.manifest.metadata.bpm;
        let merged_sections = composition::collect_and_merge_workspace_sections(
            master_ast.as_ref(),
            &parsed_tracks,
            bpm,
            WORKSPACE_BEATS_PER_BAR,
            &mut diagnostics,
        );

        combined_ast = composition::assemble_workspace_ast(
            combined_ast,
            master_ast,
            parsed_tracks,
            merged_sections,
        );

        optimize_program(&mut combined_ast);

        let mut evaluator = Evaluator::new();
        #[cfg(feature = "std")]
        if let Some(dir) = base_dir {
            evaluator.source_dir_stack.push(dir.to_path_buf());
        }
        let graph = evaluator.compile(&combined_ast);
        diagnostics.extend(evaluator.diagnostics);

        let has_errors = diagnostics
            .iter()
            .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR);

        if has_errors {
            CompileResult {
                ast: Some(combined_ast),
                graph: None,
                diagnostics,
            }
        } else {
            CompileResult {
                ast: Some(combined_ast),
                graph: Some(graph),
                diagnostics,
            }
        }
    }

    /// Incremental compilation of a single track module with content-hash (`SHA-256`) caching (`Track S.1`).
    ///
    /// If `track_id`'s source and workspace metadata header match the cached hash in [`Self::track_cache`],
    /// returns the cached [`CompiledGraph`] without re-lexing or re-parsing.
    ///
    /// # Errors
    ///
    /// Returns diagnostics if the track is unknown or fails to lex, parse, or evaluate.
    pub fn recompile_single_track(
        &mut self,
        track_id: &str,
    ) -> Result<CompiledGraph, Vec<Diagnostic>> {
        let Some(source) = self.track_sources.get(track_id) else {
            return Err(alloc::vec![Diagnostic::new(
                format!("Track '{track_id}' not found in workspace"),
                1,
                1,
                crate::types::constants::SEVERITY_ERROR,
            )]);
        };
        let mut hashed_input = String::with_capacity(source.len() + 128);
        hashed_input.push_str(&self.metadata_header());
        hashed_input.push_str(source);
        let content_hash = compute_sha256_bytes_hex(hashed_input.as_bytes());

        if let Some((cached_hash, cached_graph)) = self.track_cache.get(track_id)
            && *cached_hash == content_hash
        {
            return Ok(cached_graph.clone());
        }

        let graph = self.compile_isolated_track(track_id)?;
        self.track_cache
            .insert(String::from(track_id), (content_hash, graph.clone()));
        Ok(graph)
    }

    /// Incremental compilation of a single track module. Returns the isolated `CompiledGraph`
    /// for that track sub-graph in `< 200 µs`.
    ///
    /// # Errors
    ///
    /// Returns diagnostics if the track is unknown or fails to lex, parse, or evaluate.
    pub fn compile_isolated_track(&self, track_id: &str) -> Result<CompiledGraph, Vec<Diagnostic>> {
        let Some(source) = self.track_sources.get(track_id) else {
            return Err(alloc::vec![Diagnostic::new(
                format!("Track '{track_id}' not found in workspace"),
                1,
                1,
                crate::types::constants::SEVERITY_ERROR,
            )]);
        };

        let mut track_prefixed_source = String::with_capacity(source.len() + 128);
        track_prefixed_source.push_str(&self.metadata_header());
        track_prefixed_source.push_str(source);

        let mut lexer = Lexer::new(&track_prefixed_source);
        let tokens = lexer.tokenize().map_err(|err_msg| {
            alloc::vec![Diagnostic::new(
                err_msg,
                1,
                1,
                crate::types::constants::SEVERITY_ERROR
            )]
        })?;

        let mut parser = Parser::new(tokens);
        let mut ast = parser.parse();
        optimize_program(&mut ast);

        let mut evaluator = Evaluator::new();
        let graph = evaluator.compile(&ast);

        let mut diagnostics = lexer.diagnostics;
        diagnostics.extend(parser.diagnostics);
        diagnostics.extend(evaluator.diagnostics);

        if diagnostics
            .iter()
            .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
        {
            Err(diagnostics)
        } else {
            Ok(graph)
        }
    }

    /// Incrementally re-evaluates only `track_id` (updating its source to `new_source`) and splices
    /// its updated nodes, connections, and scheduled events into `base_graph` without re-evaluating
    /// sibling tracks (`Track S.1`).
    ///
    /// # Errors
    ///
    /// Returns diagnostics if `track_id` is unknown or fails compilation.
    pub fn compile_and_splice_track(
        &mut self,
        base_graph: &CompiledGraph,
        track_id: &str,
        new_source: &str,
    ) -> Result<CompiledGraph, Vec<Diagnostic>> {
        use export_and_bundle::collect_track_ast_node_names;
        let mod_id = canonical_track_module_id(track_id);
        let mod_prefix = format!("{mod_id}__");

        let old_nodes = self
            .track_sources
            .get(track_id)
            .map_or_else(Default::default, |s| collect_track_ast_node_names(s));
        // Collect nodes belonging to all other tracks and master bus so shared nodes are never pruned
        let mut other_nodes = collect_track_ast_node_names(&self.master_source);
        for (other_id, other_src) in &self.track_sources {
            if other_id != track_id {
                other_nodes.extend(collect_track_ast_node_names(other_src));
            }
        }

        let prev_source = self.track_sources.get(track_id).cloned();
        self.set_track_source(track_id, new_source);
        let isolated = match self.recompile_single_track(track_id) {
            Ok(g) => g,
            Err(diags) => {
                if let Some(prev) = prev_source {
                    self.set_track_source(track_id, &prev);
                }
                return Err(diags);
            }
        };

        let new_nodes = export_and_bundle::collect_track_ast_node_names(new_source);
        let mut spliced = base_graph.clone();

        spliced.nodes.retain(|k, _| !k.starts_with(&mod_prefix));
        for old_id in &old_nodes {
            if !other_nodes.contains(old_id) {
                spliced.nodes.remove(old_id);
            }
        }
        spliced.connections.retain(|c| {
            !c.source_id.starts_with(&mod_prefix)
                && !c.target_id.starts_with(&mod_prefix)
                && (!old_nodes.contains(&c.source_id) || other_nodes.contains(&c.source_id))
                && (!old_nodes.contains(&c.target_id) || other_nodes.contains(&c.target_id))
        });
        spliced.events.retain(|ev| {
            !ev.target_id.starts_with(&mod_prefix)
                && (!old_nodes.contains(&ev.target_id) || other_nodes.contains(&ev.target_id))
        });

        for node_id in &new_nodes {
            if let Some(cfg) = isolated.nodes.get(node_id) {
                let namespaced_id = format!("{mod_prefix}{node_id}");
                let mut ns_cfg = cfg.clone();
                ns_cfg.id.clone_from(&namespaced_id);
                spliced.nodes.insert(namespaced_id, ns_cfg);
            }
        }

        let workspace_master_sink: Option<String> = {
            use crate::types::constants::{
                NODE_AUTOMIX, NODE_MASTER, NODE_MASTER_FADER_PREFIX, NODE_USER_MASTER_PREFIX,
            };
            if spliced.nodes.contains_key(NODE_AUTOMIX) {
                Some(String::from(NODE_AUTOMIX))
            } else if spliced.nodes.contains_key(NODE_USER_MASTER_PREFIX) {
                Some(String::from(NODE_USER_MASTER_PREFIX))
            } else if let Some(user_master_id) = spliced
                .nodes
                .keys()
                .filter(|k| k.starts_with("__user_master_"))
                .min()
            {
                Some(user_master_id.clone())
            } else if spliced.nodes.contains_key(NODE_MASTER_FADER_PREFIX) {
                Some(String::from(NODE_MASTER_FADER_PREFIX))
            } else if spliced.nodes.contains_key(NODE_MASTER) {
                Some(String::from(NODE_MASTER))
            } else {
                None
            }
        };
        for conn in &isolated.connections {
            if new_nodes.contains(&conn.source_id) || new_nodes.contains(&conn.target_id) {
                let mut mapped = conn.clone();
                if new_nodes.contains(&mapped.source_id) {
                    mapped.source_id = format!("{mod_prefix}{}", mapped.source_id);
                }
                if new_nodes.contains(&mapped.target_id) {
                    mapped.target_id = format!("{mod_prefix}{}", mapped.target_id);
                } else if !mapped.is_modulation
                    && mapped.target_param.is_none()
                    && crate::types::constants::is_master_sink_node(&mapped.target_id)
                    && let Some(ref sink) = workspace_master_sink
                {
                    mapped.target_id.clone_from(sink);
                }
                spliced.connections.push(mapped);
            }
        }

        for ev in &isolated.events {
            if new_nodes.contains(&ev.target_id) {
                let mut mapped = ev.clone();
                mapped.target_id = format!("{mod_prefix}{}", mapped.target_id);
                spliced.events.push(mapped);
            }
        }
        spliced.loop_length_beats = spliced.loop_length_beats.max(isolated.loop_length_beats);

        Ok(spliced)
    }
}

/// Returns the canonical module namespace identifier for `track_id`, stripping leading numeric
/// ordering prefixes (`"01_drums"` -> `"drums"`).
#[must_use]
pub fn canonical_track_module_id(track_id: &str) -> String {
    let stripped = track_id
        .trim()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
    let base = if stripped.is_empty() {
        track_id.trim()
    } else {
        stripped
    };
    let mut out = String::with_capacity(base.len());
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("track_{out}")
    } else {
        out
    }
}

fn derive_track_id_from_path(path: &str) -> String {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    let stem = file_name
        .strip_suffix(".tona")
        .or_else(|| file_name.strip_suffix(".vs"))
        .unwrap_or(file_name);
    if stem.is_empty() {
        String::from("track")
    } else {
        String::from(stem)
    }
}

fn extract_comment_directive(source: &str, tag: &str) -> Option<String> {
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(idx) = trimmed.find(tag) {
            let after = trimmed[idx + tag.len()..].trim().trim_matches('"');
            if !after.is_empty() {
                return Some(String::from(after));
            }
        }
    }
    None
}

fn humanize_track_id(track_id: &str) -> String {
    let stripped = track_id
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_')
        .replace('_', " ");
    if stripped.is_empty() {
        String::from(track_id)
    } else {
        stripped
    }
}

#[cfg(feature = "std")]
pub(crate) fn try_compile_lane_workspace(
    source: &str,
    base_dir: &std::path::Path,
) -> Option<CompileResult> {
    const TRACKS_PREFIX: &str = "tracks/";
    const DOT_TRACKS_PREFIX: &str = "./";
    const TONA_SUFFIX: &str = ".tona";
    const LEGACY_VS_SUFFIX: &str = ".vs";

    let Ok(tokens) = crate::lexer::Lexer::new(source).tokenize() else {
        return None;
    };
    let ast = crate::parser::Parser::new(tokens).parse();
    let mut lane_paths = alloc::vec::Vec::new();
    for stmt in &ast.body {
        if let crate::types::Statement::Use {
            source: crate::types::Expression::StringLiteral { value, .. },
            items: None,
            loc,
            ..
        } = stmt
        {
            let rel = value
                .trim()
                .strip_prefix(DOT_TRACKS_PREFIX)
                .unwrap_or_else(|| value.trim());
            if rel.starts_with(TRACKS_PREFIX)
                && (rel.ends_with(TONA_SUFFIX) || rel.ends_with(LEGACY_VS_SUFFIX))
            {
                lane_paths.push((alloc::string::String::from(rel), loc.line, loc.column));
            }
        }
    }
    if lane_paths.is_empty() {
        return None;
    }
    let workspace_root = if base_dir.file_name().is_some_and(|n| n == "tracks")
        && lane_paths
            .iter()
            .any(|(rel, _, _)| !base_dir.join(rel).is_file())
    {
        base_dir.parent().unwrap_or(base_dir)
    } else {
        base_dir
    };
    let mut track_files = alloc::collections::BTreeMap::new();
    for (rel, line, col) in lane_paths {
        let clean_rel = match validate_relative_tree_path(&rel) {
            Ok(valid) => valid,
            Err(err) => {
                return Some(CompileResult {
                    ast: None,
                    graph: None,
                    diagnostics: alloc::vec![crate::types::Diagnostic::new(
                        err,
                        line,
                        col,
                        crate::types::constants::SEVERITY_ERROR,
                    )],
                });
            }
        };
        let disk_path = workspace_root.join(&clean_rel);
        if !disk_path.is_file() {
            return Some(CompileResult {
                ast: None,
                graph: None,
                diagnostics: alloc::vec![crate::types::Diagnostic::new(
                    alloc::format!(
                        "Missing imported track file '{clean_rel}' (expected at '{}')",
                        disk_path.display()
                    ),
                    line,
                    col,
                    crate::types::constants::SEVERITY_ERROR,
                )],
            });
        }
        let track_src = match std::fs::read_to_string(&disk_path) {
            Ok(src) => src,
            Err(err) => {
                return Some(CompileResult {
                    ast: None,
                    graph: None,
                    diagnostics: alloc::vec![crate::types::Diagnostic::new(
                        alloc::format!("Failed to read imported track file '{clean_rel}': {err}"),
                        line,
                        col,
                        crate::types::constants::SEVERITY_ERROR,
                    )],
                });
            }
        };
        track_files.insert(clean_rel, track_src);
    }
    let ws = TonaWorkspace::from_bare_sources(alloc::string::String::from(source), track_files);
    Some(ws.compile_full_workspace_with_base_dir(Some(workspace_root)))
}

#[cfg(test)]
mod tests;
