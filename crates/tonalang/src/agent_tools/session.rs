//! Per-session workspace tool state, thread/task-local session handles, and module registry queries (`M7.2`).

use std::{
    cell::RefCell,
    sync::{Arc, Mutex, MutexGuard},
};

use llm_tool::ToolError;
use serde::Serialize;

use super::{
    AgentCompositionSubmission, AgentToolTraceEntry, ModuleRegistryEntrySummary,
    ModuleRegistryQueryReport, ProposedAgentPatch, StudioWorkspaceState,
};
use crate::lens::get_module_library_catalog;

#[must_use]
pub fn query_module_registry_catalog(category: &str, query: &str) -> ModuleRegistryQueryReport {
    let (cat_f, q_f) = (
        category.trim().to_ascii_lowercase(),
        query.trim().to_ascii_lowercase(),
    );
    let catalog = get_module_library_catalog();
    let total_registered = catalog.len();
    let matches = catalog
        .into_iter()
        .filter(|e| {
            let cat_ok = cat_f.is_empty()
                || cat_f == "all"
                || cat_f == "*"
                || e.category.to_ascii_lowercase().contains(&cat_f);
            cat_ok
                && (q_f.is_empty()
                    || q_f == "all"
                    || q_f == "*"
                    || e.canonical_name.to_ascii_lowercase().contains(&q_f)
                    || e.category.to_ascii_lowercase().contains(&q_f)
                    || e.description.to_ascii_lowercase().contains(&q_f)
                    || e.aliases
                        .iter()
                        .any(|a| a.to_ascii_lowercase().contains(&q_f))
                    || e.parameters
                        .iter()
                        .any(|p| p.name.to_ascii_lowercase().contains(&q_f)))
        })
        .map(|e| ModuleRegistryEntrySummary {
            chain_methods: crate::audio_engine_bridge::chain_device_signature(&e.canonical_name)
                .into_iter()
                .collect(),
            constructor: e.canonical_name,
            category: e.category,
            description: e.description,
            aliases: e.aliases,
            parameters: e.parameters,
        })
        .collect();
    ModuleRegistryQueryReport {
        category: category.to_string(),
        query: query.to_string(),
        total_registered,
        matches,
    }
}

/// Per-session tool execution state holding the isolated [`StudioWorkspaceState`],
/// tool trace log, and optional composition submission (`M7.2`).
#[derive(Debug, Clone, Default)]
pub struct WorkspaceToolSession {
    pub workspace: StudioWorkspaceState,
    pub tool_trace: Vec<AgentToolTraceEntry>,
    pub submission: Option<AgentCompositionSubmission>,
}

/// Thread-safe, per-session handle binding `#[llm_tool]` tools to an isolated [`WorkspaceToolSession`] (`M7.2`).
#[derive(Debug, Clone, Default)]
pub struct WorkspaceToolSessionHandle(Arc<Mutex<WorkspaceToolSession>>);

impl WorkspaceToolSessionHandle {
    #[must_use]
    pub fn new(workspace: StudioWorkspaceState) -> Self {
        Self(Arc::new(Mutex::new(WorkspaceToolSession {
            workspace,
            tool_trace: Vec::new(),
            submission: None,
        })))
    }

    #[must_use]
    pub fn workspace(&self) -> StudioWorkspaceState {
        lock_or_recover(&self.0).workspace.clone()
    }

    pub fn set_workspace(&self, workspace: StudioWorkspaceState) {
        lock_or_recover(&self.0).workspace = workspace;
    }

    pub fn with_workspace_mut<R>(&self, f: impl FnOnce(&mut StudioWorkspaceState) -> R) -> R {
        let mut guard = lock_or_recover(&self.0);
        f(&mut guard.workspace)
    }

    #[must_use]
    pub fn staged_patches(&self) -> Vec<ProposedAgentPatch> {
        lock_or_recover(&self.0).workspace.staged_patches.clone()
    }

    #[must_use]
    pub fn tool_trace(&self) -> Vec<AgentToolTraceEntry> {
        lock_or_recover(&self.0).tool_trace.clone()
    }

    pub fn push_trace(&self, tool: &str, status: &str, detail: String) {
        lock_or_recover(&self.0)
            .tool_trace
            .push(AgentToolTraceEntry {
                tool: tool.to_string(),
                status: status.to_string(),
                detail,
            });
    }

