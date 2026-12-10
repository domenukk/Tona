//! Policy and compiler scope for unresolved host requirements (`SPEC.md` §21.2).
//!
//! A `Voice` with a missing neural model or a `Vst3`/`Clap`/`AudioUnit` with a missing binary
//! fails compilation by default ([`MissingPolicy::Error`]) unless a fresh frozen stem covers the
//! track or an explicit `fallback:` is declared. Inside an active [`FrozenTrackScope`], the
//! compiler holds binding-level missing-capability errors until the declaration is bound to its
//! track name, then settles each entry in canonical priority order: fresh frozen stem -> active
//! [`MissingPolicy`]. Outside any scope, `MissingPolicy::Error` applies and errors emit at once.

#[cfg(feature = "std")]
use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec::Vec,
};
use alloc::{format, string::String};
#[cfg(feature = "std")]
use core::cell::RefCell;
use core::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::types::Diagnostic;
#[cfg(feature = "std")]
use crate::types::{
    CompactIdent, DiagnosticCode,
    constants::{DIAG_PLUGIN_BINARY_NOT_FOUND as HOST_CAPABILITY_WARNING_CODE, SEVERITY_WARNING},
};

/// Canonical CLI/serialized spelling for [`MissingPolicy::Error`].
pub const MISSING_POLICY_ERROR: &str = "error";
/// Canonical CLI/serialized spelling for [`MissingPolicy::Ignore`].
pub const MISSING_POLICY_IGNORE: &str = "ignore";
/// Canonical CLI/serialized spelling for [`MissingPolicy::Replace`].
pub const MISSING_POLICY_REPLACE: &str = "replace";
/// Display hint listing valid [`MissingPolicy`] spellings.
pub const MISSING_POLICY_VALUES_HINT: &str = "error|ignore|replace";

/// Policy for unresolved missing host capabilities (neural vocal models and native plugins) when
/// neither a live asset, a fresh frozen stem, nor an explicit `fallback:` resolves the track.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingPolicy {
    /// Reject the project with an error diagnostic (default; fail loudly).
    #[default]
    Error,
    /// Accept with a `W011` (`HostCapabilityUnavailable`) warning; missing nodes drop MIDI and
    /// audio and emit pure silence (an inline missing effect silences its track).
    Ignore,
    /// Accept with a `W011` (`HostCapabilityUnavailable`) warning; substitute a best-effort
    /// replacement (`#formant` for missing neural `Voice`, built-in synth for missing instrument
    /// plugin, dry bypass for missing inline effect plugin).
    Replace,
}

impl MissingPolicy {
    /// Returns the canonical lowercase string for this policy.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => MISSING_POLICY_ERROR,
            Self::Ignore => MISSING_POLICY_IGNORE,
            Self::Replace => MISSING_POLICY_REPLACE,
        }
    }

    /// Parses one of the canonical spellings (`error`, `ignore`, `replace`).
    ///
    /// # Errors
    /// Returns a descriptive error string for any unrecognized spelling.
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            MISSING_POLICY_ERROR => Ok(Self::Error),
            MISSING_POLICY_IGNORE => Ok(Self::Ignore),
            MISSING_POLICY_REPLACE => Ok(Self::Replace),
            other => Err(format!(
                "Invalid --missing policy '{other}'; expected one of: {MISSING_POLICY_VALUES_HINT}"
            )),
        }
    }
}

impl fmt::Display for MissingPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MissingPolicy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Kind of missing host capability, used to phrase accurate `W011` warnings when downgraded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MissingCapabilityKind {
    NeuralVoice,
    PluginInstrument,
    #[cfg(feature = "std")]
    PluginEffect,
}

#[cfg(feature = "std")]
const STRIPPABLE_DIAG_PREFIXES: [&str; 3] = [
    "ModelNotInstalled: ",
    "HostCapabilityUnavailable: ",
    "W011: ",
];

#[cfg(feature = "std")]
#[derive(Debug)]
struct HeldDiagnostic {
    diag: Diagnostic,
    kind: MissingCapabilityKind,
}

#[cfg(feature = "std")]
#[derive(Debug, Default)]
struct ScopeState {
    frozen_tracks: BTreeSet<String>,
    policy: MissingPolicy,
    /// Raised by a declaration expression whose graph node does not exist yet.
    awaiting_node: Option<HeldDiagnostic>,
    /// Held per node ID until that node is bound to a track name.
    awaiting_binding: BTreeMap<String, HeldDiagnostic>,
    /// Tracks whose missing requirement was accepted because a fresh frozen stem covers them.
    accepted_tracks: BTreeSet<String>,
    /// Held entries that can no longer be tied to a bound track.
    unbound: Vec<HeldDiagnostic>,
}

#[cfg(feature = "std")]
std::thread_local! {
    static ACTIVE_SCOPE: RefCell<Option<ScopeState>> = const { RefCell::new(None) };
}

