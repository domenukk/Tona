//! Diagnostics, LSP protocol types, and compiled audio graph structures.

use super::{
    CompactIdent, Deserialize, Diagnostic, DiagnosticCode, HashMap, Program, Serialize, String, Vec,
};

impl Diagnostic {
    pub fn new(
        message: impl Into<CompactIdent>,
        line: usize,
        column: usize,
        severity: impl Into<CompactIdent>,
    ) -> Self {
        Self {
            message: message.into(),
            line,
            column,
            end_line: None,
            end_column: None,
            severity: severity.into(),
            help: None,
            suggestion: None,
            code: None,
        }
    }

    #[must_use]
    pub const fn with_code(mut self, code: DiagnosticCode) -> Self {
        self.code = Some(code);
        self
    }

    #[must_use]
    pub fn with_help(mut self, help: impl Into<CompactIdent>) -> Self {
        self.help = Some(help.into());
        self
    }
}

impl core::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if let (Some(end_l), Some(end_c)) = (self.end_line, self.end_column) {
            write!(
                f,
                "[{}] line {}:{}, end {}:{}: {}",
                self.severity, self.line, self.column, end_l, end_c, self.message
            )?;
        } else {
            write!(
                f,
                "[{}] line {}, col {}: {}",
                self.severity, self.line, self.column, self.message
            )?;
        }
        if let Some(ref sug) = self.suggestion {
            write!(f, "\n  └── Suggestion: {sug}")?;
        }
        if let Some(ref h) = self.help {
            write!(f, "\n  └── Help: {h}")?;
        }
        Ok(())
    }
}

/// An auto-completion suggestion for the language server protocol (LSP).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionItem {
    /// Display text shown in the completion menu.
    pub label: String,
    /// Completion kind (e.g., `"keyword"`, `"module"`, `"parameter"`).
    pub kind: String,
    /// Optional detailed description shown alongside the completion.
    pub detail: Option<String>,
}

/// Hover information returned by the language server for a source position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoverInfo {
    /// Main hover content (markdown-formatted documentation).
    pub contents: String,
    /// Optional title shown above the hover content.
    pub title: Option<String>,
    /// Optional detail shown below the hover content.
    pub detail: Option<String>,
}

/// A semantic token for syntax highlighting beyond lexical classification.
///
/// Used by the LSP to provide rich, context-aware syntax coloring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticToken {
    /// 1-indexed line number of the token.
    pub line: usize,
    /// 1-indexed column number of the token start.
    pub column: usize,
    /// Length of the token in characters.
    pub length: usize,
    /// Semantic token type (e.g., `"keyword"`, `"variable"`, `"operator"`).
    pub token_type: String,
}

/// Strongly typed node configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioNodeConfig {
    pub id: String,
    pub module_type: String,
    pub params: HashMap<String, serde_json::Value>,
}

/// Strongly typed connection between graph nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioConnection {
    pub source_id: String,
    #[serde(default)]
    pub source_port: Option<String>,
    pub target_id: String,
    #[serde(default)]
    pub is_modulation: bool,
    pub target_param: Option<String>,
    #[serde(default)]
    pub mod_amount: Option<f64>,
    #[serde(default)]
    pub mod_offset: Option<f64>,
    #[serde(default)]
    pub mod_via: Option<String>,
}

impl AudioConnection {
    /// Create a standard audio-rate connection (source → target).
    #[must_use]
    pub fn audio(source: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            source_id: source.into(),
            source_port: None,
            target_id: target.into(),
            is_modulation: false,
            target_param: None,
            mod_amount: None,
            mod_offset: None,
            mod_via: None,
        }
    }

    /// Create a modulation connection routed to a specific parameter.
    #[must_use]
    pub fn modulation(
        source: impl Into<String>,
        target: impl Into<String>,
        param: impl Into<String>,
    ) -> Self {
        Self {
            source_id: source.into(),
            source_port: None,
            target_id: target.into(),
            is_modulation: true,
            target_param: Some(param.into()),
            mod_amount: None,
            mod_offset: None,
            mod_via: None,
        }
    }
}

