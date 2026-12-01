//! Coordinator implementation of [`AudioThreadPool`].

use alloc::{sync::Arc, vec::Vec};
use core::{
    fmt,
    sync::atomic::{AtomicUsize, Ordering},
};
use std::{
    thread::{self, JoinHandle},
    time::Instant,
};

use super::{
    DEADLINE_CHECK_STRIDE, DagSchedule, MAX_SPIN_ITERATIONS, ParallelExecStatus,
    slot::{
        BatchSlot, BorrowedFnTrampoline, CachedDagPlan, CoordinatorGuard, DETACHABLE_SLOT_COUNT,
        DagWireList, PoolJob, SlotWorkKind, WorkerSharedState, drive_dag_loop_no_deadline,
        execute_dag_item_isolated, execute_dag_parallel_task, invoke_borrowed_closure,
        run_owned_job_task_isolated, run_parallel_task_isolated, set_realtime_thread_priority,
        worker_loop,
    },
};
use crate::{
    ProcessContext,
    engine::{state::AudioThreadState, types::ParallelTask},
};

/// Default maximum worker threads spawned by [`AudioThreadPool::default`].
const DEFAULT_MAX_WORKERS: usize = 4;

/// Bundled wall-clock deadline start instant and budget in microseconds.
#[derive(Debug, Clone, Copy)]
struct DeadlineBudget {
    start: Option<Instant>,
    budget_micros: Option<u64>,
}

impl DeadlineBudget {
    #[inline]
    fn start(deadline_micros: Option<u64>) -> Self {
        Self {
            start: deadline_micros.map(|_us| Instant::now()),
            budget_micros: deadline_micros,
        }
    }

    #[inline]
    fn is_expired(self) -> bool {
        match (self.start, self.budget_micros) {
            (Some(t0), Some(budget_us)) => (t0.elapsed().as_micros() as u64) >= budget_us,
            _ => false,
        }
    }
}

/// Lock-free, deadline-bounded thread pool for real-time parallel DSP and DAG execution.
pub struct AudioThreadPool {
    state: Arc<WorkerSharedState>,
    workers: Vec<JoinHandle<()>>,
    worker_threads: Vec<thread::Thread>,
    cached_dag_plan: Option<CachedDagPlan>,
}

impl fmt::Debug for AudioThreadPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioThreadPool")
            .field("workers", &self.worker_threads.len())
            .field("pending_workers", &self.pending_workers())
            .field("timeout_count", &self.timeout_count())
            .finish_non_exhaustive()
    }
}

impl Default for AudioThreadPool {
    fn default() -> Self {
        let num_threads = thread::available_parallelism()
            .map_or(DEFAULT_MAX_WORKERS, core::num::NonZero::get)
            .min(DEFAULT_MAX_WORKERS);
        Self::new(num_threads)
    }
}

impl AudioThreadPool {
    /// Creates a new pool with `num_threads` pre-warmed worker threads.
    #[must_use]
    pub fn new(num_threads: usize) -> Self {
        let state = Arc::new(WorkerSharedState::new());
        let prewarmed_workers = Arc::new(AtomicUsize::new(0));

        let mut workers = Vec::with_capacity(num_threads);
        let mut worker_threads = Vec::with_capacity(num_threads);

        for _idx in 0..num_threads {
            let state_c = Arc::clone(&state);
            let prewarmed_c = Arc::clone(&prewarmed_workers);

            let handle = thread::spawn(move || {
                set_realtime_thread_priority();
                AudioThreadState::prewarm_worker_thread();
                prewarmed_c.fetch_add(1, Ordering::Release);
                worker_loop(&state_c);
            });

            worker_threads.push(handle.thread().clone());
            workers.push(handle);
        }

        Self::wait_for_prewarm(&prewarmed_workers, num_threads);

        Self {
            state,
            workers,
            worker_threads,
            cached_dag_plan: None,
        }
    }

    /// Returns the number of background worker threads owned by this pool.
    #[inline]
    #[must_use]
    pub const fn worker_count(&self) -> usize {
        self.worker_threads.len()
    }

