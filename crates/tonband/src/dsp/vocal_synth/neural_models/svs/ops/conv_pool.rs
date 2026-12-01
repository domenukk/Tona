//! Persistent bounded thread pool and unwind-safe slice dispatch for SVS 1D convolutions.

use alloc::{format, sync::Arc, vec::Vec};
use std::{
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};

use super::conv_kernels::{
    Conv1dKernel, ConvEpilogue, ConvSliceArgs, ParallelDispatchArgs, SvsConvOp, compute_op_slice,
};

/// Minimum multiply-add work (`12M`) before waking persistent background conv workers.
pub(super) const PARALLEL_CONV_FLOP_THRESHOLD: usize = 12_000_000;
/// Minimum output frames required for parallel dispatch.
pub(super) const PARALLEL_MIN_TIME_FRAMES: usize = 16;
/// Frame alignment (`8` frames = one `AVX-512` `8×32` dual-quad tile) per worker chunk.
const CHUNK_FRAME_ALIGN: usize = 8;
/// Global host-friendly SVS thread ceiling shared between subphrase and convolution workers (`8`).
const MAX_GLOBAL_SVS_THREADS: usize = 8;
const MAX_SVS_BG_WORKERS: usize = MAX_GLOBAL_SVS_THREADS - 1;
/// Active subphrase worker threshold (`4`) at or above which convolutions run inline with zero
/// futex wakeups and zero 8-thread-vs-1-thread straggler contention across parallel subphrases.
const INLINE_CONV_SUBPHRASE_THRESHOLD: usize = 4;

static ACTIVE_SVS_SUBPHRASE_WORKERS: AtomicUsize = AtomicUsize::new(0);
static SPAWNED_SVS_WORKERS: AtomicUsize = AtomicUsize::new(0);
static DRAINED_WORKER_ERRORS: AtomicUsize = AtomicUsize::new(0);
static SVS_CONV_POOL: OnceLock<Mutex<SvsConvWorkerPool>> = OnceLock::new();

/// Returns the host-friendly total SVS thread budget (`available_parallelism().clamp(1, 8)`).
#[must_use]
fn global_svs_thread_budget() -> usize {
    match thread::available_parallelism() {
        Ok(count) => count.get().clamp(1, MAX_GLOBAL_SVS_THREADS),
        Err(err) => {
            crate::logging::debug!("SVS available_parallelism query failed: {err}");
            1
        }
    }
}

/// Returns the number of currently executing SVS subphrase workers across the process.
#[inline]
#[must_use]
pub(super) fn active_subphrase_workers() -> usize {
    ACTIVE_SVS_SUBPHRASE_WORKERS.load(Ordering::Acquire)
}

/// Unwind-safe RAII lease tracking active SVS subphrase workers against `MAX_GLOBAL_SVS_THREADS`.
pub(in super::super) struct SubphraseWorkerLease {
    claimed: usize,
}

impl SubphraseWorkerLease {
    /// Claims `(budget - active).clamp(1, desired_jobs.min(8))` subphrase worker slots atomically.
    #[must_use]
    pub(in super::super) fn acquire(desired_jobs: usize) -> Self {
        if desired_jobs == 0 {
            return Self { claimed: 0 };
        }
        let budget = global_svs_thread_budget();
        let max_wanted = desired_jobs.min(MAX_GLOBAL_SVS_THREADS);
        let mut cur = ACTIVE_SVS_SUBPHRASE_WORKERS.load(Ordering::Relaxed);
        loop {
            let claim = budget.saturating_sub(cur).clamp(1, max_wanted);
            match ACTIVE_SVS_SUBPHRASE_WORKERS.compare_exchange_weak(
                cur,
                cur.saturating_add(claim),
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Self { claimed: claim },
                Err(actual) => cur = actual,
            }
        }
    }

    /// Number of subphrase worker threads (including caller) leased by this guard.
    #[inline]
    #[must_use]
    pub(in super::super) const fn worker_count(&self) -> usize {
        self.claimed
    }
}

impl Drop for SubphraseWorkerLease {
    fn drop(&mut self) {
        if self.claimed > 0 {
            ACTIVE_SVS_SUBPHRASE_WORKERS.fetch_sub(self.claimed, Ordering::Release);
        }
    }
}