/// Active source byte span and expiration beat for real-time code editor highlighting (`M20.1`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ActiveEventSourceSpan {
    pub start_byte: usize,
    pub end_byte: usize,
    pub until_beat: f64,
}

/// Scaling law for a performance macro target parameter (`SPEC.md` §11, `M22.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroScalingKind {
    /// Linear interpolation in parameter value space.
    Linear,
    /// Perceptual per-octave log-Hz interpolation (`min * (max / min)^t` when `min > 0 && max > 0`).
    LogHz,
    /// Linear interpolation in decibels (`min + (max - min) * t`), converted to linear gain for amplitude ports.
    Decibels,
}

/// Resolved target parameter binding for a `macro <name> = <val> { ... }` declaration (`M22.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroTargetBinding {
    pub target_node: String,
    pub target_param: String,
    pub min_val: f64,
    pub max_val: f64,
    pub scaling: MacroScalingKind,
}

impl MacroTargetBinding {
    /// Interpolates the target parameter value for a normalized macro position `t` in `[0.0, 1.0]`.
    #[must_use]
    pub fn eval_at(&self, t: f64) -> f64 {
        let clamped = t.clamp(0.0, 1.0);
        match self.scaling {
            MacroScalingKind::LogHz if self.min_val > 0.0 && self.max_val > 0.0 => {
                self.min_val * libm::pow(self.max_val / self.min_val, clamped)
            }
            MacroScalingKind::LogHz | MacroScalingKind::Linear | MacroScalingKind::Decibels => {
                self.min_val + (self.max_val - self.min_val) * clamped
            }
        }
    }
}

/// Compact pre-extracted onset event source span interval (`M22.1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexedSpanInterval {
    pub start_beat: f64,
    pub until_beat: f64,
    pub start_byte: usize,
    pub end_byte: usize,
}

/// Pre-indexed sorted interval + max-until segment tree for $O(\log E + K)$ 60 Hz active source span queries (`M22.1`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActiveSourceSpanIndex {
    intervals: Vec<IndexedSpanInterval>,
    max_until_tree: Vec<f64>,
    tree_cap: usize,
}

impl ActiveSourceSpanIndex {
    /// Builds an [`ActiveSourceSpanIndex`] from a slice of [`ScheduledEvent`]s once at compile/load time.
    #[must_use]
    pub fn from_events(events: &[ScheduledEvent]) -> Self {
        let mut intervals = Vec::new();
        for ev in events {
            if !ev.is_onset() || ev.source_spans.is_empty() {
                continue;
            }
            let duration_beats = ev
                .params
                .get(super::constants::PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.25);
            let start_beat = ev.time_in_beats;
            let until_beat = start_beat + duration_beats;
            if until_beat <= start_beat {
                continue;
            }
            for span in &ev.source_spans {
                if span.end_byte > span.start_byte {
                    intervals.push(IndexedSpanInterval {
                        start_beat,
                        until_beat,
                        start_byte: span.start_byte,
                        end_byte: span.end_byte,
                    });
                }
            }
        }
        if intervals.is_empty() {
            return Self::default();
        }
        intervals.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
        let tree_cap = intervals.len().next_power_of_two();
        let mut max_until_tree = alloc::vec![f64::NEG_INFINITY; tree_cap * 2];
        for (i, iv) in intervals.iter().enumerate() {
            max_until_tree[tree_cap + i] = iv.until_beat;
        }
        for node in (1..tree_cap).rev() {
            let l_max = max_until_tree[node * 2];
            let r_max = max_until_tree[node * 2 + 1];
            max_until_tree[node] = l_max.max(r_max);
        }
        Self {
            intervals,
            max_until_tree,
            tree_cap,
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.intervals.is_empty()
    }

    /// Queries all deduplicated [`ActiveEventSourceSpan`]s active at `wrapped_beat` in $O(\log E + K)$
    /// with zero `HashMap` or `serde_json::Value` lookups.
    #[must_use]
    pub fn query_at_beat(&self, wrapped_beat: f64) -> Vec<ActiveEventSourceSpan> {
        if self.intervals.is_empty() || self.tree_cap == 0 {
            return Vec::new();
        }
        let upper = self
            .intervals
            .partition_point(|iv| iv.start_beat <= wrapped_beat + 1e-6);
        if upper == 0 {
            return Vec::new();
        }
        let min_until = wrapped_beat + 1e-6;
        let mut active: Vec<ActiveEventSourceSpan> = Vec::new();
        let mut stack = [(0usize, 0usize, 0usize); 64];
        let mut sp = 1usize;
        stack[0] = (1, 0, self.tree_cap);

        while sp > 0 {
            sp -= 1;
            let (node, l, r) = stack[sp];
            if l >= upper || self.max_until_tree[node] <= min_until {
                continue;
            }
            if r - l == 1 {
                let iv = &self.intervals[l];
                if let Some(existing) = active
                    .iter_mut()
                    .find(|item| item.start_byte == iv.start_byte && item.end_byte == iv.end_byte)
                {
                    if iv.until_beat > existing.until_beat {
                        existing.until_beat = iv.until_beat;
                    }
                } else {
                    active.push(ActiveEventSourceSpan {
                        start_byte: iv.start_byte,
                        end_byte: iv.end_byte,
                        until_beat: iv.until_beat,
                    });
                }
                continue;
            }
            let mid = l + (r - l) / 2;
            if mid < upper && sp + 2 <= stack.len() {
                stack[sp] = (node * 2 + 1, mid, r);
                sp += 1;
                stack[sp] = (node * 2, l, mid);
                sp += 1;
            } else if sp < stack.len() {
                stack[sp] = (node * 2, l, mid);
                sp += 1;
            }
        }
        active
    }
}

#[cfg(feature = "std")]
pub(crate) const SPAN_INDEX_ID_KEY: &str = "__span_index_id";
pub(crate) const METER_NUM_KEY: &str = "__meter_num";
pub(crate) const METER_DEN_KEY: &str = "__meter_den";
pub(crate) const MACRO_BINDINGS_PARAM_KEY: &str = "__macro_bindings";
pub(crate) const LIVE_BLOCK_PARAM_KEY: &str = "__live_block";

#[cfg(feature = "std")]
mod span_index_cache {
    use alloc::{sync::Arc, vec::Vec};
    use core::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{OnceLock, RwLock};

