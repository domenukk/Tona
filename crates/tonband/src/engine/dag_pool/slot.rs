//! Pre-allocated detachable batch slots, Dekker synchronization state, and worker loop
//! for [`super::AudioThreadPool`].

use alloc::{sync::Arc, vec::Vec};
use core::{
    cell::UnsafeCell,
    fmt,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU64, AtomicUsize, Ordering},
};
use std::{thread, time::Duration};

#[cfg(all(feature = "thread-priority", unix))]
use thread_priority::{
    NormalThreadSchedulePolicy, RealtimeThreadSchedulePolicy, ThreadPriority, ThreadPriorityValue,
    ThreadSchedulePolicy, set_thread_priority_and_policy, thread_native_id,
};
#[cfg(all(feature = "thread-priority", not(unix)))]
use thread_priority::{ThreadPriority, set_current_thread_priority};

use super::{DagSchedule, MAX_SPIN_ITERATIONS};
use crate::{
    ProcessContext,
    engine::{state::AudioThreadState, types::ParallelTask},
    graph::DenseNodeId,
};

/// Number of pre-allocated detachable batch slots inside `AudioThreadPool`.
pub(super) const DETACHABLE_SLOT_COUNT: usize = 4;

/// Bitmask for extracting the 2-bit slot index from a packed dispatch token.
const SLOT_INDEX_MASK: u64 = (DETACHABLE_SLOT_COUNT as u64) - 1;

/// Bit shift for the slot index inside the packed `dispatch_token`.
const SLOT_INDEX_SHIFT: u32 = 1;

/// Bit shift for the monotonic generation counter inside `dispatch_token`.
const GENERATION_SHIFT: u32 = 3;

/// Active bit mask inside `dispatch_token` (`1` = batch active, `0` = idle).
const ACTIVE_BIT_MASK: u64 = 1;

/// Yield rounds before backing off to a short sleep inside `finish_pending`.
const RETIRE_YIELD_ROUNDS: u32 = 16;

/// Short backoff sleep duration while retiring a genuinely wedged late worker.
const RETIRE_SLEEP_MICROS: u64 = 250;

/// Fallback priority value when `SCHED_FIFO` cannot be acquired.
#[cfg(all(feature = "thread-priority", unix))]
const FALLBACK_THREAD_PRIORITY_U8: u8 = 0;

const _: () = assert!(DETACHABLE_SLOT_COUNT.is_power_of_two());
const _: () = assert!(DETACHABLE_SLOT_COUNT <= (1usize << (GENERATION_SHIFT - SLOT_INDEX_SHIFT)));

/// A `'static`, thread-safe work payload executed inside a pre-allocated
/// [`super::AudioThreadPool`] slot with non-blocking fail-closed deadline enforcement.
///
/// Because the payload is `Arc`-owned rather than borrowing the caller's stack
/// frame, if a worker misses the deadline, the audio thread can return
/// [`super::ParallelExecStatus::TimedOut`] immediately while the late worker finishes
/// safely inside its retired slot without aliasing active output buffers.
pub trait PoolJob: Send + Sync + 'static {
    /// Executes task `task_idx`.
    fn run_task(&self, task_idx: usize);
}

/// Describes one intra-DAG input port connection between two macro-units in a
/// fused multi-layer graph execution span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DagIntraWire {
    /// Destination input port index on the consuming task's head node.
    pub dst_port: usize,
    /// Upstream task index within the same [`CachedGraphDag`].
    pub src_task: usize,
    /// Output port index on the upstream task's final node.
    pub src_port: usize,
}

/// Inline list of intra-DAG input port wirings for one macro-unit.
pub type DagWireList = smallvec::SmallVec<[DagIntraWire; 8]>;

/// Unit specification inside a cached multi-layer DAG span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DagUnitSpec {
    /// Single standalone graph node.
    Node(DenseNodeId),
    /// Fused linear chain executed back-to-back as a single macro-node.
    Chain(Vec<DenseNodeId>),
}

