//! Compiler diagnostic codes, categories, reference metadata, and [`Diagnostic`] struct.

use serde::{Deserialize, Serialize};

use super::{CompactIdent, constants};

/// Machine-readable compiler diagnostic error/warning codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiagnosticCode {
    MissingSampleFile,
    SoloInMixBlock,
    DuplicateSectionLength,
    DuplicateTrackBinding,
    /// A `song` track row or lane targets a track declared in another workspace file.
    SongRowOutsideOwningFile,
    /// A `song` section row, marker, `loop` or tempo lane appears outside `main.tona`.
    SongStructureOutsideMain,
    /// Two `mix` rows across the workspace target the same channel.
    DuplicateMixRow,
    BarLineMisplaced,
    ProgressionLoopsInSection,
    HarmonyLengthMismatch,
    HarmonyIsNotATrack,
    HarmonicRhythmMismatch,
    LyricCountMismatch,
    LyricWithoutVoice,
    ModelNotInstalled,
    RemovedSpelling,
    /// An audio routing edge connects a node to itself or closes a zero-delay feedback cycle.
    AudioFeedbackLoop,
    /// A literal argument lies outside its parameter range in a way the engine is certain to clamp.
    ClampedParameter,
    /// A pattern transform was given an argument it does not read, or none where one is needed.
    UnreadTransformArgument,
    /// A modulator is declared but drives no parameter.
    UnusedModulator,
    /// A host-local capability (native plugin binary, external hardware I/O, or explicit `Voice(fallback:)`) is unavailable on this runtime.
    HostCapabilityUnavailable,
}

/// Reference category of a [`DiagnosticCode`] (`docs/reference/diagnostics.md` heading).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCategory {
    AssetResolution,
    ArrangementAndMix,
    WorkspaceComposition,
    PatternAndHarmony,
    VoiceAndLyrics,
    ParametersAndModulation,
}

impl DiagnosticCategory {
    /// Human-readable category label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::AssetResolution => "Asset Resolution",
            Self::ArrangementAndMix => "Arrangement & Mix Invariants",
            Self::WorkspaceComposition => "Multi-File Workspace Composition",
            Self::PatternAndHarmony => "Patterns & Harmony",
            Self::VoiceAndLyrics => "Voice & Lyrics",
            Self::ParametersAndModulation => "Parameters & Modulation",
        }
    }
}

/// Reference metadata for one [`DiagnosticCode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticMetadata {
    /// Stable code name as written in the reference.
    pub name: &'static str,
    /// Reference category.
    pub category: DiagnosticCategory,
    /// Severity the compiler reports (`constants::SEVERITY_*`).
    pub severity: &'static str,
    /// One-sentence description of what triggers the diagnostic.
    pub summary: &'static str,
}

impl DiagnosticCode {
    /// Every diagnostic code, in reference order.
    pub const ALL: [Self; 21] = [
        Self::MissingSampleFile,
        Self::SoloInMixBlock,
        Self::DuplicateSectionLength,
        Self::DuplicateTrackBinding,
        Self::SongRowOutsideOwningFile,
        Self::SongStructureOutsideMain,
        Self::DuplicateMixRow,
        Self::BarLineMisplaced,
        Self::ProgressionLoopsInSection,
        Self::HarmonyLengthMismatch,
        Self::HarmonyIsNotATrack,
        Self::HarmonicRhythmMismatch,
        Self::LyricCountMismatch,
        Self::LyricWithoutVoice,
        Self::ModelNotInstalled,
        Self::RemovedSpelling,
        Self::AudioFeedbackLoop,
        Self::ClampedParameter,
        Self::UnreadTransformArgument,
        Self::UnusedModulator,
        Self::HostCapabilityUnavailable,
    ];

