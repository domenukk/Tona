//! Deadline-bounded real-time `AudioThreadPool` and zero-allocation DAG dependency scheduler.
//!
//! Combines calling-thread participation and hybrid spin-then-park wakeup with:
//! - **Dependency-counter ready-queue DAG execution** ([`DagSchedule`]): downstream nodes become
//!   runnable the instant their last upstream dependency finishes (`remaining_deps.fetch_sub(1)`),
//!   eliminating global per-layer barriers across independent branches.
//! - **Fail-closed deadline enforcement** ([`ParallelExecStatus`]): unclaimed work is cancelled
//!   immediately on budget expiry, and pre-allocated detachable `Arc`-owned slots allow the audio
//!   thread to return [`ParallelExecStatus::TimedOut`] without blocking on wedged workers while
//!   `finish_pending` safely retires late workers before slot reuse.
//! - **Worker panic isolation**: every task runs under `catch_unwind` with an RAII active-worker
//!   guard so panicking tasks never poison the pool or deadlock synchronization counters.

use alloc::{vec, vec::Vec};
use core::{
    fmt,
    sync::atomic::{AtomicU32, Ordering},
};

use crossbeam_queue::ArrayQueue;

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
mod slot;
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
mod worker_pool;

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub use slot::PoolJob;
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub(crate) use slot::{CachedDagPlan, CachedGraphDag, DagIntraWire, DagUnitSpec, DagWireList};
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub use worker_pool::AudioThreadPool;

/// Maximum number of spin iterations before parking or yielding.
///
/// Tuned to cover typical inter-layer latency (~1-5 us on modern x86) without burning
/// excessive CPU on cache-line bouncing.
pub const MAX_SPIN_ITERATIONS: u32 = 1_000;

/// Spin iterations between wall-clock deadline polls (`Instant::now()`), keeping
/// polling overhead negligible while preserving sub-10 us deadline accuracy.
pub const DEADLINE_CHECK_STRIDE: u32 = 64;

/// Fraction of the audio block budget (`context.budget_micros`) allotted to parallel
/// graph execution before failing closed to silence (`85%`).
pub const DEFAULT_PARALLEL_DEADLINE_RATIO: f64 = 0.85;

/// Minimum parallel deadline budget in microseconds when a non-zero block budget is active.
pub const MIN_PARALLEL_DEADLINE_MICROS: u64 = 1;

/// Outcome of a deadline-bounded parallel batch or DAG dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelExecStatus {
    /// All scheduled tasks completed within the deadline budget.
    Completed,
    /// Execution exceeded the deadline budget; unclaimed work was cancelled
    /// and `pending_workers` workers were still running in-flight tasks at cancellation.
    TimedOut {
        /// Number of worker threads still executing an in-flight task when the deadline tripped.
        pending_workers: usize,
    },
}

impl ParallelExecStatus {
    /// Returns `true` when all scheduled tasks completed within the deadline.
    #[inline]
    #[must_use]
    pub const fn is_completed(self) -> bool {
        matches!(self, Self::Completed)
    }

    /// Returns `true` when execution tripped the deadline budget.
    #[inline]
    #[must_use]
    pub const fn is_timed_out(self) -> bool {
        matches!(self, Self::TimedOut { .. })
    }
}

/// Computes the parallel execution deadline in microseconds from the active block budget.
///
/// Returns `None` when real-time safety checks are disabled or `budget_micros == 0`.
#[inline]
#[must_use]
pub fn compute_parallel_deadline_micros(
    realtime_safety_checks: bool,
    budget_micros: u64,
) -> Option<u64> {
    if !realtime_safety_checks || budget_micros == 0 {
        return None;
    }
    let scaled = ((budget_micros as f64) * DEFAULT_PARALLEL_DEADLINE_RATIO) as u64;
    Some(scaled.max(MIN_PARALLEL_DEADLINE_MICROS))
}

/// Validation errors returned when constructing a [`DagSchedule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DagBuildError {
    /// An edge references a task index outside `0..num_tasks`.
    NodeOutOfBounds {
        /// Out-of-bounds task index.
        node: usize,
        /// Total task count.
        num_tasks: usize,
    },
    /// A task depends directly on itself (`u -> u`).
    SelfLoop {
        /// Task index containing the self-edge.
        node: usize,
    },
    /// The dependency graph contains a cycle so not all tasks can become runnable.
    CycleDetected,
}