/// Computes worker `slot_idx`'s remainder-balanced `8`-frame-aligned output slice length.
#[inline]
#[must_use]
const fn balanced_chunk_frames(
    t_out: usize,
    total_slots: usize,
    slot_idx: usize,
    to_start: usize,
) -> usize {
    if to_start >= t_out || total_slots == 0 {
        return 0;
    }
    let total_blocks = t_out.div_ceil(CHUNK_FRAME_ALIGN);
    let base = total_blocks / total_slots;
    let rem = total_blocks % total_slots;
    let blocks = if slot_idx < rem { base + 1 } else { base };
    let nominal = blocks * CHUNK_FRAME_ALIGN;
    let remaining = t_out - to_start;
    if nominal < remaining {
        nominal
    } else {
        remaining
    }
}

/// Returns the cumulative count of persistent OS worker threads spawned by the SVS convolution pool.
#[must_use]
pub fn svs_worker_spawn_count() -> usize {
    SPAWNED_SVS_WORKERS.load(Ordering::Relaxed)
}

#[derive(Clone, Copy)]
struct SendConstSlice {
    ptr: *const f32,
    len: usize,
}

// SAFETY: `try_dispatch_parallel` borrows `x: &[f32]` immutably for the entire call and blocks in
// `WorkerDrainGuard::drop` until every dispatched worker completes before returning or unwinding.
unsafe impl Send for SendConstSlice {}

impl SendConstSlice {
    #[inline]
    const fn from_slice(s: &[f32]) -> Self {
        Self {
            ptr: s.as_ptr(),
            len: s.len(),
        }
    }

    /// # Safety
    /// Caller must ensure the backing slice stays live and immutable until `done_tx.send`.
    #[inline]
    const unsafe fn as_slice(&self) -> &[f32] {
        // SAFETY: Worker executes strictly before signaling `done_tx`, while caller blocks.
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }
}

struct SendMutSlice {
    ptr: *mut f32,
    len: usize,
}

// SAFETY: `try_dispatch_parallel` partitions `out` into strictly disjoint sub-slices via
// `split_at_mut`, giving each worker unique ownership until `WorkerDrainGuard::drop` drains it.
unsafe impl Send for SendMutSlice {}

impl SendMutSlice {
    #[inline]
    const fn from_slice(s: &mut [f32]) -> Self {
        Self {
            ptr: s.as_mut_ptr(),
            len: s.len(),
        }
    }

    /// # Safety
    /// Caller must ensure the disjoint backing sub-slice stays live and unique until `done_tx.send`.
    #[inline]
    const unsafe fn as_mut_slice(&mut self) -> &mut [f32] {
        // SAFETY: Disjoint sub-slice remains live and uniquely owned until `done_tx.send`.
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

struct ConvWorkerJob {
    chunk_idx: usize,
    op: SvsConvOp,
    epilogue: ConvEpilogue,
    kernel: Arc<Conv1dKernel>,
    x: SendConstSlice,
    out: SendMutSlice,
    c_in: usize,
    c_out: usize,
    k_size: usize,
    t_in: usize,
    stride: usize,
    padding: usize,
    to_start: usize,
}

struct SvsWorkerChannel {
    job_tx: SyncSender<ConvWorkerJob>,
    done_rx: Receiver<Result<(), &'static str>>,
}

struct SvsConvWorkerPool {
    workers: Vec<SvsWorkerChannel>,
}

impl SvsConvWorkerPool {
    fn new() -> Self {
        let total_threads = global_svs_thread_budget();
        let bg_workers = total_threads.saturating_sub(1);
        let mut workers = Vec::with_capacity(bg_workers);
        for w_idx in 0..bg_workers {
            let (jtx, jrx) = mpsc::sync_channel::<ConvWorkerJob>(1);
            let (dtx, drx) = mpsc::sync_channel::<Result<(), &'static str>>(1);
            let builder = thread::Builder::new().name(format!("svs-conv-{w_idx}"));
            match builder.spawn(move || {
                while let Ok(mut job) = jrx.recv() {
                    let chunk_idx = job.chunk_idx;
                    let outcome =
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            compute_worker_chunk(&mut job);
                        })) {
                            Ok(()) => Ok(()),
                            Err(_panic_payload) => {
                                crate::logging::warn!(
                                    "SVS conv worker {w_idx} caught panic on chunk {chunk_idx}"
                                );
                                Err("SVS conv worker panic")
                            }
                        };
                    if let Err(err) = dtx.send(outcome) {
                        crate::logging::debug!("SVS conv worker send closed: {err}");
                        break;
                    }
                }
            }) {
                Ok(_handle) => {
                    SPAWNED_SVS_WORKERS.fetch_add(1, Ordering::Relaxed);
                    workers.push(SvsWorkerChannel {
                        job_tx: jtx,
                        done_rx: drx,
                    });
                }
                Err(err) => {
                    crate::logging::warn!("Failed spawning SVS conv worker {w_idx}: {err}");
                }
            }
        }
        Self { workers }
    }
}

