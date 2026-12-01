//! Shared multi-stream disk-I/O worker pool with lock-free wakeups and deterministic shutdown.

use alloc::{boxed::Box, format, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::{
    sync::{Mutex, OnceLock},
    thread::{self, JoinHandle, Thread},
    time::Duration,
};

use rtrb::{Producer, PushError};

use super::StreamOpenError;
use crate::spooling::{
    QueuedStreamFrame, SeekableStreamConsumer, StreamMetadata, StreamSeekControl, StreamWaker,
};

/// Default number of OS disk-I/O worker threads multiplexing all active audio streams.
pub const DEFAULT_DISK_IO_THREADS: usize = 2;

/// Number of audio frames decoded/read per round-robin chunk on a disk worker thread.
pub const DECODE_CHUNK_FRAMES: usize = 4096;

/// Default SPSC ring buffer capacity in frames (~0.68 s at 48 kHz) per opened stream.
pub const DEFAULT_STREAM_RING_FRAMES: usize = 32_768;

const WORKER_IDLE_PARK_TIMEOUT_MS: u64 = 10;
const WORKER_THREAD_NAME_PREFIX: &str = "tona-disk-io-";

/// Outcome returned by [`SeekableAudioSource::read_frames`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceReadStatus {
    /// Additional frames may remain in the source.
    FramesRead,
    /// The source reached end-of-file for the active seek position.
    Eof,
}

/// Background-thread seekable audio source interface implemented by WAV, Symphonia, and slice sources.
pub(crate) trait SeekableAudioSource: Send + core::fmt::Debug {
    fn metadata(&self) -> StreamMetadata;
    fn seek_to_frame(&mut self, target_frame: u64) -> Result<(), StreamOpenError>;
    fn read_frames(
        &mut self,
        max_frames: usize,
        generation: u32,
        out: &mut Vec<QueuedStreamFrame>,
    ) -> Result<SourceReadStatus, StreamOpenError>;
}

/// Wait-free worker thread wake handle shared by all streams assigned to one worker.
#[derive(Debug)]
struct WorkerWakeSignal {
    wake_pending: AtomicBool,
    worker_thread: OnceLock<Thread>,
}

impl WorkerWakeSignal {
    #[must_use]
    const fn new() -> Self {
        Self {
            wake_pending: AtomicBool::new(false),
            worker_thread: OnceLock::new(),
        }
    }

    fn bind_thread(&self, thread: Thread) {
        if let Err(_already_set) = self.worker_thread.set(thread) {
            crate::logging::warn!("WorkerWakeSignal thread handle was already bound");
        }
    }

    fn force_unpark(&self) {
        self.wake_pending.store(true, Ordering::Release);
        if let Some(thread) = self.worker_thread.get() {
            thread.unpark();
        }
    }
}

impl StreamWaker for WorkerWakeSignal {
    #[inline]
    fn wake(&self) {
        if !self.wake_pending.swap(true, Ordering::AcqRel)
            && let Some(thread) = self.worker_thread.get()
        {
            thread.unpark();
        }
    }
}

#[derive(Debug)]
struct ManagedStream {
    source: Box<dyn SeekableAudioSource>,
    producer: Producer<QueuedStreamFrame>,
    control: Arc<StreamSeekControl>,
    generation: u32,
    at_eof: bool,
    pending: Vec<QueuedStreamFrame>,
    pending_offset: usize,
}

impl ManagedStream {
    #[must_use]
    fn needs_work(&self) -> bool {
        if self.control.is_closed() {
            return true;
        }
        if self.control.generation() != self.generation {
            return true;
        }
        !self.at_eof && self.producer.slots() > 0
    }

    fn push_pending(&mut self) -> usize {
        const SEEK_ABORT_CHECK_STRIDE: usize = 64;

        let mut pushed = 0usize;
        let max_push = self.producer.slots().min(DECODE_CHUNK_FRAMES);
        while pushed < max_push && self.pending_offset < self.pending.len() {
            if pushed.is_multiple_of(SEEK_ABORT_CHECK_STRIDE)
                && self.control.generation() != self.generation
            {
                self.pending.clear();
                self.pending_offset = 0;
                return pushed;
            }
            let frame = self.pending[self.pending_offset];
            match self.producer.push(frame) {
                Ok(()) => {
                    self.pending_offset += 1;
                    pushed += 1;
                }
                Err(PushError::Full(_frame)) => break,
            }
        }
        if self.pending_offset >= self.pending.len() {
            self.pending.clear();
            self.pending_offset = 0;
        }
        pushed
    }