    /// Stable machine-readable string identifier for this diagnostic code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.metadata().name
    }

    /// Reference metadata (single source for `docs/reference/diagnostics.md`).
    #[must_use]
    pub const fn metadata(self) -> DiagnosticMetadata {
        use DiagnosticCategory::{
            ArrangementAndMix, AssetResolution, ParametersAndModulation, PatternAndHarmony,
            VoiceAndLyrics, WorkspaceComposition,
        };
        let (name, category, severity, summary) = match self {
            Self::MissingSampleFile => (
                "MissingSampleFile",
                AssetResolution,
                constants::SEVERITY_ERROR,
                "An audio sample path referenced by `Sample(...)`, `Audio(...)`, or `.slice(...)` could not be resolved on disk.",
            ),
            Self::SoloInMixBlock => (
                "SoloInMixBlock",
                ArrangementAndMix,
                constants::SEVERITY_ERROR,
                "The `solo` keyword or modifier was used inside a compositional `mix { }` block.",
            ),
            Self::DuplicateSectionLength => (
                "DuplicateSectionLength",
                WorkspaceComposition,
                constants::SEVERITY_ERROR,
                "More than one workspace file declares an explicit bar or beat length for the same `#section` identifier.",
            ),
            Self::DuplicateTrackBinding => (
                "DuplicateTrackBinding",
                WorkspaceComposition,
                constants::SEVERITY_ERROR,
                "Two workspace files declare the same track or voice identifier without scoping.",
            ),
            Self::SongRowOutsideOwningFile => (
                "SongRowOutsideOwningFile",
                WorkspaceComposition,
                constants::SEVERITY_ERROR,
                "A `song` track row or lane targets a track that is declared in another workspace file.",
            ),
            Self::SongStructureOutsideMain => (
                "SongStructureOutsideMain",
                WorkspaceComposition,
                constants::SEVERITY_ERROR,
                "A `song` section row, `marker`, `loop` row or `bpm` / `meter` lane appears in a file other than `main.tona`.",
            ),
            Self::DuplicateMixRow => (
                "DuplicateMixRow",
                ArrangementAndMix,
                constants::SEVERITY_ERROR,
                "Two `mix { }` rows across the workspace set the same channel.",
            ),
            Self::BarLineMisplaced => (
                "BarLineMisplaced",
                PatternAndHarmony,
                constants::SEVERITY_ERROR,
                "The steps before a `|` do not add up to whole bars.",
            ),
            Self::ProgressionLoopsInSection => (
                "ProgressionLoopsInSection",
                PatternAndHarmony,
                constants::SEVERITY_ERROR,
                "A pattern with two or more chord roots is shorter than its section and has no explicit `* n`.",
            ),
            Self::HarmonyLengthMismatch => (
                "HarmonyLengthMismatch",
                PatternAndHarmony,
                constants::SEVERITY_ERROR,
                "A `harmony` timeline neither equals nor (with explicit `* n`) divides its song or section length.",
            ),
            Self::HarmonyIsNotATrack => (
                "HarmonyIsNotATrack",
                PatternAndHarmony,
                constants::SEVERITY_ERROR,
                "`harmony` is declared, mixed, routed or given a device chain like an instrument.",
            ),
            Self::HarmonicRhythmMismatch => (
                "HarmonicRhythmMismatch",
                PatternAndHarmony,
                constants::SEVERITY_WARNING,
                "Two pitched parts in one section change chord root on different grids; parts that read `harmony` are exempt.",
            ),
            Self::LyricCountMismatch => (
                "LyricCountMismatch",
                VoiceAndLyrics,
                constants::SEVERITY_ERROR,
                "A lyric line's syllable count differs from its pattern's note onsets (reported per bar).",
            ),
            Self::LyricWithoutVoice => (
                "LyricWithoutVoice",
                VoiceAndLyrics,
                constants::SEVERITY_ERROR,
                "A lyric line follows a pattern on a track that is not a `Voice`.",
            ),
            Self::ModelNotInstalled => (
                "ModelNotInstalled",
                VoiceAndLyrics,
                constants::SEVERITY_ERROR,
                "A `Voice` names a neural `model:` (`#flm`, `#pocket_tts`, `#flm_rvq`, `#edge0`) this host lacks, with no fresh frozen stem, installed `fallback:`, or `--missing=ignore|replace` override (`SPEC.md` §21.2).",
            ),
            Self::RemovedSpelling => (
                "RemovedSpelling",
                PatternAndHarmony,
                constants::SEVERITY_ERROR,
                "A removed legacy spelling (SPEC.md Appendix B) was used instead of the canonical single-dialect syntax.",
            ),
            Self::AudioFeedbackLoop => (
                "AudioFeedbackLoop",
                ArrangementAndMix,
                constants::SEVERITY_ERROR,
                "An audio routing pipe connects a node to itself or closes a zero-delay audio feedback cycle.",
            ),
            Self::ClampedParameter => (
                "ClampedParameter",
                ParametersAndModulation,
                constants::SEVERITY_WARNING,
                "A literal argument lies outside its parameter's listed engine range, so the engine clamps it and the value does not take effect as written.",
            ),
            Self::UnreadTransformArgument => (
                "UnreadTransformArgument",
                PatternAndHarmony,
                constants::SEVERITY_ERROR,
                "A pattern transform was called with a named or positional argument it does not read, with no argument where one is needed, or with a lower bound above its upper bound.",
            ),
            Self::UnusedModulator => (
                "UnusedModulator",
                ParametersAndModulation,
                constants::SEVERITY_WARNING,
                "A top-level `Lfo` is declared but no cable or inline expression connects it to a parameter.",
            ),
            Self::HostCapabilityUnavailable => (
                "HostCapabilityUnavailable",
                AssetResolution,
                constants::SEVERITY_WARNING,
                "A native plugin is unavailable (error by default; `W011` warning with a frozen stem or `--missing=ignore|replace`), or a track uses a frozen stem, `fallback:`, or skipped external output (`W011`, `SPEC.md` §21.2).",
            ),
        };
        DiagnosticMetadata {
            name,
            category,
            severity,
            summary,
        }
    }
}

/// A compiler diagnostic message (error, warning, or info).
///
/// Produced by the lexer, parser, or evaluator to report issues in user code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Human-readable description of the issue.
    pub message: CompactIdent,
    /// 1-indexed line number where the issue was detected.
    pub line: usize,
    /// 1-indexed column number where the issue was detected.
    pub column: usize,
    /// 1-indexed line number where the issue ended (optional span).
    pub end_line: Option<usize>,
    /// 1-indexed column number where the issue ended (optional span).
    pub end_column: Option<usize>,
    /// Severity level: `"error"`, `"warning"`, or `"info"`.
    pub severity: CompactIdent,
    /// Optional explanatory help text.
    pub help: Option<CompactIdent>,
    /// Optional actionable suggestion (e.g., "Did you mean 'section'?").
    pub suggestion: Option<CompactIdent>,
    /// Optional machine-readable diagnostic code.
    pub code: Option<DiagnosticCode>,
}