/// Pre-compiled multi-layer DAG execution span cached inside [`super::AudioThreadPool`].
pub struct CachedGraphDag {
    /// First layer index (inclusive) covered by this DAG span.
    pub start_layer: usize,
    /// End layer index (exclusive) covered by this DAG span.
    pub end_layer: usize,
    /// Ordered list of macro-units (`0..units.len()`).
    pub units: Vec<DagUnitSpec>,
    /// Per-unit intra-DAG wire sources cloned on worker threads before task execution.
    pub unit_wires: Vec<DagWireList>,
    /// Zero-allocation CSR DAG dependency schedule over `0..units.len()`.
    pub schedule: DagSchedule,
    /// Pre-allocated `ParallelTask` slots reused across steady-state audio blocks.
    pub tasks_scratch: Vec<ParallelTask>,
}

impl fmt::Debug for CachedGraphDag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedGraphDag")
            .field("start_layer", &self.start_layer)
            .field("end_layer", &self.end_layer)
            .field("units", &self.units.len())
            .field("schedule", &self.schedule)
            .finish_non_exhaustive()
    }
}

/// Topology-fingerprinted cache of all multi-layer DAG spans for an `AudioThreadState`.
#[derive(Debug)]
pub struct CachedDagPlan {
    /// Structural FNV-1a fingerprint of the topology when this plan was built.
    pub fingerprint: u64,
    /// Disjoint multi-layer DAG spans sorted by `start_layer`.
    pub spans: Vec<CachedGraphDag>,
}

/// Execution mode encoded in [`BatchSlot::work_kind`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SlotWorkKind {
    Idle = 0,
    BorrowedTasks = 1,
    BorrowedClosure = 2,
    BorrowedDagClosure = 3,
    OwnedFlat = 4,
    OwnedDag = 5,
    BorrowedDagTasks = 6,
}

impl SlotWorkKind {
    #[inline]
    const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::BorrowedTasks,
            2 => Self::BorrowedClosure,
            3 => Self::BorrowedDagClosure,
            4 => Self::OwnedFlat,
            5 => Self::OwnedDag,
            6 => Self::BorrowedDagTasks,
            _ => Self::Idle,
        }
    }
}

/// Type-erased trampoline for borrowed `Fn(usize) + Sync` closures.
pub(super) type BorrowedFnTrampoline = unsafe fn(*const (), usize);

/// Invokes a borrowed `F: Fn(usize) + Sync` through a type-erased pointer.
///
/// # Safety
/// `data` must point to a live `F` for the entire duration of the call.
pub(super) unsafe fn invoke_borrowed_closure<F: Fn(usize) + Sync>(
    data: *const (),
    task_idx: usize,
) {
    // SAFETY: Caller guarantees `data` points to a valid `F` that outlives all active workers.
    let func = unsafe { &*data.cast::<F>() };
    func(task_idx);
}

/// RAII guard ensuring `slot.active_workers` is decremented on every exit path.
struct ActiveWorkerGuard<'a>(&'a AtomicUsize);

impl Drop for ActiveWorkerGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Lock-free spin guard serializing coordinator calls on `&AudioThreadPool`.
pub(super) struct CoordinatorGuard<'a>(&'a AtomicBool);

impl<'a> CoordinatorGuard<'a> {
    #[inline]
    pub(super) fn acquire(flag: &'a AtomicBool) -> Self {
        let mut spins: u32 = 0;
        while flag.load(Ordering::Relaxed) || flag.swap(true, Ordering::Acquire) {
            spins = spins.saturating_add(1);
            if spins > MAX_SPIN_ITERATIONS {
                thread::yield_now();
                spins = 0;
            } else {
                core::hint::spin_loop();
            }
        }
        Self(flag)
    }
}

impl Drop for CoordinatorGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Pre-allocated execution slot shared between coordinator and worker threads.
pub(super) struct BatchSlot {
    pub(super) work_kind: AtomicU8,
    pub(super) active_workers: AtomicUsize,
    pub(super) next_task: AtomicUsize,
    pub(super) num_tasks: AtomicUsize,
    pub(super) completed_tasks: AtomicUsize,
    pub(super) cancelled: AtomicBool,
    pub(super) panic_poison: AtomicBool,
    pub(super) retired: AtomicBool,
    pub(super) tasks_ptr: AtomicPtr<ParallelTask>,
    pub(super) dag_wires_ptr: AtomicPtr<DagWireList>,
    pub(super) context_ptr: AtomicPtr<()>,
    pub(super) frames: AtomicUsize,
    pub(super) borrowed_dag_ptr: AtomicPtr<DagSchedule>,
    pub(super) borrowed_fn_data: AtomicPtr<()>,
    pub(super) borrowed_fn_trampoline: AtomicPtr<()>,
    pub(super) owned_job: UnsafeCell<Option<Arc<dyn PoolJob>>>,
    pub(super) owned_dag: UnsafeCell<Option<Arc<DagSchedule>>>,
}