    /// Returns the number of late worker threads currently still running inside
    /// retired timed-out batch slots.
    #[inline]
    #[must_use]
    pub fn pending_workers(&self) -> usize {
        self.state
            .slots
            .iter()
            .filter(|slot| slot.retired.load(Ordering::Acquire))
            .map(|slot| slot.active_workers.load(Ordering::Acquire))
            .sum()
    }

    /// Returns `true` if any timed-out batch slot is awaiting retirement via
    /// [`Self::finish_pending`].
    #[inline]
    #[must_use]
    pub fn has_pending_workers(&self) -> bool {
        self.state
            .slots
            .iter()
            .any(|slot| slot.retired.load(Ordering::Acquire))
    }

    /// Returns the total number of parallel dispatches that tripped their deadline budget.
    #[inline]
    #[must_use]
    pub fn timeout_count(&self) -> u64 {
        self.state.timeout_count.load(Ordering::Relaxed)
    }

    /// Returns the total number of retired timed-out slots drained via [`Self::finish_pending`].
    #[inline]
    #[must_use]
    pub fn retired_slots_count(&self) -> u64 {
        self.state.retired_slots_count.load(Ordering::Relaxed)
    }

    /// Returns the total number of DAG dispatches executed by this pool.
    #[inline]
    #[must_use]
    pub fn dag_dispatch_count(&self) -> u64 {
        self.state.dag_dispatch_count.load(Ordering::Relaxed)
    }

    /// Takes ownership of the cached multi-layer DAG plan for zero-allocation execution.
    #[inline]
    pub(crate) const fn take_cached_dag_plan(&mut self) -> Option<CachedDagPlan> {
        self.cached_dag_plan.take()
    }

    /// Restores the cached multi-layer DAG plan after execution.
    #[inline]
    pub(crate) fn restore_cached_dag_plan(&mut self, plan: Option<CachedDagPlan>) {
        self.cached_dag_plan = plan;
    }

    /// Waits for all late workers from any previously timed-out detachable slots to exit,
    /// safely drops their retired payloads, and resets those slots for reuse.
    ///
    /// Returns the number of retired slots drained (`0` when none were pending).
    #[must_use]
    pub fn finish_pending(&self) -> usize {
        let _coord = CoordinatorGuard::acquire(&self.state.coordinator_busy);
        self.finish_pending_locked()
    }

    fn finish_pending_locked(&self) -> usize {
        let mut retired_drained = 0usize;
        for slot in &self.state.slots {
            if slot.retired.load(Ordering::Acquire) {
                slot.cancelled.store(true, Ordering::Release);
                slot.drain_active_workers(true);
                // SAFETY: Coordinator holds `CoordinatorGuard`, dispatch_token was
                // already deactivated on timeout, and `active_workers` just drained to 0.
                unsafe {
                    slot.clear_owned_payloads();
                }
                slot.clear_borrowed_ptrs();
                if slot.panic_poison.swap(false, Ordering::AcqRel)
                    && !crate::safety::is_in_real_time_context()
                {
                    crate::logging::error!(
                        "AudioThreadPool retired slot recovered from worker panic"
                    );
                }
                slot.retired.store(false, Ordering::Release);
                retired_drained += 1;
            }
        }
        if retired_drained > 0 {
            self.state
                .retired_slots_count
                .fetch_add(retired_drained as u64, Ordering::Relaxed);
        }
        retired_drained
    }

    /// Executes `tasks` in parallel across the pool and calling thread with no deadline.
    pub fn process(&self, tasks: &mut [ParallelTask], frames: usize, context: &ProcessContext) {
        let status = self.process_tasks_with_deadline(tasks, frames, context, None);
        debug_assert!(status.is_completed());
    }