impl fmt::Display for DagBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NodeOutOfBounds { node, num_tasks } => {
                write!(
                    f,
                    "DAG node index {node} out of bounds for {num_tasks} tasks"
                )
            }
            Self::SelfLoop { node } => {
                write!(f, "DAG self-loop detected on task {node}")
            }
            Self::CycleDetected => f.write_str("DAG cycle detected during validation"),
        }
    }
}

/// Static CSR topology descriptor for a single task inside a [`DagSchedule`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagTaskNode {
    /// Dense task index (`0..num_tasks`).
    pub task_id: usize,
    /// Number of upstream dependencies that must complete before this task becomes ready.
    pub indegree: u32,
    /// Starting offset into `dependents_flat` for this node's outgoing edges.
    pub dependents_start: usize,
    /// Number of outgoing dependent edges for this task.
    pub dependents_len: usize,
}

/// Cache-friendly, zero-RT-allocation DAG dependency scheduler.
///
/// Stores the static dependency graph in Compressed Sparse Row (CSR) format alongside
/// pre-allocated atomic dependency counters (`remaining_deps`) and a lock-free bounded
/// ready queue (`ArrayQueue<usize>`). Executing a cycle resets counters in O(V) with
/// zero heap allocations and unlocks downstream dependents immediately when
/// `remaining_deps[dep].fetch_sub(1, Ordering::AcqRel) == 1`.
pub struct DagSchedule {
    nodes: Vec<DagTaskNode>,
    dependents_flat: Vec<usize>,
    roots: Vec<usize>,
    remaining_deps: Vec<AtomicU32>,
    ready_queue: ArrayQueue<usize>,
    max_depth: usize,
}

impl fmt::Debug for DagSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DagSchedule")
            .field("num_tasks", &self.nodes.len())
            .field("num_edges", &self.dependents_flat.len())
            .field("roots", &self.roots.len())
            .field("max_depth", &self.max_depth)
            .finish_non_exhaustive()
    }
}

impl DagSchedule {
    /// Builds a validated [`DagSchedule`] from `num_tasks` and directed dependency
    /// edges `(upstream_task, downstream_task)`.
    ///
    /// Duplicate edges are deduplicated automatically so each upstream completion
    /// decrements a downstream node's dependency counter at most once.
    ///
    /// # Errors
    ///
    /// Returns [`DagBuildError`] if any edge references a task `>= num_tasks`,
    /// forms a self-loop, or creates a directed cycle.
    pub fn from_edges(num_tasks: usize, edges: &[(usize, usize)]) -> Result<Self, DagBuildError> {
        let mut dedup_edges: Vec<(usize, usize)> = Vec::with_capacity(edges.len());
        for &(upstream, downstream) in edges {
            if upstream >= num_tasks {
                return Err(DagBuildError::NodeOutOfBounds {
                    node: upstream,
                    num_tasks,
                });
            }
            if downstream >= num_tasks {
                return Err(DagBuildError::NodeOutOfBounds {
                    node: downstream,
                    num_tasks,
                });
            }
            if upstream == downstream {
                return Err(DagBuildError::SelfLoop { node: upstream });
            }
            dedup_edges.push((upstream, downstream));
        }
        dedup_edges.sort_unstable();
        dedup_edges.dedup();

        let mut indegrees = vec![0u32; num_tasks];
        let mut out_counts = vec![0usize; num_tasks];
        for &(upstream, downstream) in &dedup_edges {
            indegrees[downstream] = indegrees[downstream].saturating_add(1);
            out_counts[upstream] += 1;
        }

        let mut nodes = Vec::with_capacity(num_tasks);
        let mut offset = 0usize;
        for task_id in 0..num_tasks {
            let dependents_len = out_counts[task_id];
            nodes.push(DagTaskNode {
                task_id,
                indegree: indegrees[task_id],
                dependents_start: offset,
                dependents_len,
            });
            offset += dependents_len;
        }

        let mut dependents_flat = Vec::with_capacity(dedup_edges.len());
        for &(_upstream, downstream) in &dedup_edges {
            dependents_flat.push(downstream);
        }

        let mut roots = Vec::new();
        for (task_id, &deg) in indegrees.iter().enumerate() {
            if deg == 0 {
                roots.push(task_id);
            }
        }

        let mut kahn_indegrees = indegrees;
        let mut depth = vec![0usize; num_tasks];
        let mut queue = roots.clone();
        let mut head = 0usize;
        let mut max_depth = 0usize;
        while head < queue.len() {
            let u = queue[head];
            head += 1;
            let u_depth = depth[u];
            max_depth = max_depth.max(u_depth + 1);
            let node = &nodes[u];
            let end = node.dependents_start + node.dependents_len;
            for &v in &dependents_flat[node.dependents_start..end] {
                let candidate_depth = u_depth + 1;
                if candidate_depth > depth[v] {
                    depth[v] = candidate_depth;
                }
                kahn_indegrees[v] = kahn_indegrees[v].saturating_sub(1);
                if kahn_indegrees[v] == 0 {
                    queue.push(v);
                }
            }
        }
        if head != num_tasks {
            return Err(DagBuildError::CycleDetected);
        }

        let remaining_deps: Vec<AtomicU32> = nodes
            .iter()
            .map(|node| AtomicU32::new(node.indegree))
            .collect();
        let ready_queue = ArrayQueue::new(num_tasks.max(1));

        Ok(Self {
            nodes,
            dependents_flat,
            roots,
            remaining_deps,
            ready_queue,
            max_depth,
        })
    }