// SAFETY: `owned_job` and `owned_dag` inside `UnsafeCell` are mutated exclusively by the
// coordinator (serialized via `CoordinatorGuard`) only when `dispatch_token` is idle and
// `active_workers == 0` (enforced by Dekker SeqCst ordering). Workers only obtain shared `&`
// references to the inner `Send + Sync + 'static` `Arc`s while holding `active_workers >= 1`.
unsafe impl Send for BatchSlot {}
// SAFETY: See `Send` invariant above; all other fields are atomics.
unsafe impl Sync for BatchSlot {}

impl BatchSlot {
    const fn new() -> Self {
        Self {
            work_kind: AtomicU8::new(SlotWorkKind::Idle as u8),
            active_workers: AtomicUsize::new(0),
            next_task: AtomicUsize::new(0),
            num_tasks: AtomicUsize::new(0),
            completed_tasks: AtomicUsize::new(0),
            cancelled: AtomicBool::new(false),
            panic_poison: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            tasks_ptr: AtomicPtr::new(core::ptr::null_mut()),
            dag_wires_ptr: AtomicPtr::new(core::ptr::null_mut()),
            context_ptr: AtomicPtr::new(core::ptr::null_mut()),
            frames: AtomicUsize::new(0),
            borrowed_dag_ptr: AtomicPtr::new(core::ptr::null_mut()),
            borrowed_fn_data: AtomicPtr::new(core::ptr::null_mut()),
            borrowed_fn_trampoline: AtomicPtr::new(core::ptr::null_mut()),
            owned_job: UnsafeCell::new(None),
            owned_dag: UnsafeCell::new(None),
        }
    }

    #[inline]
    pub(super) fn reset_counters(&self, kind: SlotWorkKind, num_tasks: usize) {
        self.next_task.store(0, Ordering::Relaxed);
        self.num_tasks.store(num_tasks, Ordering::Relaxed);
        self.completed_tasks.store(0, Ordering::Relaxed);
        self.cancelled.store(false, Ordering::Relaxed);
        self.panic_poison.store(false, Ordering::Relaxed);
        self.retired.store(false, Ordering::Relaxed);
        self.work_kind.store(kind as u8, Ordering::Relaxed);
    }

    #[inline]
    pub(super) fn clear_borrowed_ptrs(&self) {
        self.tasks_ptr
            .store(core::ptr::null_mut(), Ordering::Release);
        self.dag_wires_ptr
            .store(core::ptr::null_mut(), Ordering::Release);
        self.context_ptr
            .store(core::ptr::null_mut(), Ordering::Release);
        self.borrowed_dag_ptr
            .store(core::ptr::null_mut(), Ordering::Release);
        self.borrowed_fn_data
            .store(core::ptr::null_mut(), Ordering::Release);
        self.borrowed_fn_trampoline
            .store(core::ptr::null_mut(), Ordering::Release);
        self.work_kind
            .store(SlotWorkKind::Idle as u8, Ordering::Release);
    }

    /// Clears `owned_job` and `owned_dag` once no workers are active in this slot.
    ///
    /// # Safety
    /// Caller must hold `CoordinatorGuard`, `dispatch_token` must not reference this
    /// slot as active, and `self.active_workers.load(Ordering::SeqCst)` must be `0`.
    pub(super) unsafe fn clear_owned_payloads(&self) {
        // SAFETY: Exclusive coordinator access after all workers have exited this slot.
        unsafe {
            *self.owned_job.get() = None;
            *self.owned_dag.get() = None;
        }
        self.work_kind
            .store(SlotWorkKind::Idle as u8, Ordering::Release);
    }

    #[inline]
    pub(super) fn drain_active_workers(&self, allow_sleep_backoff: bool) {
        let mut spins: u32 = 0;
        let mut yields: u32 = 0;
        while self.active_workers.load(Ordering::SeqCst) > 0 {
            spins = spins.saturating_add(1);
            if spins > MAX_SPIN_ITERATIONS {
                spins = 0;
                if allow_sleep_backoff && yields >= RETIRE_YIELD_ROUNDS {
                    thread::sleep(Duration::from_micros(RETIRE_SLEEP_MICROS));
                } else {
                    yields = yields.saturating_add(1);
                    thread::yield_now();
                }
            } else {
                core::hint::spin_loop();
            }
        }
    }
}