    /// Executes `tasks` in parallel with an optional deadline budget in microseconds.
    ///
    /// Because `tasks` and `context` borrow the caller's stack frame, on deadline expiry
    /// all unclaimed tasks are cancelled immediately and any currently in-flight worker is
    /// drained before returning [`ParallelExecStatus::TimedOut`] so zero dangling pointers
    /// can ever occur.
    #[must_use]
    pub fn process_tasks_with_deadline(
        &self,
        tasks: &mut [ParallelTask],
        frames: usize,
        context: &ProcessContext,
        deadline_micros: Option<u64>,
    ) -> ParallelExecStatus {
        let _coord = CoordinatorGuard::acquire(&self.state.coordinator_busy);
        let retired = self.finish_pending_locked();
        debug_assert!(retired <= DETACHABLE_SLOT_COUNT);
        let tasks_len = tasks.len();
        if tasks_len == 0 {
            return ParallelExecStatus::Completed;
        }
        if tasks_len == 1 {
            Self::run_single_parallel_task(&mut tasks[0], frames, context);
            return ParallelExecStatus::Completed;
        }

        let slot_idx = self.acquire_slot_index();
        let slot = &self.state.slots[slot_idx];
        slot.reset_counters(SlotWorkKind::BorrowedTasks, tasks_len);
        slot.tasks_ptr.store(tasks.as_mut_ptr(), Ordering::Release);
        slot.context_ptr.store(
            core::ptr::from_ref(context).cast::<()>().cast_mut(),
            Ordering::Release,
        );
        slot.frames.store(frames, Ordering::Release);

        let deadline = DeadlineBudget::start(deadline_micros);
        let active_token = self.state.publish_slot(slot_idx);
        self.unpark_workers(tasks_len.saturating_sub(1));

        loop {
            if deadline.is_expired() {
                slot.cancelled.store(true, Ordering::Release);
                break;
            }
            let idx = slot.next_task.fetch_add(1, Ordering::AcqRel);
            if idx >= tasks_len || slot.cancelled.load(Ordering::Acquire) {
                break;
            }
            // SAFETY: `tasks` outlives this call and every `idx < tasks_len` is claimed once.
            let task = unsafe { &mut *tasks.as_mut_ptr().add(idx) };
            run_parallel_task_isolated(slot, task, frames, context);
            slot.completed_tasks.fetch_add(1, Ordering::Release);
        }

        let status = self.wait_borrowed_slot(slot, active_token, tasks_len, deadline);
        slot.clear_borrowed_ptrs();
        Self::report_and_clear_poison(slot);
        status
    }

