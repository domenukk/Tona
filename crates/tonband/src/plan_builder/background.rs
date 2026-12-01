//! Dedicated background OS thread compiling [`CompiledTopologyPlan`] instances off-RT
//! with last-state-wins burst coalescing and wait-free atomic slot publishing.

use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use core::{
    fmt,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering},
};
use std::{
    sync::{Mutex, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use super::{
    CompiledTopologyPlan, PlanVerificationError, TopologyBuildInput, compile_topology_plan,
};

/// Park timeout bounding shutdown latency while idle (milliseconds).
const BUILDER_PARK_TIMEOUT_MS: u64 = 10;

/// OS thread name assigned to the background topology compiler.
const PLAN_BUILDER_THREAD_NAME: &str = "audio-plan-builder";

/// Error returned by [`BackgroundPlanBuilder`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanBuilderError {
    /// Compiled plan failed invariant verification.
    Verification(PlanVerificationError),
    /// Background worker thread has already exited.
    WorkerStopped,
    /// Failed to spawn the background compiler OS thread.
    ThreadSpawnFailed(String),
}

impl fmt::Display for PlanBuilderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Verification(err) => write!(f, "plan verification failed: {err}"),
            Self::WorkerStopped => f.write_str("background plan builder thread stopped"),
            Self::ThreadSpawnFailed(err) => {
                write!(f, "failed to spawn background plan builder thread: {err}")
            }
        }
    }
}

impl std::error::Error for PlanBuilderError {}

/// Wait-free single-slot atomic pointer mailbox transferring owned plans off-RT -> RT.
struct PlanSlot {
    latest: AtomicPtr<CompiledTopologyPlan>,
}

impl fmt::Debug for PlanSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let has_plan = !self.latest.load(Ordering::Relaxed).is_null();
        f.debug_struct("PlanSlot")
            .field("has_pending_plan", &has_plan)
            .finish()
    }
}

impl PlanSlot {
    const fn new() -> Self {
        Self {
            latest: AtomicPtr::new(core::ptr::null_mut()),
        }
    }

    /// Publishes `plan` from the off-RT builder thread, freeing any unconsumed older plan off-RT.
    fn store_latest(&self, plan: Box<CompiledTopologyPlan>) {
        let raw = Box::into_raw(plan);
        let displaced = self.latest.swap(raw, Ordering::AcqRel);
        if !displaced.is_null() {
            // SAFETY: `displaced` came from `Box::into_raw` in a previous `store_latest` call
            // and has been atomically removed from `self.latest`, granting exclusive ownership
            // on this off-RT thread for deallocation.
            unsafe {
                drop(Box::from_raw(displaced));
            }
        }
    }

    /// Wait-free atomic take on the RT thread: zero locks, zero allocations, zero deallocations.
    fn try_take(&self) -> Option<Box<CompiledTopologyPlan>> {
        let ptr = self.latest.swap(core::ptr::null_mut(), Ordering::AcqRel);
        if ptr.is_null() {
            None
        } else {
            // SAFETY: `ptr` was stored via `Box::into_raw` and atomically exchanged with null,
            // transferring sole ownership to the caller.
            Some(unsafe { Box::from_raw(ptr) })
        }
    }

    fn has_pending(&self) -> bool {
        !self.latest.load(Ordering::Acquire).is_null()
    }
}

impl Drop for PlanSlot {
    fn drop(&mut self) {
        let ptr = self.latest.swap(core::ptr::null_mut(), Ordering::AcqRel);
        if !ptr.is_null() {
            // SAFETY: Exclusive drop of `PlanSlot`; `ptr` came from `Box::into_raw` and has no
            // other readers or writers.
            unsafe {
                drop(Box::from_raw(ptr));
            }
        }
    }
}

/// Wait-free consumer handle paired with [`BackgroundPlanBuilder`] for RT-thread polling.
#[derive(Debug, Clone)]
pub struct CompiledPlanReceiver {
    slot: Arc<PlanSlot>,
}

impl CompiledPlanReceiver {
    /// Atomically takes the latest compiled, verified topology plan if one is pending.
    #[must_use]
    pub fn try_take_latest_plan(&mut self) -> Option<Box<CompiledTopologyPlan>> {
        self.slot.try_take()
    }