    fn service_once(&mut self) -> bool {
        let mut did_work = false;

        let (req_gen, req_target) = self.control.load_seek_state();
        if req_gen != self.generation {
            self.generation = req_gen;
            self.pending.clear();
            self.pending_offset = 0;
            self.at_eof = false;
            self.control.set_eof(false);

            if let Err(err) = self.source.seek_to_frame(req_target) {
                crate::logging::warn!(
                    "SharedDiskStreamPool seek failed at frame {req_target}: {err}"
                );
                self.at_eof = true;
                self.control.set_eof(true);
            }
            self.control.set_producer_generation(req_gen);
            did_work = true;
        }

        if self.at_eof {
            return did_work;
        }

        let free_slots = self.producer.slots();
        if free_slots == 0 {
            return did_work;
        }

        if self.pending_offset < self.pending.len() {
            return self.push_pending() > 0 || did_work;
        }

        let want_frames = free_slots.min(DECODE_CHUNK_FRAMES);
        self.pending.clear();
        self.pending_offset = 0;

        match self
            .source
            .read_frames(want_frames, self.generation, &mut self.pending)
        {
            Ok(SourceReadStatus::FramesRead) => {
                let pushed = self.push_pending();
                did_work || pushed > 0 || !self.pending.is_empty()
            }
            Ok(SourceReadStatus::Eof) => {
                let pushed = self.push_pending();
                if self.pending.is_empty() {
                    self.at_eof = true;
                    self.control.set_eof(true);
                }
                did_work || pushed > 0
            }
            Err(err) => {
                crate::logging::warn!("SharedDiskStreamPool read failed: {err}");
                self.at_eof = true;
                self.control.set_eof(true);
                did_work
            }
        }
    }
}

#[derive(Debug)]
struct WorkerInbox {
    has_incoming: AtomicBool,
    incoming: Mutex<Vec<ManagedStream>>,
    waker: Arc<WorkerWakeSignal>,
    active_count: Arc<AtomicUsize>,
}

#[derive(Debug)]
struct WorkerSlot {
    inbox: Arc<WorkerInbox>,
    handle: Option<JoinHandle<()>>,
}

/// Shared multi-stream background disk-I/O worker pool (`DEFAULT_DISK_IO_THREADS = 2`).
///
/// Multiplexes any number of active WAV, Symphonia, and slice streams across a fixed set
/// of OS worker threads in fair round-robin `4096`-frame chunks. Consumers trigger wakeups
/// via lock-free `AtomicBool` + `Thread::unpark()`, closed streams are reaped automatically,
/// and dropping the pool deterministically joins all worker threads.
#[derive(Debug)]
pub struct SharedDiskStreamPool {
    workers: Vec<WorkerSlot>,
    shutdown: Arc<AtomicBool>,
    next_worker: AtomicUsize,
    active_count: Arc<AtomicUsize>,
}

impl SharedDiskStreamPool {
    /// Creates a new shared disk-I/O pool with `num_threads.max(1)` OS worker threads.
    ///
    /// # Errors
    /// Returns [`StreamOpenError::PoolInitFailed`] if spawning any worker thread fails.
    pub fn new(num_threads: usize) -> Result<Self, StreamOpenError> {
        let count = num_threads.max(1);
        let shutdown = Arc::new(AtomicBool::new(false));
        let active_count = Arc::new(AtomicUsize::new(0));
        let mut workers = Vec::with_capacity(count);

        for idx in 0..count {
            let waker = Arc::new(WorkerWakeSignal::new());
            let inbox = Arc::new(WorkerInbox {
                has_incoming: AtomicBool::new(false),
                incoming: Mutex::new(Vec::new()),
                waker: Arc::clone(&waker),
                active_count: Arc::clone(&active_count),
            });

            let worker_inbox = Arc::clone(&inbox);
            let worker_shutdown = Arc::clone(&shutdown);
            let handle = thread::Builder::new()
                .name(format!("{WORKER_THREAD_NAME_PREFIX}{idx}"))
                .spawn(move || worker_loop(&worker_inbox, &worker_shutdown))
                .map_err(|err| {
                    StreamOpenError::PoolInitFailed(format!(
                        "failed to spawn disk worker {idx}: {err}"
                    ))
                })?;

            waker.bind_thread(handle.thread().clone());
            workers.push(WorkerSlot {
                inbox,
                handle: Some(handle),
            });
        }

        Ok(Self {
            workers,
            shutdown,
            next_worker: AtomicUsize::new(0),
            active_count,
        })
    }