    /// Executes `0..num_tasks` through borrowed closure `func` with an optional deadline.
    ///
    /// Calling thread participates alongside worker threads. On deadline expiry, unclaimed
    /// tasks are cancelled immediately and in-flight workers drain safely before returning
    /// [`ParallelExecStatus::TimedOut`] so `&func` never dangles.
    #[must_use]
    pub fn process_with_deadline<F>(
        &self,
        num_tasks: usize,
        deadline_micros: Option<u64>,
        func: F,
    ) -> ParallelExecStatus
    where
        F: Fn(usize) + Sync,
    {
        let _coord = CoordinatorGuard::acquire(&self.state.coordinator_busy);
        let retired = self.finish_pending_locked();
        debug_assert!(retired <= DETACHABLE_SLOT_COUNT);
        if num_tasks == 0 {
            return ParallelExecStatus::Completed;
        }
        if num_tasks == 1 {
            if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                func(0);
            })) && !crate::safety::is_in_real_time_context()
            {
                crate::logging::error!("AudioThreadPool single closure task panicked: {err:?}");
            }
            return ParallelExecStatus::Completed;
        }

        let slot_idx = self.acquire_slot_index();
        let slot = &self.state.slots[slot_idx];
        slot.reset_counters(SlotWorkKind::BorrowedClosure, num_tasks);
        let trampoline: BorrowedFnTrampoline = invoke_borrowed_closure::<F>;
        slot.borrowed_fn_data.store(
            core::ptr::from_ref(&func).cast::<()>().cast_mut(),
            Ordering::Release,
        );
        slot.borrowed_fn_trampoline
            .store(trampoline as *mut (), Ordering::Release);

        let deadline = DeadlineBudget::start(deadline_micros);
        let active_token = self.state.publish_slot(slot_idx);
        self.unpark_workers(num_tasks.saturating_sub(1));

        loop {
            if deadline.is_expired() {
                slot.cancelled.store(true, Ordering::Release);
                break;
            }
            let idx = slot.next_task.fetch_add(1, Ordering::AcqRel);
            if idx >= num_tasks || slot.cancelled.load(Ordering::Acquire) {
                break;
            }
            if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                func(idx);
            })) {
                slot.panic_poison.store(true, Ordering::Release);
                if !crate::safety::is_in_real_time_context() {
                    crate::logging::error!("AudioThreadPool closure task {idx} panicked: {err:?}");
                }
            }
            slot.completed_tasks.fetch_add(1, Ordering::Release);
        }

        let status = self.wait_borrowed_slot(slot, active_token, num_tasks, deadline);
        slot.clear_borrowed_ptrs();
        Self::report_and_clear_poison(slot);
        status
    }

    /// Executes an arbitrary [`DagSchedule`] through borrowed closure `func` using
    /// atomic dependency counters and a lock-free ready queue (zero global layer barriers).
    ///
    /// Calling thread participates alongside worker threads and honors `deadline_micros`
    /// with fail-closed cancellation.
    #[must_use]
    pub fn process_dag_with_deadline<F>(
        &self,
        schedule: &DagSchedule,
        deadline_micros: Option<u64>,
        func: F,
    ) -> ParallelExecStatus
    where
        F: Fn(usize) + Sync,
    {
        let _coord = CoordinatorGuard::acquire(&self.state.coordinator_busy);
        let retired = self.finish_pending_locked();
        debug_assert!(retired <= DETACHABLE_SLOT_COUNT);
        let num_tasks = schedule.len();
        if num_tasks == 0 {
            return ParallelExecStatus::Completed;
        }

        schedule.reset_and_seed();
        self.state
            .dag_dispatch_count
            .fetch_add(1, Ordering::Relaxed);
        let slot_idx = self.acquire_slot_index();
        let slot = &self.state.slots[slot_idx];
        slot.reset_counters(SlotWorkKind::BorrowedDagClosure, num_tasks);
        let trampoline: BorrowedFnTrampoline = invoke_borrowed_closure::<F>;
        slot.borrowed_dag_ptr
            .store(core::ptr::from_ref(schedule).cast_mut(), Ordering::Release);
        slot.borrowed_fn_data.store(
            core::ptr::from_ref(&func).cast::<()>().cast_mut(),
            Ordering::Release,
        );
        slot.borrowed_fn_trampoline
            .store(trampoline as *mut (), Ordering::Release);

        let deadline = DeadlineBudget::start(deadline_micros);
        let active_token = self.state.publish_slot(slot_idx);
        self.unpark_workers(num_tasks.saturating_sub(1));

        let status =
            self.participate_and_wait_dag(slot, schedule, active_token, num_tasks, deadline, func);
        slot.clear_borrowed_ptrs();
        Self::report_and_clear_poison(slot);
        status
    }

    /// Executes a pre-allocated multi-layer DAG of [`ParallelTask`] macro-units with
    /// direct intra-DAG buffer handoff on worker threads and zero global layer barriers.
    #[must_use]
    pub(crate) fn process_dag_tasks_with_deadline(
        &self,
        schedule: &DagSchedule,
        tasks: &mut [ParallelTask],
        unit_wires: &[DagWireList],
        frames: usize,
        context: &ProcessContext,
        deadline_micros: Option<u64>,
    ) -> ParallelExecStatus {
        let _coord = CoordinatorGuard::acquire(&self.state.coordinator_busy);
        let retired = self.finish_pending_locked();
        debug_assert!(retired <= DETACHABLE_SLOT_COUNT);
        let num_tasks = schedule.len().min(tasks.len()).min(unit_wires.len());
        if num_tasks == 0 {
            return ParallelExecStatus::Completed;
        }

        schedule.reset_and_seed();
        self.state
            .dag_dispatch_count
            .fetch_add(1, Ordering::Relaxed);
        let slot_idx = self.acquire_slot_index();
        let slot = &self.state.slots[slot_idx];
        slot.reset_counters(SlotWorkKind::BorrowedDagTasks, num_tasks);
        slot.borrowed_dag_ptr
            .store(core::ptr::from_ref(schedule).cast_mut(), Ordering::Release);
        slot.tasks_ptr.store(tasks.as_mut_ptr(), Ordering::Release);
        slot.dag_wires_ptr
            .store(unit_wires.as_ptr().cast_mut(), Ordering::Release);
        slot.context_ptr.store(
            core::ptr::from_ref(context).cast::<()>().cast_mut(),
            Ordering::Release,
        );
        slot.frames.store(frames, Ordering::Release);

        let deadline = DeadlineBudget::start(deadline_micros);
        let active_token = self.state.publish_slot(slot_idx);
        self.unpark_workers(num_tasks.saturating_sub(1));

        let tasks_raw = tasks.as_mut_ptr();
        let wires_raw = unit_wires.as_ptr();
        let status = self.participate_and_wait_dag(
            slot,
            schedule,
            active_token,
            num_tasks,
            deadline,
            |task_idx| {
                // SAFETY: `tasks_raw` and `wires_raw` outlive this call. `DagSchedule`
                // guarantees every upstream `wire.src_task` completed with AcqRel before
                // `task_idx` was enqueued, and each `task_idx` is popped at most once.
                unsafe {
                    execute_dag_parallel_task(
                        tasks_raw, wires_raw, num_tasks, task_idx, frames, context,
                    );
                }
            },
        );
        slot.clear_borrowed_ptrs();
        Self::report_and_clear_poison(slot);
        status
    }

    /// Executes an `Arc`-owned [`PoolJob`] inside a pre-allocated detachable slot with
    /// **non-blocking fail-closed deadline return**.
    ///
    /// When `deadline_micros` is `Some` and worker threads are present, workers execute
    /// the tasks while the calling thread enforces the deadline. If a worker hangs past
    /// the deadline, this method cancels unclaimed tasks, marks the slot retired, and
    /// returns [`ParallelExecStatus::TimedOut`] **immediately** without blocking on the
    /// wedged worker. Call [`Self::finish_pending`] (or start the next batch) to retire
    /// late workers cleanly once they exit.
    #[must_use]
    pub fn process_slot_with_deadline(
        &self,
        job: Arc<dyn PoolJob>,
        num_tasks: usize,
        deadline_micros: Option<u64>,
    ) -> ParallelExecStatus {
        let _coord = CoordinatorGuard::acquire(&self.state.coordinator_busy);
        let retired = self.finish_pending_locked();
        debug_assert!(retired <= DETACHABLE_SLOT_COUNT);
        if num_tasks == 0 {
            return ParallelExecStatus::Completed;
        }

        if self.worker_threads.is_empty() {
            return Self::run_owned_flat_inline(
                &job,
                num_tasks,
                DeadlineBudget::start(deadline_micros),
            );
        }

        let slot_idx = self.acquire_slot_index();
        let slot = &self.state.slots[slot_idx];
        slot.reset_counters(SlotWorkKind::OwnedFlat, num_tasks);
        // SAFETY: Coordinator holds `CoordinatorGuard`, `finish_pending_locked` drained
        // all retired slots, and `dispatch_token` has not published `slot_idx` yet.
        unsafe {
            *slot.owned_job.get() = Some(job);
        }

        let deadline = DeadlineBudget::start(deadline_micros);
        let active_token = self.state.publish_slot(slot_idx);
        if deadline_micros.is_some() {
            self.unpark_workers(num_tasks);
        } else {
            self.unpark_workers(num_tasks.saturating_sub(1));
            loop {
                let idx = slot.next_task.fetch_add(1, Ordering::AcqRel);
                if idx >= num_tasks || slot.cancelled.load(Ordering::Acquire) {
                    break;
                }
                // SAFETY: `owned_job` is populated and immutable until we clear it below.
                let job_ref = unsafe { (*slot.owned_job.get()).as_ref() };
                if let Some(j) = job_ref {
                    run_owned_job_task_isolated(slot, j, idx);
                }
                slot.completed_tasks.fetch_add(1, Ordering::Release);
            }
        }

        self.wait_detachable_slot(slot, active_token, num_tasks, deadline)
    }

    /// Executes an `Arc`-owned [`DagSchedule`] + [`PoolJob`] inside a pre-allocated
    /// detachable slot with dependency-counter ready-queue dispatch and **non-blocking
    /// fail-closed deadline return**.
    #[must_use]
    pub fn process_dag_slot_with_deadline(
        &self,
        schedule: Arc<DagSchedule>,
        job: Arc<dyn PoolJob>,
        deadline_micros: Option<u64>,
    ) -> ParallelExecStatus {
        let _coord = CoordinatorGuard::acquire(&self.state.coordinator_busy);
        let retired = self.finish_pending_locked();
        debug_assert!(retired <= DETACHABLE_SLOT_COUNT);
        let num_tasks = schedule.len();
        if num_tasks == 0 {
            return ParallelExecStatus::Completed;
        }

        schedule.reset_and_seed();
        if self.worker_threads.is_empty() {
            return Self::run_owned_dag_inline(
                &schedule,
                &job,
                DeadlineBudget::start(deadline_micros),
            );
        }

        let slot_idx = self.acquire_slot_index();
        let slot = &self.state.slots[slot_idx];
        slot.reset_counters(SlotWorkKind::OwnedDag, num_tasks);
        // SAFETY: Coordinator holds `CoordinatorGuard`, `finish_pending_locked` drained
        // all retired slots, and `dispatch_token` has not published `slot_idx` yet.
        unsafe {
            *slot.owned_dag.get() = Some(schedule);
            *slot.owned_job.get() = Some(job);
        }

        let deadline = DeadlineBudget::start(deadline_micros);
        let active_token = self.state.publish_slot(slot_idx);
        if deadline_micros.is_some() {
            self.unpark_workers(num_tasks);
        } else {
            self.unpark_workers(num_tasks.saturating_sub(1));
            // SAFETY: `owned_dag` and `owned_job` are live and immutable until cleared below.
            let (dag_opt, job_opt) = unsafe {
                (
                    (*slot.owned_dag.get()).as_ref(),
                    (*slot.owned_job.get()).as_ref(),
                )
            };
            if let (Some(dag), Some(job_ref)) = (dag_opt, job_opt) {
                drive_dag_loop_no_deadline(slot, dag, num_tasks, |task_idx| {
                    job_ref.run_task(task_idx);
                });
            }
        }

        self.wait_detachable_slot(slot, active_token, num_tasks, deadline)
    }

    fn acquire_slot_index(&self) -> usize {
        let raw = self.state.next_slot.fetch_add(1, Ordering::Relaxed);
        raw & (DETACHABLE_SLOT_COUNT - 1)
    }

    #[inline]
    fn unpark_workers(&self, count: usize) {
        if count == 0 || self.state.parked_workers.load(Ordering::SeqCst) == 0 {
            return;
        }
        for worker in &self.worker_threads {
            worker.unpark();
        }
    }

    fn wait_borrowed_slot(
        &self,
        slot: &BatchSlot,
        active_token: u64,
        num_tasks: usize,
        deadline: DeadlineBudget,
    ) -> ParallelExecStatus {
        let mut spins: u32 = 0;
        let mut timed_out =
            slot.cancelled.load(Ordering::Acquire) && !slot.panic_poison.load(Ordering::Acquire);

        while !timed_out && slot.completed_tasks.load(Ordering::Acquire) < num_tasks {
            if slot.panic_poison.load(Ordering::Acquire) && slot.cancelled.load(Ordering::Acquire) {
                break;
            }
            spins = spins.saturating_add(1);
            if (spins & (DEADLINE_CHECK_STRIDE - 1)) == 0 && deadline.is_expired() {
                slot.cancelled.store(true, Ordering::Release);
                timed_out = true;
                break;
            }
            if spins > MAX_SPIN_ITERATIONS {
                if deadline.is_expired() {
                    slot.cancelled.store(true, Ordering::Release);
                    timed_out = true;
                    break;
                }
                thread::yield_now();
                spins = 0;
            } else {
                core::hint::spin_loop();
            }
        }

        self.state.deactivate_token(active_token);
        let pending_at_cancel = if timed_out {
            slot.active_workers.load(Ordering::SeqCst)
        } else {
            0
        };
        slot.drain_active_workers(false);

        if timed_out && slot.completed_tasks.load(Ordering::Acquire) < num_tasks {
            self.state.timeout_count.fetch_add(1, Ordering::Relaxed);
            ParallelExecStatus::TimedOut {
                pending_workers: pending_at_cancel,
            }
        } else {
            ParallelExecStatus::Completed
        }
    }

    fn wait_detachable_slot(
        &self,
        slot: &BatchSlot,
        active_token: u64,
        num_tasks: usize,
        deadline: DeadlineBudget,
    ) -> ParallelExecStatus {
        let mut spins: u32 = 0;
        let mut timed_out = false;

        while slot.completed_tasks.load(Ordering::Acquire) < num_tasks {
            if slot.panic_poison.load(Ordering::Acquire) && slot.cancelled.load(Ordering::Acquire) {
                break;
            }
            spins = spins.saturating_add(1);
            if (spins & (DEADLINE_CHECK_STRIDE - 1)) == 0 && deadline.is_expired() {
                timed_out = true;
                break;
            }
            if spins > MAX_SPIN_ITERATIONS {
                if deadline.is_expired() {
                    timed_out = true;
                    break;
                }
                thread::yield_now();
                spins = 0;
            } else {
                core::hint::spin_loop();
            }
        }

        if timed_out && slot.completed_tasks.load(Ordering::Acquire) < num_tasks {
            slot.cancelled.store(true, Ordering::Release);
            slot.retired.store(true, Ordering::Release);
            self.state.deactivate_token(active_token);
            let pending_workers = slot.active_workers.load(Ordering::SeqCst);
            self.state.timeout_count.fetch_add(1, Ordering::Relaxed);
            return ParallelExecStatus::TimedOut { pending_workers };
        }

        self.state.deactivate_token(active_token);
        slot.drain_active_workers(false);
        // SAFETY: Dispatch token is idle and `active_workers` drained to 0.
        unsafe {
            slot.clear_owned_payloads();
        }
        Self::report_and_clear_poison(slot);
        ParallelExecStatus::Completed
    }

    fn participate_and_wait_dag<F>(
        &self,
        slot: &BatchSlot,
        schedule: &DagSchedule,
        active_token: u64,
        num_tasks: usize,
        deadline: DeadlineBudget,
        func: F,
    ) -> ParallelExecStatus
    where
        F: Fn(usize),
    {
        let mut idle_spins: u32 = 0;
        let mut timed_out = false;

        while slot.completed_tasks.load(Ordering::Acquire) < num_tasks {
            if slot.cancelled.load(Ordering::Acquire) {
                break;
            }
            if let Some(task_idx) = schedule.pop_ready() {
                idle_spins = 0;
                if deadline.is_expired() {
                    slot.cancelled.store(true, Ordering::Release);
                    timed_out = true;
                    break;
                }
                execute_dag_item_isolated(slot, schedule, task_idx, &func);
            } else {
                idle_spins = idle_spins.saturating_add(1);
                if (idle_spins & (DEADLINE_CHECK_STRIDE - 1)) == 0 && deadline.is_expired() {
                    slot.cancelled.store(true, Ordering::Release);
                    timed_out = true;
                    break;
                }
                if idle_spins > MAX_SPIN_ITERATIONS {
                    if deadline.is_expired() {
                        slot.cancelled.store(true, Ordering::Release);
                        timed_out = true;
                        break;
                    }
                    thread::yield_now();
                    idle_spins = 0;
                } else {
                    core::hint::spin_loop();
                }
            }
        }

        self.state.deactivate_token(active_token);
        let pending_at_cancel = if timed_out {
            slot.active_workers.load(Ordering::SeqCst)
        } else {
            0
        };
        slot.drain_active_workers(false);

        if timed_out && slot.completed_tasks.load(Ordering::Acquire) < num_tasks {
            self.state.timeout_count.fetch_add(1, Ordering::Relaxed);
            ParallelExecStatus::TimedOut {
                pending_workers: pending_at_cancel,
            }
        } else {
            ParallelExecStatus::Completed
        }
    }

    fn run_owned_flat_inline(
        job: &Arc<dyn PoolJob>,
        num_tasks: usize,
        deadline: DeadlineBudget,
    ) -> ParallelExecStatus {
        for idx in 0..num_tasks {
            if deadline.is_expired() {
                return ParallelExecStatus::TimedOut { pending_workers: 0 };
            }
            if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.run_task(idx);
            })) && !crate::safety::is_in_real_time_context()
            {
                crate::logging::error!("AudioThreadPool inline slot task {idx} panicked: {err:?}");
            }
        }
        ParallelExecStatus::Completed
    }

    fn run_owned_dag_inline(
        schedule: &DagSchedule,
        job: &Arc<dyn PoolJob>,
        deadline: DeadlineBudget,
    ) -> ParallelExecStatus {
        let num_tasks = schedule.len();
        let mut completed = 0usize;
        while completed < num_tasks {
            if deadline.is_expired() {
                return ParallelExecStatus::TimedOut { pending_workers: 0 };
            }
            let Some(task_idx) = schedule.pop_ready() else {
                break;
            };
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.run_task(task_idx);
            })) {
                Ok(()) => {
                    if let Err(overflow_task) = schedule.complete_task(task_idx) {
                        if !crate::safety::is_in_real_time_context() {
                            crate::logging::error!(
                                "DagSchedule inline ready queue overflow for task {overflow_task}"
                            );
                        }
                        break;
                    }
                    completed += 1;
                }
                Err(err) => {
                    if !crate::safety::is_in_real_time_context() {
                        crate::logging::error!(
                            "AudioThreadPool inline DAG task {task_idx} panicked: {err:?}"
                        );
                    }
                    break;
                }
            }
        }
        ParallelExecStatus::Completed
    }

    #[inline]
    fn run_single_parallel_task(task: &mut ParallelTask, frames: usize, context: &ProcessContext) {
        if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            AudioThreadState::execute_parallel_task(task, frames, context);
        })) && !crate::safety::is_in_real_time_context()
        {
            crate::logging::error!("Audio thread panicked during single task: {err:?}");
        }
    }

    #[inline]
    fn report_and_clear_poison(slot: &BatchSlot) {
        if slot.panic_poison.swap(false, Ordering::AcqRel)
            && !crate::safety::is_in_real_time_context()
        {
            crate::logging::error!(
                "AudioThreadPool worker panicked during block processing! Poison state recovered."
            );
        }
    }

    fn wait_for_prewarm(prewarmed_workers: &Arc<AtomicUsize>, num_threads: usize) {
        let mut spins: u32 = 0;
        while prewarmed_workers.load(Ordering::Acquire) < num_threads {
            spins = spins.saturating_add(1);
            if spins > MAX_SPIN_ITERATIONS {
                thread::yield_now();
                spins = 0;
            } else {
                core::hint::spin_loop();
            }
        }
    }
}