    /// Returns `true` if a newer plan is waiting to be taken.
    #[must_use]
    pub fn has_pending_plan(&self) -> bool {
        self.slot.has_pending()
    }
}

#[derive(Default)]
struct BuilderPendingState {
    pending_input: Option<TopologyBuildInput>,
    waiters: Vec<mpsc::SyncSender<Result<u64, PlanBuilderError>>>,
}

/// Dedicated background thread compiling and verifying [`CompiledTopologyPlan`] instances
/// off the real-time audio path with burst coalescing ("last-state-wins").
pub struct BackgroundPlanBuilder {
    dirty: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    pending: Arc<Mutex<BuilderPendingState>>,
    plan_slot: Arc<PlanSlot>,
    compile_count: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<PlanVerificationError>>>,
    thread: thread::Thread,
    join: Option<JoinHandle<()>>,
}

impl fmt::Debug for BackgroundPlanBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackgroundPlanBuilder")
            .field("dirty", &self.dirty.load(Ordering::Relaxed))
            .field("compile_count", &self.compile_count.load(Ordering::Relaxed))
            .field("plan_slot", &self.plan_slot)
            .finish_non_exhaustive()
    }
}

impl BackgroundPlanBuilder {
    /// Spawns a new dedicated background plan-builder OS thread.
    ///
    /// # Errors
    /// Returns [`PlanBuilderError::ThreadSpawnFailed`] if the OS refuses thread creation.
    pub fn new() -> Result<Self, PlanBuilderError> {
        let dirty = Arc::new(AtomicBool::new(false));
        let quit = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(Mutex::new(BuilderPendingState::default()));
        let plan_slot = Arc::new(PlanSlot::new());
        let compile_count = Arc::new(AtomicU64::new(0));
        let last_error = Arc::new(Mutex::new(None));

        let dirty_w = Arc::clone(&dirty);
        let quit_w = Arc::clone(&quit);
        let pending_w = Arc::clone(&pending);
        let slot_w = Arc::clone(&plan_slot);
        let count_w = Arc::clone(&compile_count);
        let err_w = Arc::clone(&last_error);

        let handle = thread::Builder::new()
            .name(String::from(PLAN_BUILDER_THREAD_NAME))
            .spawn(move || {
                builder_worker_loop(&dirty_w, &quit_w, &pending_w, &slot_w, &count_w, &err_w);
            })
            .map_err(|err| PlanBuilderError::ThreadSpawnFailed(alloc::format!("{err}")))?;

        let thread = handle.thread().clone();
        Ok(Self {
            dirty,
            quit,
            pending,
            plan_slot,
            compile_count,
            last_error,
            thread,
            join: Some(handle),
        })
    }

    /// Marks the topology dirty with the newest [`TopologyBuildInput`].
    ///
    /// Repeated calls before the builder wakes coalesce into a single build ("last-state-wins").
    pub fn mark_dirty(&self, input: TopologyBuildInput) {
        match self.pending.lock() {
            Ok(mut guard) => {
                guard.pending_input = Some(input);
            }
            Err(poisoned) => {
                crate::logging::warn!("BackgroundPlanBuilder pending mutex poisoned");
                poisoned.into_inner().pending_input = Some(input);
            }
        }
        self.dirty.store(true, Ordering::Release);
        self.thread.unpark();
    }