/// Shared lock-free state accessed by the coordinator and all pool workers.
pub(super) struct WorkerSharedState {
    pub(super) dispatch_token: AtomicU64,
    pub(super) terminate: AtomicBool,
    pub(super) coordinator_busy: AtomicBool,
    pub(super) parked_workers: AtomicUsize,
    pub(super) next_slot: AtomicUsize,
    pub(super) timeout_count: AtomicU64,
    pub(super) retired_slots_count: AtomicU64,
    pub(super) dag_dispatch_count: AtomicU64,
    pub(super) slots: [BatchSlot; DETACHABLE_SLOT_COUNT],
}

impl WorkerSharedState {
    pub(super) fn new() -> Self {
        Self {
            dispatch_token: AtomicU64::new(0),
            terminate: AtomicBool::new(false),
            coordinator_busy: AtomicBool::new(false),
            parked_workers: AtomicUsize::new(0),
            next_slot: AtomicUsize::new(0),
            timeout_count: AtomicU64::new(0),
            retired_slots_count: AtomicU64::new(0),
            dag_dispatch_count: AtomicU64::new(0),
            slots: core::array::from_fn(|_idx| BatchSlot::new()),
        }
    }

    #[inline]
    pub(super) fn publish_slot(&self, slot_idx: usize) -> u64 {
        let prev = self.dispatch_token.load(Ordering::Relaxed);
        let next_gen = (prev >> GENERATION_SHIFT).wrapping_add(1);
        let active_token = (next_gen << GENERATION_SHIFT)
            | (((slot_idx as u64) & SLOT_INDEX_MASK) << SLOT_INDEX_SHIFT)
            | ACTIVE_BIT_MASK;
        self.dispatch_token.store(active_token, Ordering::SeqCst);
        active_token
    }

    #[inline]
    pub(super) fn deactivate_token(&self, active_token: u64) {
        let idle_token = active_token & !ACTIVE_BIT_MASK;
        self.dispatch_token.store(idle_token, Ordering::SeqCst);
    }
}

#[inline]
pub(super) fn run_parallel_task_isolated(
    slot: &BatchSlot,
    task: &mut ParallelTask,
    frames: usize,
    context: &ProcessContext,
) {
    if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        AudioThreadState::execute_parallel_task(task, frames, context);
    })) {
        slot.panic_poison.store(true, Ordering::Release);
        if !crate::safety::is_in_real_time_context() {
            crate::logging::error!("Audio worker panicked during task: {err:?}");
        }
    }
}

#[inline]
pub(super) fn run_owned_job_task_isolated(slot: &BatchSlot, job: &Arc<dyn PoolJob>, idx: usize) {
    if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        job.run_task(idx);
    })) {
        slot.panic_poison.store(true, Ordering::Release);
        if !crate::safety::is_in_real_time_context() {
            crate::logging::error!("Audio worker panicked during slot task {idx}: {err:?}");
        }
    }
}

#[inline]
pub(super) fn execute_dag_item_isolated<F: Fn(usize)>(
    slot: &BatchSlot,
    schedule: &DagSchedule,
    task_idx: usize,
    func: &F,
) {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        func(task_idx);
    })) {
        Ok(()) => {
            if let Err(overflow_task) = schedule.complete_task(task_idx) {
                slot.panic_poison.store(true, Ordering::Release);
                slot.cancelled.store(true, Ordering::Release);
                if !crate::safety::is_in_real_time_context() {
                    crate::logging::error!(
                        "DagSchedule ready queue overflow for task {overflow_task}"
                    );
                }
            } else {
                slot.completed_tasks.fetch_add(1, Ordering::Release);
            }
        }
        Err(err) => {
            slot.panic_poison.store(true, Ordering::Release);
            slot.cancelled.store(true, Ordering::Release);
            if !crate::safety::is_in_real_time_context() {
                crate::logging::error!("AudioThreadPool DAG task {task_idx} panicked: {err:?}");
            }
        }
    }
}