/// Result of compiling inside a [`FrozenTrackScope`].
#[cfg(feature = "std")]
#[derive(Debug, Default)]
pub struct FrozenTrackOutcome {
    /// Tracks compiled without their live asset because a fresh frozen stem covers them. Each
    /// must be given its stem before the graph plays.
    pub accepted_tracks: BTreeSet<String>,
    /// Settled diagnostics for entries that never reached a bound track (errors under
    /// [`MissingPolicy::Error`], `W011` warnings under `Ignore`/`Replace`).
    pub unbound_errors: Vec<Diagnostic>,
}

/// Declares, for compiles on this thread, which tracks have fresh frozen stems and which
/// [`MissingPolicy`] governs remaining unresolved requirements.
#[cfg(feature = "std")]
#[derive(Debug)]
#[must_use = "the scope ends when this guard is finished or dropped"]
pub struct FrozenTrackScope {
    previous: Option<ScopeState>,
    finished: bool,
}

#[cfg(feature = "std")]
impl FrozenTrackScope {
    /// Starts a scope covering `frozen_tracks` with `policy`, suspending any enclosing scope.
    pub fn enter(frozen_tracks: BTreeSet<String>, policy: MissingPolicy) -> Self {
        let state = ScopeState {
            frozen_tracks,
            policy,
            ..ScopeState::default()
        };
        let previous = ACTIVE_SCOPE.with(|cell| cell.borrow_mut().replace(state));
        Self {
            previous,
            finished: false,
        }
    }

    /// Starts a scope with no frozen stems and the given [`MissingPolicy`].
    pub fn enter_policy(policy: MissingPolicy) -> Self {
        Self::enter(BTreeSet::new(), policy)
    }

    /// Ends the scope and reports what the compiler accepted and any unbound diagnostics.
    #[must_use]
    pub fn finish(mut self) -> FrozenTrackOutcome {
        self.finished = true;
        let state = ACTIVE_SCOPE
            .with(|cell| core::mem::replace(&mut *cell.borrow_mut(), self.previous.take()));
        let Some(mut state) = state else {
            return FrozenTrackOutcome::default();
        };
        let mut pending = core::mem::take(&mut state.unbound);
        if let Some(entry) = state.awaiting_node.take() {
            pending.push(entry);
        }
        pending.extend(core::mem::take(&mut state.awaiting_binding).into_values());
        let unbound_errors = pending
            .into_iter()
            .map(|entry| settle_entry(&mut state, None, entry.diag, entry.kind))
            .collect();
        FrozenTrackOutcome {
            accepted_tracks: state.accepted_tracks,
            unbound_errors,
        }
    }
}

#[cfg(feature = "std")]
impl Drop for FrozenTrackScope {
    fn drop(&mut self) {
        if !self.finished {
            let previous = self.previous.take();
            ACTIVE_SCOPE.with(|cell| *cell.borrow_mut() = previous);
        }
    }
}

#[cfg(feature = "std")]
fn downgrade_to_warning(diag: &mut Diagnostic, suffix: &str) {
    let original: &str = &diag.message;
    let mut cause = original;
    for prefix in STRIPPABLE_DIAG_PREFIXES {
        if let Some(stripped) = cause.strip_prefix(prefix) {
            cause = stripped;
            break;
        }
    }
    let resolved = format!("{HOST_CAPABILITY_WARNING_CODE}: {cause}; {suffix}");
    diag.message = CompactIdent::new(&resolved);
    diag.severity = CompactIdent::new(SEVERITY_WARNING);
    diag.code = Some(DiagnosticCode::HostCapabilityUnavailable);
}

#[cfg(feature = "std")]
fn settle_entry(
    state: &mut ScopeState,
    track_id: Option<&str>,
    mut diag: Diagnostic,
    kind: MissingCapabilityKind,
) -> Diagnostic {
    if let Some(tid) = track_id
        && state.frozen_tracks.contains(tid)
    {
        downgrade_to_warning(&mut diag, &format!("playing the frozen stem for '{tid}'"));
        state.accepted_tracks.insert(String::from(tid));
        return diag;
    }
    match state.policy {
        MissingPolicy::Error => diag,
        MissingPolicy::Ignore => {
            let suffix = match kind {
                MissingCapabilityKind::NeuralVoice => {
                    "ignoring track (silent) under --missing=ignore"
                }
                MissingCapabilityKind::PluginInstrument => {
                    "ignoring node (silent) under --missing=ignore"
                }
                MissingCapabilityKind::PluginEffect => {
                    "ignoring effect (silencing track) under --missing=ignore"
                }
            };
            downgrade_to_warning(&mut diag, suffix);
            diag
        }
        MissingPolicy::Replace => {
            let suffix = match kind {
                MissingCapabilityKind::NeuralVoice => {
                    "replacing with #formant under --missing=replace"
                }
                MissingCapabilityKind::PluginInstrument => {
                    "using best-effort replacement under --missing=replace"
                }
                MissingCapabilityKind::PluginEffect => {
                    "bypassing missing effect under --missing=replace"
                }
            };
            downgrade_to_warning(&mut diag, suffix);
            diag
        }
    }
}