    use super::ActiveSourceSpanIndex;

    const MAX_CACHED_SPAN_INDICES: usize = 64;
    type SpanIndexCacheEntries = Vec<(u64, Arc<ActiveSourceSpanIndex>)>;
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    static CACHE: OnceLock<RwLock<SpanIndexCacheEntries>> = OnceLock::new();

    fn store() -> &'static RwLock<SpanIndexCacheEntries> {
        CACHE.get_or_init(|| RwLock::new(Vec::with_capacity(MAX_CACHED_SPAN_INDICES)))
    }

    pub(super) fn allocate_lazy_id() -> u64 {
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn insert_new(index: ActiveSourceSpanIndex) -> u64 {
        let id = allocate_lazy_id();
        insert_with_id(id, Arc::new(index));
        id
    }

    pub(super) fn insert_with_id(id: u64, index: Arc<ActiveSourceSpanIndex>) {
        let mut guard = match store().write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(slot) = guard.iter_mut().find(|(k, _)| *k == id) {
            slot.1 = index;
            return;
        }
        if guard.len() >= MAX_CACHED_SPAN_INDICES {
            guard.remove(0);
        }
        guard.push((id, index));
    }

    pub(super) fn get(id: u64) -> Option<Arc<ActiveSourceSpanIndex>> {
        let guard = match store().read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard
            .iter()
            .find(|(k, _)| *k == id)
            .map(|(_, v)| Arc::clone(v))
    }
}

/// Strongly typed scheduled playback or automation event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduledEvent {
    pub time_in_beats: f64,
    pub target_id: String,
    pub event_type: String,
    pub params: HashMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_spans: Vec<crate::lens::ByteSpan>,
}

impl ScheduledEvent {
    /// Returns `true` for note/chord release events (`note_off`, `chord_off`).
    #[must_use]
    pub fn is_release(&self) -> bool {
        self.event_type == super::constants::EVENT_NOTE_OFF
            || self.event_type == super::constants::EVENT_CHORD_OFF
    }