    /// Returns the number of background OS worker threads managed by this pool.
    #[must_use]
    pub const fn worker_count(&self) -> usize {
        self.workers.len()
    }

    /// Returns the approximate number of currently live streams registered on this pool.
    #[must_use]
    pub fn active_stream_count(&self) -> usize {
        self.active_count.load(Ordering::Acquire)
    }

    pub(crate) fn spawn_stream(
        &self,
        source: Box<dyn SeekableAudioSource>,
        ring_frames: usize,
    ) -> SeekableStreamConsumer {
        let worker_idx = self.next_worker.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        let inbox = &self.workers[worker_idx].inbox;
        let waker_concrete = Arc::clone(&inbox.waker);
        let waker: Arc<dyn StreamWaker> = waker_concrete;
        let metadata = source.metadata();
        let (producer, control, consumer) =
            SeekableStreamConsumer::pair(ring_frames.max(1), metadata, Some(waker));

        let managed = ManagedStream {
            source,
            producer,
            control,
            generation: 0,
            at_eof: false,
            pending: Vec::new(),
            pending_offset: 0,
        };

        self.active_count.fetch_add(1, Ordering::AcqRel);
        match inbox.incoming.lock() {
            Ok(mut queue) => {
                queue.push(managed);
            }
            Err(poisoned) => {
                crate::logging::warn!("SharedDiskStreamPool inbox mutex poisoned; recovering");
                poisoned.into_inner().push(managed);
            }
        }
        inbox.has_incoming.store(true, Ordering::Release);
        inbox.waker.force_unpark();

        consumer
    }
}

impl Drop for SharedDiskStreamPool {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        for worker in &self.workers {
            worker.inbox.waker.force_unpark();
        }
        for worker in &mut self.workers {
            if let Some(handle) = worker.handle.take()
                && let Err(panic_payload) = handle.join()
            {
                crate::logging::error!(
                    "SharedDiskStreamPool worker thread panicked during shutdown: {panic_payload:?}"
                );
            }
        }
    }
}

fn worker_loop(inbox: &WorkerInbox, shutdown: &AtomicBool) {
    let mut active: Vec<ManagedStream> = Vec::new();
    let park_timeout = Duration::from_millis(WORKER_IDLE_PARK_TIMEOUT_MS);

    loop {
        if shutdown.load(Ordering::Acquire) {
            break;
        }

        if inbox.has_incoming.swap(false, Ordering::AcqRel) {
            match inbox.incoming.lock() {
                Ok(mut incoming) => active.append(&mut incoming),
                Err(poisoned) => {
                    crate::logging::warn!("SharedDiskStreamPool inbox mutex poisoned on worker");
                    active.append(&mut poisoned.into_inner());
                }
            }
        }

        let mut did_work = false;
        let mut idx = 0usize;
        while idx < active.len() {
            if active[idx].control.is_closed() {
                let _reaped = active.swap_remove(idx);
                inbox.active_count.fetch_sub(1, Ordering::AcqRel);
                did_work = true;
                continue;
            }
            if active[idx].service_once() {
                did_work = true;
            }
            idx += 1;
        }

        if did_work {
            continue;
        }

        inbox.waker.wake_pending.store(false, Ordering::SeqCst);
        let any_ready = shutdown.load(Ordering::Acquire)
            || inbox.has_incoming.load(Ordering::Acquire)
            || active.iter().any(ManagedStream::needs_work);
        if !any_ready {
            thread::park_timeout(park_timeout);
        }
    }

    let remaining = active.len();
    active.clear();
    if remaining > 0 {
        inbox.active_count.fetch_sub(remaining, Ordering::AcqRel);
    }
}

static GLOBAL_DISK_STREAM_POOL: OnceLock<Result<SharedDiskStreamPool, alloc::string::String>> =
    OnceLock::new();

/// Returns a reference to the process-wide shared disk-I/O worker pool
/// (`DEFAULT_DISK_IO_THREADS = 2`).
///
/// # Errors
/// Returns [`StreamOpenError::PoolInitFailed`] if spawning the background threads failed.
pub fn global_disk_stream_pool() -> Result<&'static SharedDiskStreamPool, StreamOpenError> {
    let result = GLOBAL_DISK_STREAM_POOL.get_or_init(|| {
        SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).map_err(|err| format!("{err}"))
    });
    match result {
        Ok(pool) => Ok(pool),
        Err(msg) => Err(StreamOpenError::PoolInitFailed(msg.clone())),
    }
}