/// Returns `true` while a [`FrozenTrackScope`] is active on the current thread.
#[cfg(feature = "std")]
#[must_use]
pub fn has_active_scope() -> bool {
    ACTIVE_SCOPE.with(|cell| cell.borrow().is_some())
}

/// Returns the active [`MissingPolicy`] for the current thread (`MissingPolicy::Error` outside a
/// scope).
#[cfg(feature = "std")]
#[must_use]
pub fn active_missing_policy() -> MissingPolicy {
    ACTIVE_SCOPE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map_or(MissingPolicy::Error, |state| state.policy)
    })
}

/// Disposition of a missing-capability error submitted to `hold_missing_error`.
#[derive(Debug, Clone)]
pub enum MissingErrorDisposition {
    /// No active policy/freeze scope holds the diagnostic; emit it immediately.
    EmitNow(Diagnostic),
    /// Diagnostic is held in the active scope until its graph node is bound to a track name.
    Held,
}

/// Holds a missing-capability error until its graph node is bound to a track name.
///
/// Returns [`MissingErrorDisposition::EmitNow`] when no scope is active so the caller reports it immediately.
#[cfg(feature = "std")]
pub(crate) fn hold_missing_error(
    diag: Diagnostic,
    kind: MissingCapabilityKind,
) -> MissingErrorDisposition {
    ACTIVE_SCOPE.with(|cell| {
        let mut active = cell.borrow_mut();
        let Some(state) = active.as_mut() else {
            return MissingErrorDisposition::EmitNow(diag);
        };
        if let Some(orphan) = state.awaiting_node.replace(HeldDiagnostic { diag, kind }) {
            state.unbound.push(orphan);
        }
        MissingErrorDisposition::Held
    })
}

/// Ties the most recently held error to the graph node the compiler just created.
#[cfg(feature = "std")]
pub(crate) fn attach_held_error_to_node(node_id: &str) {
    ACTIVE_SCOPE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut()
            && let Some(entry) = state.awaiting_node.take()
        {
            state.awaiting_binding.insert(String::from(node_id), entry);
        }
    });
}

/// Settles the error held for `node_id` now that it is bound to `track_id`.
#[cfg(feature = "std")]
pub(crate) fn settle_held_error_for_track(node_id: &str, track_id: &str) -> Option<Diagnostic> {
    ACTIVE_SCOPE.with(|cell| {
        let mut active = cell.borrow_mut();
        let state = active.as_mut()?;
        let entry = state.awaiting_binding.remove(node_id)?;
        Some(settle_entry(state, Some(track_id), entry.diag, entry.kind))
    })
}

/// Immediately settles a missing-capability error whose owning `track_id` is already known.
#[cfg(feature = "std")]
pub(crate) fn settle_direct_track_error(
    track_id: &str,
    diag: Diagnostic,
    kind: MissingCapabilityKind,
) -> Diagnostic {
    ACTIVE_SCOPE.with(|cell| {
        let mut active = cell.borrow_mut();
        match active.as_mut() {
            Some(state) => settle_entry(state, Some(track_id), diag, kind),
            None => diag,
        }
    })
}

/// Immediately settles an inline effect plugin error (never covered by a pre-insert track stem).
#[cfg(feature = "std")]
pub(crate) fn settle_inline_effect_error(diag: Diagnostic) -> Diagnostic {
    ACTIVE_SCOPE.with(|cell| {
        let mut active = cell.borrow_mut();
        match active.as_mut() {
            Some(state) => settle_entry(state, None, diag, MissingCapabilityKind::PluginEffect),
            None => diag,
        }
    })
}

/// Without `std`, no scope is active.
#[cfg(not(feature = "std"))]
#[must_use]
pub const fn has_active_scope() -> bool {
    false
}

/// Without `std`, no policy scope is active: always [`MissingPolicy::Error`].
#[cfg(not(feature = "std"))]
#[must_use]
pub const fn active_missing_policy() -> MissingPolicy {
    MissingPolicy::Error
}

/// Without `std`, there are no frozen stems or policy scopes: every error emits immediately.
#[cfg(not(feature = "std"))]
pub(crate) const fn hold_missing_error(
    diag: Diagnostic,
    _: MissingCapabilityKind,
) -> MissingErrorDisposition {
    MissingErrorDisposition::EmitNow(diag)
}

/// Without `std`, no error is ever held.
#[cfg(not(feature = "std"))]
pub(crate) const fn attach_held_error_to_node(_: &str) {}

/// Without `std`, no error is ever held.
#[cfg(not(feature = "std"))]
pub(crate) const fn settle_held_error_for_track(_: &str, _: &str) -> Option<Diagnostic> {
    None
}

/// Without `std`, every error emits unchanged.
#[cfg(not(feature = "std"))]
pub(crate) const fn settle_direct_track_error(
    _: &str,
    diag: Diagnostic,
    _: MissingCapabilityKind,
) -> Diagnostic {
    diag
}

/// Without `std`, every error emits unchanged.
#[cfg(not(feature = "std"))]
pub(crate) const fn settle_inline_effect_error(diag: Diagnostic) -> Diagnostic {
    diag
}