    /// Returns `true` for events that start sound (anything that is neither a release nor a
    /// parameter automation).
    #[must_use]
    pub fn is_onset(&self) -> bool {
        !self.is_release() && self.event_type != super::constants::EVENT_AUTOMATE
    }
}

const fn default_loop_enabled() -> bool {
    true
}

/// Strongly typed compiled graph produced by `Evaluator`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledGraph {
    pub bpm: f64,
    pub root: String,
    pub scale: String,
    pub nodes: HashMap<String, AudioNodeConfig>,
    pub connections: Vec<AudioConnection>,
    pub events: Vec<ScheduledEvent>,
    pub loop_length_beats: f64,
    #[serde(default)]
    pub loop_region_beats: Option<(f64, f64)>,
    #[serde(default = "default_loop_enabled")]
    pub loop_enabled: bool,
    #[serde(default)]
    pub entry_beat: f64,
    #[serde(default)]
    pub markers: Vec<(f64, String)>,
    #[serde(default)]
    pub sections: HashMap<String, (f64, f64)>,
    /// Tempo of each section as its time scale: section beats per song beat (`bpm:` on a
    /// section over the song `bpm`; `1` plays at song tempo). Used by tempo-aware morphs.
    #[serde(default)]
    pub section_time_scales: HashMap<String, f64>,
    #[serde(default)]
    pub sample_buffers: HashMap<String, crate::runtime::SampleBuffer>,
}

impl CompiledGraph {
    /// Beat of the earliest sound-producing event ([`ScheduledEvent::is_onset`]), or `None`
    /// when the graph schedules no onsets.
    #[must_use]
    pub fn first_onset_beat(&self) -> Option<f64> {
        self.events
            .iter()
            .filter(|event| event.is_onset())
            .map(|event| event.time_in_beats)
            .reduce(f64::min)
    }

    /// Beats per bar configured for this graph via `meter:` (defaults to `4.0` for 4/4, `F6.6`).
    #[must_use]
    pub fn beats_per_bar(&self) -> f64 {
        self.section_time_scales
            .get("__beats_per_bar")
            .copied()
            .or_else(|| {
                self.nodes
                    .get(super::constants::NODE_MASTER)
                    .and_then(|n| n.params.get("beats_per_bar"))
                    .and_then(serde_json::Value::as_f64)
            })
            .filter(|&bpb| bpb > 0.0)
            .unwrap_or(4.0)
    }

    /// Returns the configured `(numerator, denominator)` time signature (`M22.1`, defaults to `(4, 4)`).
    #[must_use]
    pub fn meter(&self) -> (u8, u8) {
        if let (Some(&num), Some(&den)) = (
            self.section_time_scales.get(METER_NUM_KEY),
            self.section_time_scales.get(METER_DEN_KEY),
        ) && num >= 1.0
            && den >= 1.0
        {
            return (
                (num.round() as u8).clamp(1, 64),
                (den.round() as u8).clamp(1, 64),
            );
        }
        let bpb = self.beats_per_bar();
        if (bpb - bpb.round()).abs() < 1e-4 {
            ((bpb.round() as u8).clamp(1, 64), 4)
        } else {
            (((bpb * 2.0).round() as u8).clamp(1, 64), 8)
        }
    }

    /// Returns the declared performance macro target bindings recorded during compilation (`M22.1`).
    #[must_use]
    pub fn macro_bindings(&self) -> HashMap<String, Vec<MacroTargetBinding>> {
        let Some(val) = self
            .nodes
            .get(super::constants::NODE_MASTER)
            .and_then(|n| n.params.get(MACRO_BINDINGS_PARAM_KEY))
        else {
            return HashMap::new();
        };
        match serde_json::from_value(val.clone()) {
            Ok(bindings) => bindings,
            Err(err) => {
                tracing::warn!(error = %err, "Failed deserializing compiled macro bindings");
                HashMap::new()
            }
        }
    }