pub(super) fn drive_dag_loop_no_deadline<F: Fn(usize)>(
    slot: &BatchSlot,
    schedule: &DagSchedule,
    num_tasks: usize,
    func: F,
) {
    let mut idle_spins: u32 = 0;
    while slot.completed_tasks.load(Ordering::Acquire) < num_tasks {
        if slot.cancelled.load(Ordering::Acquire) {
            return;
        }
        if let Some(task_idx) = schedule.pop_ready() {
            idle_spins = 0;
            execute_dag_item_isolated(slot, schedule, task_idx, &func);
        } else {
            idle_spins = idle_spins.saturating_add(1);
            if idle_spins > MAX_SPIN_ITERATIONS {
                thread::yield_now();
                idle_spins = 0;
            } else {
                core::hint::spin_loop();
            }
        }
    }
}

/// Resolves intra-DAG input wires for `task_idx` from already-completed upstream
/// task outputs, then executes `task_idx` on the current thread.
///
/// # Safety
/// `tasks_ptr` must point to a valid slice of `num_tasks` `ParallelTask`s and
/// `wires_ptr` to `num_tasks` `DagWireList`s. Every `wire.src_task` listed in
/// `wires_ptr[task_idx]` must be `< num_tasks`, `!= task_idx`, and have already
/// finished writing its `outputs` with a happens-before edge prior to this call.
pub(super) unsafe fn execute_dag_parallel_task(
    tasks_ptr: *mut ParallelTask,
    wires_ptr: *const DagWireList,
    num_tasks: usize,
    task_idx: usize,
    frames: usize,
    context: &ProcessContext,
) {
    // SAFETY: Caller guarantees `task_idx < num_tasks` and exclusive access to `tasks_ptr[task_idx]`.
    let wires = unsafe { &*wires_ptr.add(task_idx) };
    // SAFETY: `task_idx` is popped once from the ready queue, giving exclusive `&mut` access.
    let task = unsafe { &mut *tasks_ptr.add(task_idx) };
    if !wires.is_empty() {
        // SAFETY: Caller guarantees every `wire.src_task < num_tasks` finished before
        // `task_idx` became ready and does not alias `task`.
        unsafe {
            AudioThreadState::inject_dag_wire_inputs(task, tasks_ptr, num_tasks, wires);
        }
    }
    AudioThreadState::execute_parallel_task(task, frames, context);
}

/// Attempts to set real-time `SCHED_FIFO` priority on Unix, falling back to standard priority.
#[cfg(all(feature = "thread-priority", unix))]
pub(super) fn set_realtime_thread_priority() {
    static WARNED_SCHED_FIFO: AtomicBool = AtomicBool::new(false);
    static WARNED_FALLBACK: AtomicBool = AtomicBool::new(false);
    static LOGGED_FALLBACK_INFO: AtomicBool = AtomicBool::new(false);
    let thread_id = thread_native_id();
    if let Err(err) = set_thread_priority_and_policy(
        thread_id,
        ThreadPriority::Max,
        ThreadSchedulePolicy::Realtime(RealtimeThreadSchedulePolicy::Fifo),
    ) {
        if !WARNED_SCHED_FIFO.swap(true, Ordering::Relaxed) {
            crate::logging::info!(
                "Failed to set SCHED_FIFO for audio workers (showing once): {err:?}. Trying fallback."
            );
        }
        let fallback_priority = match ThreadPriorityValue::try_from(FALLBACK_THREAD_PRIORITY_U8) {
            Ok(val) => ThreadPriority::Crossplatform(val),
            Err(prio_err) => {
                if !WARNED_FALLBACK.swap(true, Ordering::Relaxed) {
                    crate::logging::warn!(
                        "Fallback ThreadPriorityValue(0) rejected ({prio_err:?}); using ThreadPriority::Min"
                    );
                }
                ThreadPriority::Min
            }
        };
        if let Err(err2) = set_thread_priority_and_policy(
            thread_id,
            fallback_priority,
            ThreadSchedulePolicy::Normal(NormalThreadSchedulePolicy::Other),
        ) {
            if !WARNED_FALLBACK.swap(true, Ordering::Relaxed) {
                crate::logging::warn!(
                    "Failed to set fallback priority for audio workers (showing once): {err2:?}"
                );
            }
        } else if !LOGGED_FALLBACK_INFO.swap(true, Ordering::Relaxed) {
            crate::logging::info!("Fell back to standard priority for audio workers");
        }
    }
}