    #[must_use]
    pub fn submission(&self) -> Option<AgentCompositionSubmission> {
        lock_or_recover(&self.0).submission.clone()
    }

    pub fn set_submission(&self, submission: Option<AgentCompositionSubmission>) {
        lock_or_recover(&self.0).submission = submission;
    }

    pub fn reset_trace_and_submission(&self) {
        let mut guard = lock_or_recover(&self.0);
        guard.tool_trace.clear();
        guard.submission = None;
    }

    pub fn copy_state_from(&self, other: &Self) {
        if Arc::ptr_eq(&self.0, &other.0) {
            return;
        }
        let snap = lock_or_recover(&other.0).clone();
        *lock_or_recover(&self.0) = snap;
    }
}

/// Binds any [`llm_tool::RustTool`] implementation to a specific [`WorkspaceToolSessionHandle`]
/// so concurrent sessions never clobber a shared global static (`M7.2`).
#[derive(Debug, Clone)]
pub struct SessionBoundTool<T> {
    inner: T,
    session: WorkspaceToolSessionHandle,
}

impl<T> SessionBoundTool<T> {
    #[must_use]
    pub const fn new(inner: T, session: WorkspaceToolSessionHandle) -> Self {
        Self { inner, session }
    }
}

impl<T: llm_tool::RustTool> llm_tool::RustTool for SessionBoundTool<T> {
    type Params = T::Params;
    const NAME: &'static str = T::NAME;
    const DESCRIPTION: &'static str = T::DESCRIPTION;
    const EFFECT: llm_tool::ToolEffect = T::EFFECT;
    const PROVENANCE: llm_tool::ToolProvenance = T::PROVENANCE;
    const IDEMPOTENT: bool = T::IDEMPOTENT;
    const SANITIZE_OUTPUT: bool = T::SANITIZE_OUTPUT;
    const QUARANTINE_OUTPUT: bool = T::QUARANTINE_OUTPUT;
    const OUTPUT_SANITIZATION: llm_tool::OutputSanitization = T::OUTPUT_SANITIZATION;

    async fn call(
        &self,
        params: Self::Params,
        ctx: &llm_tool::ToolContext,
    ) -> Result<llm_tool::ToolOutput, ToolError> {
        let bound_ctx = ctx.clone();
        drop(bound_ctx.set_ext(self.session.clone()));
        TASK_WORKSPACE_SESSION
            .scope(self.session.clone(), self.inner.call(params, &bound_ctx))
            .await
    }
}

tokio::task_local! {
    pub(super) static TASK_WORKSPACE_SESSION: WorkspaceToolSessionHandle;
}

thread_local! {
    static THREAD_WORKSPACE_SESSION: RefCell<WorkspaceToolSessionHandle> =
        RefCell::new(WorkspaceToolSessionHandle::default());
}

fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(super) fn to_tool_json<T: Serialize>(value: &T) -> Result<String, ToolError> {
    serde_json::to_string(value).map_err(|e| ToolError::new(format!("JSON error: {e}")))
}

#[must_use]
pub fn active_workspace_session() -> WorkspaceToolSessionHandle {
    match TASK_WORKSPACE_SESSION.try_with(Clone::clone) {
        Ok(handle) => handle,
        Err(_outside_task_scope) => THREAD_WORKSPACE_SESSION.with(|cell| cell.borrow().clone()),
    }
}

pub fn sync_thread_workspace_session(handle: &WorkspaceToolSessionHandle) {
    THREAD_WORKSPACE_SESSION.with(|cell| {
        *cell.borrow_mut() = handle.clone();
    });
}

pub fn set_active_workspace_state(state: StudioWorkspaceState) {
    active_workspace_session().set_workspace(state);
}

#[must_use]
pub fn get_active_workspace_state() -> StudioWorkspaceState {
    active_workspace_session().workspace()
}

#[must_use]
pub fn get_staged_workspace_patches() -> Vec<ProposedAgentPatch> {
    active_workspace_session().staged_patches()
}

pub fn reset_agent_session() {
    active_workspace_session().reset_trace_and_submission();
}

#[must_use]
pub fn get_session_tool_trace() -> Vec<AgentToolTraceEntry> {
    active_workspace_session().tool_trace()
}

#[must_use]
pub fn get_session_submission() -> Option<AgentCompositionSubmission> {
    active_workspace_session().submission()
}

pub(super) fn push_tool_trace(tool: &str, status: &str, detail: String) {
    active_workspace_session().push_trace(tool, status, detail);
}