    /// Stores resolved performance macro target bindings on the compiled graph (`M22.1`).
    pub fn set_macro_bindings(&mut self, bindings: &HashMap<String, Vec<MacroTargetBinding>>) {
        if bindings.is_empty() {
            return;
        }
        match serde_json::to_value(bindings) {
            Ok(json_val) => {
                let master = self
                    .nodes
                    .entry(String::from(super::constants::NODE_MASTER))
                    .or_insert_with(|| AudioNodeConfig {
                        id: String::from(super::constants::NODE_MASTER),
                        module_type: String::from(super::constants::MODULE_MASTER_BUS),
                        params: HashMap::new(),
                    });
                master
                    .params
                    .insert(String::from(MACRO_BINDINGS_PARAM_KEY), json_val);
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed serializing compiled macro bindings");
            }
        }
    }

    /// Returns the compiled `live { }` performance block configuration if declared in source (`M39.7`).
    #[must_use]
    pub fn live_block(&self) -> Option<crate::ast::LiveBlock> {
        let val = self
            .nodes
            .get(super::constants::NODE_MASTER)
            .and_then(|n| n.params.get(LIVE_BLOCK_PARAM_KEY))?;
        match serde_json::from_value(val.clone()) {
            Ok(block) => Some(block),
            Err(err) => {
                tracing::warn!(error = %err, "Failed deserializing compiled live_block");
                None
            }
        }
    }

    /// Stores the compiled `live { }` performance block configuration on the compiled graph (`M39.7`).
    pub fn set_live_block(&mut self, block: &crate::ast::LiveBlock) {
        match serde_json::to_value(block) {
            Ok(json_val) => {
                let master = self
                    .nodes
                    .entry(String::from(super::constants::NODE_MASTER))
                    .or_insert_with(|| AudioNodeConfig {
                        id: String::from(super::constants::NODE_MASTER),
                        module_type: String::from(super::constants::MODULE_MASTER_BUS),
                        params: HashMap::new(),
                    });
                master
                    .params
                    .insert(String::from(LIVE_BLOCK_PARAM_KEY), json_val);
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed serializing compiled live_block");
            }
        }
    }

    /// Builds or fetches the pre-computed [`ActiveSourceSpanIndex`] for this graph (`M22.1`).
    #[must_use]
    pub fn build_active_source_span_index(&self) -> ActiveSourceSpanIndex {
        #[cfg(feature = "std")]
        if let Some(&raw_id) = self.section_time_scales.get(SPAN_INDEX_ID_KEY)
            && raw_id >= 1.0
        {
            let id = raw_id as u64;
            if let Some(cached) = span_index_cache::get(id) {
                return (*cached).clone();
            }
            let built = alloc::sync::Arc::new(ActiveSourceSpanIndex::from_events(&self.events));
            let cloned = (*built).clone();
            span_index_cache::insert_with_id(id, built);
            return cloned;
        }
        ActiveSourceSpanIndex::from_events(&self.events)
    }

    /// Pre-computes and caches the sorted [`ActiveSourceSpanIndex`] after `attach_event_source_spans` (`M22.1`).
    #[cfg(feature = "std")]
    pub fn cache_active_source_spans_index(&mut self) {
        let index = ActiveSourceSpanIndex::from_events(&self.events);
        let id = span_index_cache::insert_new(index);
        self.section_time_scales
            .insert(String::from(SPAN_INDEX_ID_KEY), id as f64);
    }

    /// Reserves a fresh lazy `SPAN_INDEX_ID_KEY` handle in $O(1)$ (`5 ns`) so incremental
    /// compiles populate [`ActiveSourceSpanIndex`] on the first query rather than sorting 10k+
    /// events synchronously on every UI edit (`M40.8`).
    #[cfg(feature = "std")]
    pub fn reserve_lazy_active_source_spans_index(&mut self) {
        let id = span_index_cache::allocate_lazy_id();
        self.section_time_scales
            .insert(String::from(SPAN_INDEX_ID_KEY), id as f64);
    }

    /// No-op span-index cache hook when `std` global caching is disabled (`M22.1`).
    #[cfg(not(feature = "std"))]
    pub const fn cache_active_source_spans_index(&mut self) {}

    /// No-op lazy span-index hook when `std` global caching is disabled (`M40.8`).
    #[cfg(not(feature = "std"))]
    pub const fn reserve_lazy_active_source_spans_index(&mut self) {}