/// Attempts to elevate audio worker priority on non-Unix targets (e.g. Windows).
#[cfg(all(feature = "thread-priority", not(unix)))]
pub(super) fn set_realtime_thread_priority() {
    static WARNED_PRIORITY: AtomicBool = AtomicBool::new(false);
    if let Err(err) = set_current_thread_priority(ThreadPriority::Max)
        && !WARNED_PRIORITY.swap(true, Ordering::Relaxed)
    {
        crate::logging::info!(
            "Failed to elevate audio worker thread priority (showing once): {err:?}"
        );
    }
}

/// No-op when `thread-priority` feature is disabled.
#[cfg(not(feature = "thread-priority"))]
pub(super) const fn set_realtime_thread_priority() {}

/// Main worker loop: waits for an active dispatch token, claims tasks, and exits cleanly.
pub(super) fn worker_loop(state: &WorkerSharedState) {
    let mut local_token: u64 = 0;
    loop {
        let mut spins: u32 = 0;
        let slot_idx = loop {
            if state.terminate.load(Ordering::Acquire) {
                return;
            }
            let token = state.dispatch_token.load(Ordering::SeqCst);
            if (token & ACTIVE_BIT_MASK) == ACTIVE_BIT_MASK && token != local_token {
                let idx = ((token >> SLOT_INDEX_SHIFT) & SLOT_INDEX_MASK) as usize;
                let slot = &state.slots[idx];
                slot.active_workers.fetch_add(1, Ordering::SeqCst);
                if state.dispatch_token.load(Ordering::SeqCst) == token {
                    local_token = token;
                    break idx;
                }
                slot.active_workers.fetch_sub(1, Ordering::SeqCst);
            }
            spins = spins.saturating_add(1);
            if spins > MAX_SPIN_ITERATIONS {
                state.parked_workers.fetch_add(1, Ordering::SeqCst);
                let should_park = !state.terminate.load(Ordering::SeqCst) && {
                    let tok = state.dispatch_token.load(Ordering::SeqCst);
                    (tok & ACTIVE_BIT_MASK) == 0 || tok == local_token
                };
                if should_park {
                    thread::park();
                }
                state.parked_workers.fetch_sub(1, Ordering::SeqCst);
                spins = 0;
            } else {
                core::hint::spin_loop();
            }
        };

        let slot = &state.slots[slot_idx];
        let _active_guard = ActiveWorkerGuard(&slot.active_workers);
        let _denormal_guard = crate::dsp::denormal::ScopedFlushDenormal::new();
        worker_execute_slot(slot);
    }
}