    /// Synchronously compiles and publishes `input` on the background builder thread,
    /// returning the published `plan_generation` once available via [`Self::try_take_latest_plan`].
    ///
    /// # Errors
    /// Returns [`PlanBuilderError::Verification`] if verification fails, or
    /// [`PlanBuilderError::WorkerStopped`] if the worker thread has terminated.
    pub fn rebuild_sync(&self, input: TopologyBuildInput) -> Result<u64, PlanBuilderError> {
        if self.quit.load(Ordering::Acquire) {
            return Err(PlanBuilderError::WorkerStopped);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        match self.pending.lock() {
            Ok(mut guard) => {
                guard.pending_input = Some(input);
                guard.waiters.push(tx);
            }
            Err(poisoned) => {
                crate::logging::warn!("BackgroundPlanBuilder pending mutex poisoned");
                let mut guard = poisoned.into_inner();
                guard.pending_input = Some(input);
                guard.waiters.push(tx);
            }
        }
        self.dirty.store(true, Ordering::Release);
        self.thread.unpark();
        match rx.recv() {
            Ok(result) => result,
            Err(err) => {
                crate::logging::warn!("BackgroundPlanBuilder rebuild_sync recv error: {err}");
                Err(PlanBuilderError::WorkerStopped)
            }
        }
    }

    /// Wait-free take of the latest compiled, verified plan (zero locks, zero RT allocations).
    #[must_use]
    pub fn try_take_latest_plan(&mut self) -> Option<Box<CompiledTopologyPlan>> {
        self.plan_slot.try_take()
    }

    /// Creates a paired wait-free [`CompiledPlanReceiver`] handle sharing the atomic plan slot.
    #[must_use]
    pub fn plan_receiver(&self) -> CompiledPlanReceiver {
        CompiledPlanReceiver {
            slot: Arc::clone(&self.plan_slot),
        }
    }

    /// Returns the total number of plan compilations executed by the background worker.
    #[must_use]
    pub fn compile_count(&self) -> u64 {
        self.compile_count.load(Ordering::Acquire)
    }

    /// Returns the most recent verification error recorded by an async build, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<PlanVerificationError> {
        match self.last_error.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => {
                crate::logging::warn!("BackgroundPlanBuilder last_error mutex poisoned");
                poisoned.into_inner().clone()
            }
        }
    }
}

impl Drop for BackgroundPlanBuilder {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        self.thread.unpark();
        if let Some(handle) = self.join.take()
            && let Err(err) = handle.join()
        {
            crate::logging::error!("BackgroundPlanBuilder thread panicked on shutdown: {err:?}");
        }
    }
}

fn builder_worker_loop(
    dirty: &AtomicBool,
    quit: &AtomicBool,
    pending: &Mutex<BuilderPendingState>,
    plan_slot: &PlanSlot,
    compile_count: &AtomicU64,
    last_error: &Mutex<Option<PlanVerificationError>>,
) {
    let park_timeout = Duration::from_millis(BUILDER_PARK_TIMEOUT_MS);
    loop {
        if !dirty.load(Ordering::Acquire) && !quit.load(Ordering::Acquire) {
            thread::park_timeout(park_timeout);
        }
        if quit.load(Ordering::Acquire) {
            let waiters = match pending.lock() {
                Ok(mut guard) => core::mem::take(&mut guard.waiters),
                Err(poisoned) => core::mem::take(&mut poisoned.into_inner().waiters),
            };
            for waiter in waiters {
                if let Err(err) = waiter.send(Err(PlanBuilderError::WorkerStopped)) {
                    crate::logging::debug!("Plan builder waiter dropped during shutdown: {err}");
                }
            }
            break;
        }
        if !dirty.swap(false, Ordering::AcqRel) {
            continue;
        }

        let (maybe_input, waiters) = match pending.lock() {
            Ok(mut guard) => (
                guard.pending_input.take(),
                core::mem::take(&mut guard.waiters),
            ),
            Err(poisoned) => {
                crate::logging::warn!("BackgroundPlanBuilder pending mutex poisoned");
                let mut guard = poisoned.into_inner();
                (
                    guard.pending_input.take(),
                    core::mem::take(&mut guard.waiters),
                )
            }
        };

        let Some(input) = maybe_input else {
            for waiter in waiters {
                if let Err(err) = waiter.send(Err(PlanBuilderError::WorkerStopped)) {
                    crate::logging::debug!("Plan builder waiter dropped: {err}");
                }
            }
            continue;
        };

        let result = match compile_topology_plan(&input) {
            Ok(plan) => {
                let generation = plan.plan_generation;
                plan_slot.store_latest(Box::new(plan));
                match last_error.lock() {
                    Ok(mut guard) => *guard = None,
                    Err(poisoned) => *poisoned.into_inner() = None,
                }
                Ok(generation)
            }
            Err(err) => {
                crate::logging::warn!("BackgroundPlanBuilder verification failed: {err}");
                match last_error.lock() {
                    Ok(mut guard) => *guard = Some(err.clone()),
                    Err(poisoned) => *poisoned.into_inner() = Some(err.clone()),
                }
                Err(PlanBuilderError::Verification(err))
            }
        };
        compile_count.fetch_add(1, Ordering::AcqRel);

        for waiter in waiters {
            if let Err(err) = waiter.send(result.clone()) {
                crate::logging::debug!("Plan builder sync waiter dropped before reply: {err}");
            }
        }
    }
}