    /// Returns all deduplicated [`ActiveEventSourceSpan`]s for onset events sounding at `beat` (`M20.1`, `M22.1`).
    #[must_use]
    pub fn active_source_spans_at_beat(&self, beat: f64) -> Vec<ActiveEventSourceSpan> {
        let wrapped_beat = if self.loop_length_beats > 0.0 {
            beat.rem_euclid(self.loop_length_beats)
        } else {
            beat.max(0.0)
        };
        #[cfg(feature = "std")]
        {
            if let Some(&raw_id) = self.section_time_scales.get(SPAN_INDEX_ID_KEY)
                && raw_id >= 1.0
            {
                let id = raw_id as u64;
                if let Some(cached) = span_index_cache::get(id) {
                    return cached.query_at_beat(wrapped_beat);
                }
                let built = alloc::sync::Arc::new(ActiveSourceSpanIndex::from_events(&self.events));
                let out = built.query_at_beat(wrapped_beat);
                span_index_cache::insert_with_id(id, built);
                return out;
            }
        }
        ActiveSourceSpanIndex::from_events(&self.events).query_at_beat(wrapped_beat)
    }
}

/// Result of compilation containing AST, graph, and diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompileResult {
    pub ast: Option<Program>,
    pub graph: Option<CompiledGraph>,
    pub diagnostics: Vec<Diagnostic>,
}

impl CompiledGraph {
    /// Returns the configured mastering/tonal target profile (e.g. `"deep_house"`, `"club"`), if any.
    #[must_use]
    pub fn mastering_target(&self) -> Option<&str> {
        self.nodes
            .get(crate::types::constants::NODE_MASTER)
            .and_then(|n| n.params.get("mastering_target"))
            .and_then(serde_json::Value::as_str)
    }

    /// Strongly-typed delivery target the song's `mastering:` directive declared for the
    /// Studio Grade gate ([`crate::analysis::DeliveryTarget::Auto`] when the script declares none).
    #[must_use]
    pub fn delivery_target(&self) -> crate::analysis::DeliveryTarget {
        crate::analysis::DeliveryTarget::from_optional_label(self.mastering_target())
    }

    /// Returns the configured A4 reference tuning frequency in Hz (default `440.0`).
    #[must_use]
    pub fn tuning_a4_hz(&self) -> f64 {
        self.nodes
            .get(crate::types::constants::NODE_MASTER)
            .and_then(|n| n.params.get("tuning_a4_hz"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(440.0)
    }

    /// Returns the active tempo in BPM at `beat`, evaluating any scheduled `"bpm"` automation
    /// segments on the master/out terminal and falling back to [`Self::bpm`] (`ML.4`).
    #[must_use]
    pub fn bpm_at_beat(&self, beat: f64) -> f64 {
        let mut automations: Vec<crate::runtime::types::AutomationCurve> = self
            .events
            .iter()
            .filter_map(crate::runtime::types::parse_automation_event)
            .collect();
        crate::runtime::types::mark_superseded_automations(&mut automations);
        let mut active_bpm: Option<f64> = None;
        for auto in &automations {
            if (crate::types::constants::is_terminal_node(&auto.target_id)
                || auto.target_id == "transport")
                && auto.parameter == crate::evaluator::constants::KW_BPM
                && auto.drives_at(beat)
            {
                let val = f64::from(auto.value_at_beat(beat));
                if val > 1.0 {
                    active_bpm = Some(val);
                }
            }
        }
        active_bpm.unwrap_or(self.bpm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diagnostic_display_formatting() {
        let mut diag = Diagnostic::new("unexpected token", 10, 4, "error");
        diag.suggestion = Some(CompactIdent::new("use ';' after statement"));
        let formatted = alloc::format!("{diag}");
        assert!(formatted.contains("[error] line 10, col 4: unexpected token"));
        assert!(formatted.contains("Suggestion: use ';' after statement"));
    }

    #[test]
    fn test_audio_connection_builders() {
        let audio = AudioConnection::audio("kick", "master");
        assert!(!audio.is_modulation);
        assert_eq!(audio.target_param, None);

        let mod_conn = AudioConnection::modulation("lfo1", "acid_flt", "cutoff");
        assert!(mod_conn.is_modulation);
        assert_eq!(mod_conn.target_param.as_deref(), Some("cutoff"));
    }
}