struct WorkerDrainGuard<'a> {
    workers: &'a [SvsWorkerChannel],
    dispatched_mask: [bool; MAX_SVS_BG_WORKERS],
}

impl Drop for WorkerDrainGuard<'_> {
    fn drop(&mut self) {
        // Strictly infallible (no logging, formatting, or allocation) so every dispatched worker
        // is drained unconditionally even if dropped during stack unwinding.
        for (w_idx, active) in self.dispatched_mask.iter_mut().enumerate() {
            if *active {
                *active = false;
                if let Some(worker) = self.workers.get(w_idx)
                    && worker.done_rx.recv() != Ok(Ok(()))
                {
                    DRAINED_WORKER_ERRORS.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }
}

fn compute_worker_chunk(job: &mut ConvWorkerJob) {
    // SAFETY: `try_dispatch_parallel` keeps `x` and disjoint `out` slices alive until `done_tx.send`.
    let (x_slice, out_slice) = unsafe { (job.x.as_slice(), job.out.as_mut_slice()) };
    compute_op_slice(
        &ConvSliceArgs {
            op: job.op,
            epilogue: job.epilogue,
            x: x_slice,
            kernel: &job.kernel,
            c_in: job.c_in,
            c_out: job.c_out,
            k_size: job.k_size,
            t_in: job.t_in,
            stride: job.stride,
            padding: job.padding,
            to_start: job.to_start,
        },
        out_slice,
    );
}

/// Attempts parallel execution of `args` across `SVS_CONV_POOL`, returning `true` if completed.
pub(super) fn try_dispatch_parallel(
    args: &ParallelDispatchArgs<'_>,
    out_slice: &mut [f32],
) -> bool {
    if active_subphrase_workers() >= INLINE_CONV_SUBPHRASE_THRESHOLD {
        return false;
    }
    let t_work = match args.op {
        SvsConvOp::Conv1d { .. } => args.t_out,
        SvsConvOp::ConvTranspose1d => args.t_in,
    };
    let flops = t_work
        .saturating_mul(args.c_in)
        .saturating_mul(args.c_out)
        .saturating_mul(args.k_size);
    if flops < PARALLEL_CONV_FLOP_THRESHOLD || args.t_out < PARALLEL_MIN_TIME_FRAMES {
        return false;
    }

    let pool_mtx = SVS_CONV_POOL.get_or_init(|| Mutex::new(SvsConvWorkerPool::new()));
    let pool = match pool_mtx.try_lock() {
        Ok(guard) if !guard.workers.is_empty() => guard,
        Ok(_) | Err(std::sync::TryLockError::WouldBlock) => return false,
        Err(std::sync::TryLockError::Poisoned(poison_err)) => {
            crate::logging::warn!(
                "SVS conv worker pool lock poisoned ({poison_err}); falling back to inline conv"
            );
            return false;
        }
    };

    let total_slots = pool.workers.len() + 1;
    let c0_frames = balanced_chunk_frames(args.t_out, total_slots, 0, 0);
    let x_view = SendConstSlice::from_slice(args.x);
    let mut pending_chunks: [Option<(usize, usize)>; MAX_GLOBAL_SVS_THREADS] =
        [None; MAX_GLOBAL_SVS_THREADS];

    {
        let (c0_slice, mut rest_out) = out_slice.split_at_mut(c0_frames * args.c_out);
        let mut to_cursor = c0_frames;
        let mut drain_guard = WorkerDrainGuard {
            workers: &pool.workers,
            dispatched_mask: [false; MAX_SVS_BG_WORKERS],
        };
        for (w_idx, worker) in pool.workers.iter().enumerate() {
            let c_idx = w_idx + 1;
            let to_start = to_cursor;
            let chunk_frames = balanced_chunk_frames(args.t_out, total_slots, c_idx, to_start);
            if chunk_frames == 0 {
                break;
            }
            to_cursor += chunk_frames;
            let (w_slice, next_rest) = rest_out.split_at_mut(chunk_frames * args.c_out);
            rest_out = next_rest;
            let job = ConvWorkerJob {
                chunk_idx: c_idx,
                op: args.op,
                epilogue: args.epilogue,
                kernel: Arc::clone(args.kernel),
                x: x_view,
                out: SendMutSlice::from_slice(w_slice),
                c_in: args.c_in,
                c_out: args.c_out,
                k_size: args.k_size,
                t_in: args.t_in,
                stride: args.stride,
                padding: args.padding,
                to_start,
            };
            match worker.job_tx.send(job) {
                Ok(()) => {
                    pending_chunks[c_idx] = Some((to_start, chunk_frames));
                    drain_guard.dispatched_mask[w_idx] = true;
                }
                Err(send_err) => {
                    crate::logging::warn!(
                        "SVS conv worker channel closed ({send_err}); computing slice inline"
                    );
                    compute_op_slice(&args.slice_args(to_start), w_slice);
                }
            }
        }
        debug_assert_eq!(rest_out.len(), 0);
        compute_op_slice(&args.slice_args(0), c0_slice);
        for (w_idx, worker) in pool.workers.iter().enumerate() {
            if !drain_guard.dispatched_mask[w_idx] {
                continue;
            }
            drain_guard.dispatched_mask[w_idx] = false;
            let c_idx = w_idx + 1;
            match worker.done_rx.recv() {
                Ok(Ok(())) => {
                    if c_idx < pending_chunks.len() {
                        pending_chunks[c_idx] = None;
                    }
                }
                Ok(Err(worker_err)) => {
                    crate::logging::warn!(
                        "SVS conv worker failed chunk {c_idx} ({worker_err}); recovering"
                    );
                }
                Err(err) => {
                    crate::logging::warn!(
                        "SVS conv worker {w_idx} disconnected ({err}); recovering chunk {c_idx}"
                    );
                }
            }
        }
        drop(drain_guard);
    }
    drop(pool);

    for (to_start, chunk_frames) in pending_chunks.into_iter().flatten() {
        if args.epilogue.accumulate {
            crate::logging::warn!(
                "Skipping inline retry on accumulate conv chunk at frame {to_start} ({chunk_frames}f)"
            );
            continue;
        }
        compute_op_slice(
            &args.slice_args(to_start),
            &mut out_slice[to_start * args.c_out..(to_start + chunk_frames) * args.c_out],
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{
        CHUNK_FRAME_ALIGN, MAX_GLOBAL_SVS_THREADS, SubphraseWorkerLease, active_subphrase_workers,
        balanced_chunk_frames,
    };

    #[test]
    fn balanced_eight_frame_chunks_cover_exact_frames_and_lease_releases_cleanly() {
        for total_slots in 1..=MAX_GLOBAL_SVS_THREADS {
            for t_out in [16usize, 17, 24, 63, 64, 65, 100, 365, 1_305, 2_048] {
                let mut cursor = 0usize;
                let max_expected =
                    t_out.div_ceil(CHUNK_FRAME_ALIGN).div_ceil(total_slots) * CHUNK_FRAME_ALIGN;
                for slot in 0..total_slots {
                    let cf = balanced_chunk_frames(t_out, total_slots, slot, cursor);
                    assert!(cf <= max_expected);
                    if cursor + cf < t_out {
                        assert_eq!(cf % CHUNK_FRAME_ALIGN, 0);
                    }
                    cursor += cf;
                }
                assert_eq!(cursor, t_out);
            }
        }
        let baseline = active_subphrase_workers();
        {
            let lease = SubphraseWorkerLease::acquire(6);
            assert!((1..=6).contains(&lease.worker_count()));
            assert!(active_subphrase_workers() >= baseline + lease.worker_count());
        }
        assert_eq!(active_subphrase_workers(), baseline);
    }
}