impl Drop for AudioThreadPool {
    fn drop(&mut self) {
        let retired = self.finish_pending();
        if retired > 0 && !crate::safety::is_in_real_time_context() {
            crate::logging::debug!(
                "AudioThreadPool::drop drained {retired} retired timed-out slot(s)"
            );
        }
        self.state.terminate.store(true, Ordering::Release);
        for worker in &self.worker_threads {
            worker.unpark();
        }

        for handle in self.workers.drain(..) {
            if let Err(err) = handle.join() {
                crate::logging::error!(
                    "AudioThreadPool: worker thread panicked during shutdown: {err:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::DagBuildError;

    #[test]
    fn test_audio_thread_pool_lifecycle() {
        let pool = AudioThreadPool::new(2);
        let context = ProcessContext::default();
        let mut tasks = [];
        pool.process(&mut tasks, 64, &context);
        assert_eq!(pool.finish_pending(), 0);
        drop(pool);
    }

    #[test]
    fn test_dag_schedule_validation_and_dedup() {
        assert_eq!(
            DagSchedule::from_edges(2, &[(0, 0)]).unwrap_err(),
            DagBuildError::SelfLoop { node: 0 }
        );
        assert_eq!(
            DagSchedule::from_edges(2, &[(0, 2)]).unwrap_err(),
            DagBuildError::NodeOutOfBounds {
                node: 2,
                num_tasks: 2
            }
        );
        assert_eq!(
            DagSchedule::from_edges(2, &[(0, 1), (1, 0)]).unwrap_err(),
            DagBuildError::CycleDetected
        );

        let dag = DagSchedule::from_edges(4, &[(0, 2), (0, 2), (1, 2), (2, 3)])
            .expect("valid diamond DAG should construct");
        assert_eq!(dag.len(), 4);
        assert_eq!(dag.roots(), &[0, 1]);
        assert_eq!(dag.nodes()[2].indegree, 2);
        assert_eq!(dag.dependents(0), &[2]);
        assert_eq!(dag.max_depth(), 3);
    }
}