fn worker_execute_slot(slot: &BatchSlot) {
    let kind = SlotWorkKind::from_u8(slot.work_kind.load(Ordering::Acquire));
    let num_tasks = slot.num_tasks.load(Ordering::Acquire);
    match kind {
        SlotWorkKind::Idle => {}
        SlotWorkKind::BorrowedTasks => {
            let t_ptr = slot.tasks_ptr.load(Ordering::Acquire);
            let c_ptr = slot.context_ptr.load(Ordering::Acquire);
            let frame_count = slot.frames.load(Ordering::Acquire);
            if !t_ptr.is_null() && !c_ptr.is_null() {
                loop {
                    if slot.cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    let idx = slot.next_task.fetch_add(1, Ordering::AcqRel);
                    if idx >= num_tasks || slot.cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    // SAFETY: Coordinator holds `t_ptr` and `c_ptr` valid until
                    // `active_workers` drains to 0; each `idx` is claimed once.
                    unsafe {
                        let task = &mut *t_ptr.add(idx);
                        let context = &*c_ptr.cast::<ProcessContext<'_>>();
                        run_parallel_task_isolated(slot, task, frame_count, context);
                    }
                    slot.completed_tasks.fetch_add(1, Ordering::Release);
                }
            }
        }
        SlotWorkKind::BorrowedClosure => {
            let data_ptr = slot.borrowed_fn_data.load(Ordering::Acquire);
            let trampoline_ptr = slot.borrowed_fn_trampoline.load(Ordering::Acquire);
            if !data_ptr.is_null() && !trampoline_ptr.is_null() {
                // SAFETY: `trampoline_ptr` was written from a `BorrowedFnTrampoline`
                // function pointer in `process_with_deadline`.
                let trampoline = unsafe {
                    core::mem::transmute::<*mut (), BorrowedFnTrampoline>(trampoline_ptr)
                };
                loop {
                    if slot.cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    let idx = slot.next_task.fetch_add(1, Ordering::AcqRel);
                    if idx >= num_tasks || slot.cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        // SAFETY: `data_ptr` outlives all active workers in this slot.
                        unsafe { trampoline(data_ptr, idx) };
                    })) {
                        slot.panic_poison.store(true, Ordering::Release);
                        if !crate::safety::is_in_real_time_context() {
                            crate::logging::error!(
                                "Audio worker panicked during closure task {idx}: {err:?}"
                            );
                        }
                    }
                    slot.completed_tasks.fetch_add(1, Ordering::Release);
                }
            }
        }
        SlotWorkKind::BorrowedDagClosure => {
            let dag_ptr = slot.borrowed_dag_ptr.load(Ordering::Acquire);
            let data_ptr = slot.borrowed_fn_data.load(Ordering::Acquire);
            let trampoline_ptr = slot.borrowed_fn_trampoline.load(Ordering::Acquire);
            if !dag_ptr.is_null() && !data_ptr.is_null() && !trampoline_ptr.is_null() {
                // SAFETY: `dag_ptr` and `data_ptr` remain live until `active_workers == 0`,
                // and `trampoline_ptr` was stored from `BorrowedFnTrampoline`.
                let (dag, trampoline) = unsafe {
                    (
                        &*dag_ptr,
                        core::mem::transmute::<*mut (), BorrowedFnTrampoline>(trampoline_ptr),
                    )
                };
                drive_dag_loop_no_deadline(slot, dag, num_tasks, |task_idx| {
                    // SAFETY: `data_ptr` outlives all active workers in this slot.
                    unsafe { trampoline(data_ptr, task_idx) };
                });
            }
        }
        SlotWorkKind::BorrowedDagTasks => {
            let dag_ptr = slot.borrowed_dag_ptr.load(Ordering::Acquire);
            let tasks_ptr = slot.tasks_ptr.load(Ordering::Acquire);
            let wires_ptr = slot.dag_wires_ptr.load(Ordering::Acquire);
            let c_ptr = slot.context_ptr.load(Ordering::Acquire);
            let frame_count = slot.frames.load(Ordering::Acquire);
            if !dag_ptr.is_null()
                && !tasks_ptr.is_null()
                && !wires_ptr.is_null()
                && !c_ptr.is_null()
            {
                // SAFETY: All borrowed pointers stay valid until `active_workers == 0`.
                let (dag, context) = unsafe { (&*dag_ptr, &*c_ptr.cast::<ProcessContext<'_>>()) };
                drive_dag_loop_no_deadline(slot, dag, num_tasks, |task_idx| {
                    // SAFETY: `DagSchedule` guarantees upstream completion happens-before
                    // downstream dispatch and single ownership of `tasks_ptr[task_idx]`.
                    unsafe {
                        execute_dag_parallel_task(
                            tasks_ptr,
                            wires_ptr,
                            num_tasks,
                            task_idx,
                            frame_count,
                            context,
                        );
                    }
                });
            }
        }
        SlotWorkKind::OwnedFlat => {
            // SAFETY: `owned_job` is populated before publishing and kept alive until
            // `active_workers` drains to 0 (including across retired timeouts).
            let job_opt = unsafe { (*slot.owned_job.get()).as_ref() };
            if let Some(job) = job_opt {
                loop {
                    if slot.cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    let idx = slot.next_task.fetch_add(1, Ordering::AcqRel);
                    if idx >= num_tasks || slot.cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    run_owned_job_task_isolated(slot, job, idx);
                    slot.completed_tasks.fetch_add(1, Ordering::Release);
                }
            }
        }
        SlotWorkKind::OwnedDag => {
            // SAFETY: `owned_dag` and `owned_job` remain live until `active_workers == 0`.
            let (dag_opt, job_opt) = unsafe {
                (
                    (*slot.owned_dag.get()).as_ref(),
                    (*slot.owned_job.get()).as_ref(),
                )
            };
            if let (Some(dag), Some(job)) = (dag_opt, job_opt) {
                drive_dag_loop_no_deadline(slot, dag, num_tasks, |task_idx| {
                    job.run_task(task_idx);
                });
            }
        }
    }
}