    /// Returns the total number of tasks in this DAG.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns `true` when this DAG contains zero tasks.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns the static node descriptors indexed by task ID.
    #[inline]
    #[must_use]
    pub fn nodes(&self) -> &[DagTaskNode] {
        &self.nodes
    }

    /// Returns the root task IDs (tasks with `indegree == 0`) in deterministic order.
    #[inline]
    #[must_use]
    pub fn roots(&self) -> &[usize] {
        &self.roots
    }

    /// Returns the direct downstream dependents of `task_id`.
    #[inline]
    #[must_use]
    pub fn dependents(&self, task_id: usize) -> &[usize] {
        match self.nodes.get(task_id) {
            Some(node) => {
                let start = node.dependents_start;
                let end = start + node.dependents_len;
                &self.dependents_flat[start..end]
            }
            None => &[],
        }
    }

    /// Returns the maximum dependency chain length along the critical path.
    #[inline]
    #[must_use]
    pub const fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Resets all dependency counters and seeds the ready queue with root tasks.
    ///
    /// Performs O(V) writes with zero heap allocations. Must be called while no workers
    /// are executing this schedule, prior to the release fence publishing a new batch.
    pub fn reset_and_seed(&self) {
        while self.ready_queue.pop().is_some() {}
        for (node, counter) in self.nodes.iter().zip(self.remaining_deps.iter()) {
            counter.store(node.indegree, Ordering::Relaxed);
        }
        for &root in &self.roots {
            if let Err(dropped) = self.ready_queue.push(root) {
                #[cfg(feature = "std")]
                let in_rt = crate::safety::is_in_real_time_context();
                #[cfg(not(feature = "std"))]
                let in_rt = false;
                if !in_rt {
                    crate::logging::error!(
                        "DagSchedule::reset_and_seed ready queue overflow for root task {dropped}"
                    );
                }
            }
        }
    }

    /// Pops the next ready task index from the lock-free ready queue, if any.
    #[inline]
    #[must_use]
    pub fn pop_ready(&self) -> Option<usize> {
        self.ready_queue.pop()
    }

    /// Marks `task_id` complete, decrementing each dependent's atomic counter and
    /// enqueueing every dependent whose counter transitions from `1` to `0`.
    ///
    /// # Errors
    ///
    /// Returns `Err(task_id)` on unexpected ready-queue capacity overflow.
    #[inline]
    pub fn complete_task(&self, task_id: usize) -> Result<usize, usize> {
        let mut unlocked = 0usize;
        for &dep in self.dependents(task_id) {
            if self.remaining_deps[dep].fetch_sub(1, Ordering::AcqRel) == 1 {
                self.ready_queue.push(dep)?;
                unlocked += 1;
            }
        }
        Ok(unlocked)
    }
}
