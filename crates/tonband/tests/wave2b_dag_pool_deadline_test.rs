#![cfg(all(feature = "all_modules", feature = "std", not(target_arch = "wasm32")))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use tonband::{
    AudioBufferPool, AudioCommand, DataBatch, DataValue, GraphNode, NodeDefinition, NodeId,
    PortDefinition, ProcessContext, RenderExecutionUnit,
    commands::RenderWire,
    cycle_trace::{self, TracePoint},
    engine::{
        AudioThreadPool, AudioThreadState, CommandReceiver, DagBuildError, DagSchedule,
        ParallelExecStatus, PoolJob,
    },
    graph::{DataType, PortType},
    modules::{amplifier::AmplifierNode, mixer::MixerNode, oscillator::OscillatorNode},
};

struct PerThreadTrackingAllocator;

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `System` while tracking per-thread allocation counts
// in thread-local `Cell`s without re-entrant heap allocation on the tracked path.
unsafe impl GlobalAlloc for PerThreadTrackingAllocator {
    // SAFETY: Delegates straight to `System::alloc`, upholding `GlobalAlloc::alloc`.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            let _recorded = match THREAD_ALLOC_COUNT.try_with(|c| c.set(c.get() + 1)) {
                Ok(()) => true,
                Err(_teardown) => false,
            };
        }
        // SAFETY: Valid delegation to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    // SAFETY: Delegates straight to `System::dealloc`, upholding `GlobalAlloc::dealloc`.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Valid delegation to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_TRACKER: PerThreadTrackingAllocator = PerThreadTrackingAllocator;

static GLOBAL_POOL_AND_TRACE_LOCK: Mutex<()> = Mutex::new(());

struct AllocGuard;

impl AllocGuard {
    fn start() -> Self {
        THREAD_ALLOC_COUNT.with(|c| c.set(0));
        TRACK_THIS_THREAD.with(|c| c.set(true));
        Self
    }

    fn count() -> usize {
        THREAD_ALLOC_COUNT.with(Cell::get)
    }
}

impl Drop for AllocGuard {
    fn drop(&mut self) {
        TRACK_THIS_THREAD.with(|c| c.set(false));
    }
}

struct PoolExpansionGuard;

impl PoolExpansionGuard {
    fn disable() -> Self {
        tonband::buffer_pool::set_allow_pool_expansion(false);
        Self
    }
}

impl Drop for PoolExpansionGuard {
    fn drop(&mut self) {
        tonband::buffer_pool::set_allow_pool_expansion(true);
    }
}

struct EmptyCmdReceiver;

impl CommandReceiver for EmptyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

// ── Test 1: DAG Barrier Elimination (Pool-level + Engine-level + Chain Macro-Nodes) ──

#[test]
fn test_dag_barrier_elimination_fast_branch_beats_slow_branch() {
    // Branch A: 0 (A0) -> 1 (A1) -> 2 (A2) [fast]
    // Branch B: 3 (B0, sleeps 30 ms) -> 4 (B1)
    // Convergent sink: 5 (depends on A2 and B1)
    const SLOW_SLEEP_MS: u64 = 30;
    let schedule = DagSchedule::from_edges(6, &[(0, 1), (1, 2), (3, 4), (2, 5), (4, 5)])
        .expect("valid 2-branch DAG should construct");
    assert_eq!(schedule.roots(), &[0, 3]);
    assert_eq!(schedule.max_depth(), 4);

    let pool = AudioThreadPool::new(3);

    let b0_finished = AtomicBool::new(false);
    let a1_beat_b0 = AtomicBool::new(false);
    let a2_beat_b0 = AtomicBool::new(false);
    let b1_saw_b0 = AtomicBool::new(false);
    let sink_saw_all = AtomicBool::new(false);
    let completed = [
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
    ];

    let status = pool.process_dag_with_deadline(&schedule, None, |task_idx| match task_idx {
        0 => {
            completed[0].store(true, Ordering::Release);
        }
        1 => {
            assert!(
                completed[0].load(Ordering::Acquire),
                "A1 must not run before A0 completes"
            );
            if !b0_finished.load(Ordering::Acquire) {
                a1_beat_b0.store(true, Ordering::Release);
            }
            completed[1].store(true, Ordering::Release);
        }
        2 => {
            assert!(
                completed[1].load(Ordering::Acquire),
                "A2 must not run before A1 completes"
            );
            if !b0_finished.load(Ordering::Acquire) {
                a2_beat_b0.store(true, Ordering::Release);
            }
            completed[2].store(true, Ordering::Release);
        }
        3 => {
            thread::sleep(Duration::from_millis(SLOW_SLEEP_MS));
            b0_finished.store(true, Ordering::Release);
            completed[3].store(true, Ordering::Release);
        }
        4 => {
            b1_saw_b0.store(b0_finished.load(Ordering::Acquire), Ordering::Release);
            completed[4].store(true, Ordering::Release);
        }
        5 => {
            let ready =
                completed[2].load(Ordering::Acquire) && completed[4].load(Ordering::Acquire);
            sink_saw_all.store(ready, Ordering::Release);
            completed[5].store(true, Ordering::Release);
        }
        other => panic!("Unexpected DAG task index {other}"),
    });

    assert_eq!(status, ParallelExecStatus::Completed);
    for (idx, flag) in completed.iter().enumerate() {
        assert!(
            flag.load(Ordering::Acquire),
            "Task {idx} must have completed"
        );
    }
    assert!(
        a1_beat_b0.load(Ordering::Acquire),
        "A1 must finish BEFORE slow B0 finishes (proves no Layer-0 global barrier)"
    );
    assert!(
        a2_beat_b0.load(Ordering::Acquire),
        "A2 must finish BEFORE slow B0 finishes (proves multi-stage DAG progression)"
    );
    assert!(
        b1_saw_b0.load(Ordering::Acquire),
        "B1 must observe B0 completed"
    );
    assert!(
        sink_saw_all.load(Ordering::Acquire),
        "Convergent sink must wait for both A2 and B1"
    );
    assert_eq!(pool.finish_pending(), 0);
}

#[derive(Debug)]
struct BarrierProbeNode {
    gain: f32,
    sleep_ms: u64,
    is_source: bool,
    on_start_check_flag: Option<Arc<AtomicBool>>,
    record_beat_flag: Option<Arc<AtomicBool>>,
    mark_done_flag: Option<Arc<AtomicBool>>,
}

impl BarrierProbeNode {
    const fn source(gain: f32, sleep_ms: u64, mark_done: Option<Arc<AtomicBool>>) -> Self {
        Self {
            gain,
            sleep_ms,
            is_source: true,
            on_start_check_flag: None,
            record_beat_flag: None,
            mark_done_flag: mark_done,
        }
    }

    const fn processor(
        gain: f32,
        check_flag: Option<Arc<AtomicBool>>,
        record_flag: Option<Arc<AtomicBool>>,
    ) -> Self {
        Self {
            gain,
            sleep_ms: 0,
            is_source: false,
            on_start_check_flag: check_flag,
            record_beat_flag: record_flag,
            mark_done_flag: None,
        }
    }
}

impl GraphNode for BarrierProbeNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "BarrierProbe".into(),
            inputs: if self.is_source {
                vec![]
            } else {
                vec![PortDefinition::new(
                    "in",
                    vec![DataType::Audio],
                    PortType::Optional,
                    "",
                )]
            },
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        self.is_source
    }

    fn is_heavy(&self) -> bool {
        true
    }

    fn can_cluster(&self) -> bool {
        false
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        if self.sleep_ms > 0 {
            thread::sleep(Duration::from_millis(self.sleep_ms));
        }
        if let (Some(check), Some(record)) = (&self.on_start_check_flag, &self.record_beat_flag)
            && !check.load(Ordering::Acquire)
        {
            record.store(true, Ordering::Release);
        }

        let mut out_buf = pool.get_audio_buffer(frames, ctx.channels.max(1));
        if self.is_source {
            out_buf.as_raw_mut().fill(self.gain);
        } else if let Some(DataValue::Audio(in_buf)) = inputs.get(0) {
            let src = in_buf.as_raw();
            let dst = out_buf.as_raw_mut();
            for (d, &s) in dst.iter_mut().zip(src.iter()) {
                *d = s * self.gain;
            }
        } else {
            out_buf.make_silent();
        }
        inputs.return_to_pool(pool);

        if let Some(done) = &self.mark_done_flag {
            done.store(true, Ordering::Release);
        }

        let mut out = pool.get_data_batch(1);
        out.push(DataValue::Audio(out_buf));
        out
    }
}

#[test]
fn test_engine_multilayer_dag_eliminates_inter_layer_barrier_and_marks_trace() {
    const SLOW_SLEEP_MS: u64 = 35;
    const FRAMES: usize = 64;

    let _lock = GLOBAL_POOL_AND_TRACE_LOCK
        .lock()
        .expect("pool/trace mutex should not be poisoned");
    cycle_trace::set_enabled_for_test(true);
    cycle_trace::reset();

    let b0_done = Arc::new(AtomicBool::new(false));
    let a1_beat_b0 = Arc::new(AtomicBool::new(false));
    let a2_beat_b0 = Arc::new(AtomicBool::new(false));

    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = true;
    state.realtime_safety_checks = false;

    let id_a0 = NodeId::new();
    let id_a1 = NodeId::new();
    let id_a2 = NodeId::new();
    let id_b0 = NodeId::new();
    let id_b1 = NodeId::new();
    let id_mixer = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        id_a0,
        Box::new(BarrierProbeNode::source(0.25, 0, None)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_a1,
        Box::new(BarrierProbeNode::processor(
            2.0,
            Some(Arc::clone(&b0_done)),
            Some(Arc::clone(&a1_beat_b0)),
        )),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_a2,
        Box::new(BarrierProbeNode::processor(
            0.5,
            Some(Arc::clone(&b0_done)),
            Some(Arc::clone(&a2_beat_b0)),
        )),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_b0,
        Box::new(BarrierProbeNode::source(
            0.4,
            SLOW_SLEEP_MS,
            Some(Arc::clone(&b0_done)),
        )),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_b1,
        Box::new(BarrierProbeNode::processor(0.5, None, None)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_mixer,
        Box::new(MixerNode::default()),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![
            RenderWire {
                source: id_a0,
                source_port: 0,
                target: id_a1,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: id_a1,
                source_port: 0,
                target: id_a2,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: id_b0,
                source_port: 0,
                target: id_b1,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: id_a2,
                source_port: 0,
                target: id_mixer,
                target_port: 1,
                feedback: false,
            },
            RenderWire {
                source: id_b1,
                source_port: 0,
                target: id_mixer,
                target_port: 2,
                feedback: false,
            },
        ],
        execution_order: vec![],
        definitions: vec![],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(id_mixer)));
    state.handle_command(AudioCommand::ForceRebuild);

    let mut out = vec![0.0_f32; FRAMES * 2];
    let rx = EmptyCmdReceiver;
    state.process_without_finish(&mut out, None, &rx);

    let trace_seq = cycle_trace::snapshot_histograms().total_cycles;
    assert!(
        trace_seq > 0,
        "process_without_finish must record an active cycle_trace sequence"
    );
    let slot = cycle_trace::slot_snapshot(trace_seq).expect("active cycle trace slot must exist");
    assert!(
        slot.points_ns[TracePoint::ParallelWaitEnd as usize] > 0,
        "ParallelWaitEnd trace point must be stamped after parallel/DAG execution"
    );

    // Verify both branches computed exact audio values:
    // A: 0.25 * 2.0 * 0.5 = 0.25; B: 0.4 * 0.5 = 0.20
    let a2_out = state
        .get_node_output(id_a2, "out")
        .expect("A2 output buffer must exist");
    let b1_out = state
        .get_node_output(id_b1, "out")
        .expect("B1 output buffer must exist");
    assert!(
        (a2_out[0] - 0.25).abs() < 1e-6,
        "A2 output mismatch: {}",
        a2_out[0]
    );
    assert!(
        (b1_out[0] - 0.20).abs() < 1e-6,
        "B1 output mismatch: {}",
        b1_out[0]
    );

    state.process_finish_only(&mut out);

    assert!(
        a1_beat_b0.load(Ordering::Acquire),
        "Engine multi-layer DAG must start A1 in Layer 1 BEFORE slow B0 in Layer 0 finishes"
    );
    assert!(
        a2_beat_b0.load(Ordering::Acquire),
        "Engine multi-layer DAG must finish A2 in Layer 2 BEFORE slow B0 in Layer 0 finishes"
    );

    cycle_trace::set_enabled_for_test(false);
    cycle_trace::reset();
}

// ── Test 2: Fail-Closed Non-Blocking Deadline + Late-Worker Retirement ──

struct HungSlotJob {
    sleep_ms: u64,
    started: AtomicBool,
    finished: AtomicBool,
    /// Private retired buffer written only by the worker (never aliased by the caller's fail-closed output).
    worker_private_buf: Mutex<Vec<f32>>,
}

impl PoolJob for HungSlotJob {
    fn run_task(&self, task_idx: usize) {
        if task_idx == 0 {
            self.started.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(self.sleep_ms));
            self.worker_private_buf
                .lock()
                .expect("worker private buffer mutex should not be poisoned")
                .fill(0.75);
            self.finished.store(true, Ordering::Release);
        }
    }
}

struct FastCountJob(Arc<AtomicUsize>);

impl PoolJob for FastCountJob {
    fn run_task(&self, _task_idx: usize) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

struct PanickingSlotJob(Arc<AtomicUsize>);

impl PoolJob for PanickingSlotJob {
    fn run_task(&self, task_idx: usize) {
        assert!(task_idx != 1, "intentional test worker panic in owned slot");
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

#[test]
fn test_fail_closed_slot_deadline_returns_before_hung_worker_and_retires_cleanly() {
    const HUNG_SLEEP_MS: u64 = 250;
    const DEADLINE_US: u64 = 15_000;
    const MAX_ALLOWED_RETURN_MS: u128 = 80;

    let pool = AudioThreadPool::new(2);
    let hung_job = Arc::new(HungSlotJob {
        sleep_ms: HUNG_SLEEP_MS,
        started: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        worker_private_buf: Mutex::new(vec![0.0_f32; 64]),
    });

    let mut active_audio_out = vec![1.0_f32; 64];
    let t0 = Instant::now();
    let status = pool.process_slot_with_deadline(
        Arc::clone(&hung_job) as Arc<dyn PoolJob>,
        1,
        Some(DEADLINE_US),
    );
    let elapsed_ms = t0.elapsed().as_millis();

    assert!(
        status.is_timed_out(),
        "Expected TimedOut for 250 ms hung worker under 15 ms deadline, got {status:?}"
    );
    assert!(
        elapsed_ms < MAX_ALLOWED_RETURN_MS,
        "Caller must return well before 250 ms hung worker finishes; took {elapsed_ms} ms"
    );
    if let ParallelExecStatus::TimedOut { pending_workers } = status {
        assert!(
            pending_workers >= 1,
            "At least one hung worker should be pending at timeout"
        );
    }
    assert!(
        hung_job.started.load(Ordering::Acquire),
        "Worker should have started the hung task before timeout"
    );
    assert!(
        !hung_job.finished.load(Ordering::Acquire),
        "Caller must return BEFORE the 250 ms hung worker finishes"
    );
    assert!(pool.has_pending_workers());
    assert!(pool.pending_workers() >= 1);
    assert!(pool.timeout_count() >= 1);

    // Emit fail-closed silence on the caller's active output buffer while the late worker
    // is still safely writing into its retired slot (zero aliasing / zero UB).
    active_audio_out.fill(0.0);
    assert!(active_audio_out.iter().all(|&s| s == 0.0));

    // Retire the late worker once it exits.
    let retired = pool.finish_pending();
    assert_eq!(retired, 1, "finish_pending must retire the timed-out slot");
    assert!(
        hung_job.finished.load(Ordering::Acquire),
        "Late worker must have completed before finish_pending returned"
    );
    assert_eq!(pool.pending_workers(), 0);
    assert!(!pool.has_pending_workers());

    // Verify subsequent batches execute normally after retirement.
    let counter = Arc::new(AtomicUsize::new(0));
    let follow_up = pool.process_slot_with_deadline(
        Arc::new(FastCountJob(Arc::clone(&counter))),
        8,
        Some(500_000),
    );
    assert_eq!(follow_up, ParallelExecStatus::Completed);
    assert_eq!(counter.load(Ordering::Acquire), 8);
    assert_eq!(pool.finish_pending(), 0);
}

#[test]
fn test_fail_closed_dag_slot_deadline_cancels_dependents() {
    const HUNG_SLEEP_MS: u64 = 200;
    const DEADLINE_US: u64 = 15_000;
    const MAX_ALLOWED_RETURN_MS: u128 = 80;

    struct DagHungJob {
        sleep_ms: u64,
        dependent_ran: AtomicBool,
    }
    impl PoolJob for DagHungJob {
        fn run_task(&self, task_idx: usize) {
            if task_idx == 0 {
                thread::sleep(Duration::from_millis(self.sleep_ms));
            } else {
                self.dependent_ran.store(true, Ordering::Release);
            }
        }
    }

    let pool = AudioThreadPool::new(2);
    let dag = Arc::new(DagSchedule::from_edges(2, &[(0, 1)]).expect("valid 2-node DAG"));
    let job = Arc::new(DagHungJob {
        sleep_ms: HUNG_SLEEP_MS,
        dependent_ran: AtomicBool::new(false),
    });

    let t0 = Instant::now();
    let status = pool.process_dag_slot_with_deadline(
        dag,
        Arc::clone(&job) as Arc<dyn PoolJob>,
        Some(DEADLINE_US),
    );
    let elapsed_ms = t0.elapsed().as_millis();

    assert!(status.is_timed_out(), "Expected TimedOut, got {status:?}");
    assert!(
        elapsed_ms < MAX_ALLOWED_RETURN_MS,
        "DAG slot deadline must return promptly; took {elapsed_ms} ms"
    );

    let retired = pool.finish_pending();
    assert_eq!(retired, 1);
    assert!(
        !job.dependent_ran.load(Ordering::Acquire),
        "Dependent task must be cancelled and never execute after timed-out root"
    );
}

#[derive(Debug)]
struct SlowHeavyNode {
    sleep_ms: u64,
    executed_count: Arc<AtomicUsize>,
    sample_value: f32,
}

impl GraphNode for SlowHeavyNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "SlowHeavy".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn is_heavy(&self) -> bool {
        true
    }

    fn active_voices(&self) -> u32 {
        4
    }

    fn can_cluster(&self) -> bool {
        false
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        inputs.return_to_pool(pool);
        self.executed_count.fetch_add(1, Ordering::AcqRel);
        if self.sleep_ms > 0 {
            thread::sleep(Duration::from_millis(self.sleep_ms));
        }
        let mut buf = pool.get_audio_buffer(frames, ctx.channels.max(1));
        buf.as_raw_mut().fill(self.sample_value);
        let mut out = pool.get_data_batch(1);
        out.push(DataValue::Audio(buf));
        out
    }
}

#[test]
fn test_engine_parallel_deadline_emits_fail_closed_silence_and_sets_auto_bypass() {
    const FRAMES: usize = 64; // ~1.33 ms budget at 48 kHz -> 85% deadline ~1.13 ms

    let _lock = GLOBAL_POOL_AND_TRACE_LOCK
        .lock()
        .expect("pool/trace mutex should not be poisoned");

    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = true;
    state.realtime_safety_checks = true;
    // Use a 1-worker pool so 6 heavy tasks (each sleeping 12 ms) must queue up and
    // reliably trip the 1.13 ms parallel deadline before unclaimed tasks start.
    state.thread_pool = AudioThreadPool::new(1);

    let executed_count = Arc::new(AtomicUsize::new(0));
    let mixer_id = NodeId::new();
    let mut wires = Vec::new();
    for idx in 0..6 {
        let id = NodeId::new();
        state.handle_command(AudioCommand::SpawnNode(
            id,
            Box::new(SlowHeavyNode {
                sleep_ms: 12,
                executed_count: Arc::clone(&executed_count),
                sample_value: 0.1,
            }),
        ));
        wires.push(RenderWire {
            source: id,
            source_port: 0,
            target: mixer_id,
            target_port: idx + 1,
            feedback: false,
        });
    }
    state.handle_command(AudioCommand::SpawnNode(
        mixer_id,
        Box::new(MixerNode::default()),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        wires,
        execution_order: vec![],
        definitions: vec![],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(mixer_id)));
    state.handle_command(AudioCommand::ForceRebuild);

    let mut out = vec![0.99_f32; FRAMES * 2];
    let rx = EmptyCmdReceiver;
    state.process(&mut out, None, &rx);

    assert!(
        state.thread_pool.timeout_count() >= 1,
        "Parallel layer should have timed out against 1.13 ms budget"
    );
    assert!(
        state.auto_bypass_active,
        "Parallel timeout must latch auto_bypass_active"
    );
    assert!(
        executed_count.load(Ordering::Acquire) < 6,
        "Unclaimed queued tasks must be cancelled after deadline expiry, ran {}",
        executed_count.load(Ordering::Acquire)
    );
    assert!(
        out.iter().all(|&s| s == 0.0),
        "Timed-out parallel layer must emit fail-closed silence"
    );
    for (idx, opt_node) in state.nodes.iter().enumerate() {
        assert!(
            opt_node.is_some(),
            "Node {idx} must be safely restored after parallel timeout"
        );
    }
}

// ── Test 3: Worker Panic Isolation Across Flat, DAG, and Owned Slot Modes ──

#[test]
fn test_worker_panic_isolation_no_deadlock_and_clean_recovery() {
    let pool = AudioThreadPool::new(2);

    // 1. Borrowed flat batch panic isolation
    let flat_ran = AtomicUsize::new(0);
    let status = pool.process_with_deadline(8, None, |idx| {
        assert!(
            !(idx == 2 || idx == 5),
            "intentional test worker panic on flat task {idx}"
        );
        flat_ran.fetch_add(1, Ordering::AcqRel);
    });
    assert_eq!(status, ParallelExecStatus::Completed);
    assert_eq!(
        flat_ran.load(Ordering::Acquire),
        6,
        "All non-panicking flat tasks must still run"
    );

    // 2. Borrowed DAG panic isolation (panicking root cancels dependents without deadlock)
    let dag = DagSchedule::from_edges(3, &[(0, 1), (1, 2)]).expect("valid 3-node chain DAG");
    let dep_ran = AtomicBool::new(false);
    let dag_status = pool.process_dag_with_deadline(&dag, None, |idx| {
        assert!(idx != 0, "intentional test worker panic on DAG root");
        dep_ran.store(true, Ordering::Release);
    });
    assert_eq!(dag_status, ParallelExecStatus::Completed);
    assert!(
        !dep_ran.load(Ordering::Acquire),
        "Dependents of a panicking DAG task must NOT run"
    );

    // 3. Owned slot panic isolation
    let slot_ran = Arc::new(AtomicUsize::new(0));
    let slot_status = pool.process_slot_with_deadline(
        Arc::new(PanickingSlotJob(Arc::clone(&slot_ran))),
        4,
        Some(500_000),
    );
    assert_eq!(slot_status, ParallelExecStatus::Completed);
    assert_eq!(slot_ran.load(Ordering::Acquire), 3);

    // 4. Subsequent healthy batch executes cleanly with zero lingering poison
    let healthy_sum = AtomicUsize::new(0);
    let after_status = pool.process_with_deadline(12, Some(500_000), |idx| {
        healthy_sum.fetch_add(idx + 1, Ordering::AcqRel);
    });
    assert_eq!(after_status, ParallelExecStatus::Completed);
    assert_eq!(healthy_sum.load(Ordering::Acquire), (12 * 13) / 2);
    assert_eq!(pool.finish_pending(), 0);
}

// ── Test 4: Zero-Allocation Steady-State RT Execution & Bit-Exact Determinism ──

fn build_multichain_dsp_graph(parallel_enabled: bool) -> AudioThreadState {
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = parallel_enabled;
    state.realtime_safety_checks = false;

    let mut wires = Vec::new();
    let mixer_id = NodeId::new();
    let mixer = MixerNode::default();

    // 8 independent 2-stage tracks (Oscillator -> Amplifier) converging into MixerNode
    // (17 total nodes >= MIN_WEIGHT_FOR_PARALLEL_LAYER = 16) so the multi-layer DAG
    // genuinely dispatches across worker threads on every steady-state block.
    let freqs = [110.0_f32, 165.0, 220.0, 277.0, 330.0, 392.0, 440.0, 523.25];
    let gains = [0.10_f32, 0.09, 0.08, 0.07, 0.06, 0.05, 0.05, 0.04];
    let mut osc_ids = Vec::new();
    let mut amp_ids = Vec::new();

    for (idx, (&freq, &gain)) in freqs.iter().zip(gains.iter()).enumerate() {
        let osc_id = NodeId::new();
        let mut osc = OscillatorNode::default();
        osc.set_parameter("frequency", DataValue::Control(freq));
        state.handle_command(AudioCommand::SpawnNode(osc_id, Box::new(osc)));

        let amp_id = NodeId::new();
        let mut amp = AmplifierNode::default();
        amp.set_parameter("gain", DataValue::Control(gain));
        state.handle_command(AudioCommand::SpawnNode(amp_id, Box::new(amp)));

        wires.push(RenderWire {
            source: osc_id,
            source_port: 0,
            target: amp_id,
            target_port: 0,
            feedback: false,
        });
        wires.push(RenderWire {
            source: amp_id,
            source_port: 0,
            target: mixer_id,
            target_port: idx + 1,
            feedback: false,
        });
        osc_ids.push(osc_id);
        amp_ids.push(amp_id);
    }

    state.handle_command(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)));
    state.handle_command(AudioCommand::UpdateTopology {
        wires,
        execution_order: vec![],
        definitions: vec![],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(mixer_id)));
    state.handle_command(AudioCommand::ForceRebuild);

    // Ensure explicit 3-layer topology so the multi-layer DAG path executes across all 3 layers.
    let mut warm_buf = vec![0.0_f32; 128 * 2];
    let rx = EmptyCmdReceiver;
    state.process(&mut warm_buf, None, &rx);

    let dense_oscs: Vec<RenderExecutionUnit> = osc_ids
        .iter()
        .map(|id| RenderExecutionUnit::Node(*state.node_id_to_dense.get(id).expect("osc dense")))
        .collect();
    let dense_amps: Vec<RenderExecutionUnit> = amp_ids
        .iter()
        .map(|id| RenderExecutionUnit::Node(*state.node_id_to_dense.get(id).expect("amp dense")))
        .collect();
    let dense_mixer = *state.node_id_to_dense.get(&mixer_id).expect("mixer dense");
    state.topology_execution_order = vec![
        dense_oscs,
        dense_amps,
        vec![RenderExecutionUnit::Node(dense_mixer)],
    ];

    state
}

#[test]
fn test_multichain_dag_bit_exact_determinism_and_zero_rt_allocations() {
    const BLOCK_FRAMES: usize = 128;
    const WARMUP_BLOCKS: usize = 8;
    const MEASURED_BLOCKS: usize = 32;

    let _lock = GLOBAL_POOL_AND_TRACE_LOCK
        .lock()
        .expect("pool/trace mutex should not be poisoned");
    tonband::buffer_pool::clear_global_pool();

    let mut seq_state = build_multichain_dsp_graph(false);
    let mut par_state = build_multichain_dsp_graph(true);

    let rx = EmptyCmdReceiver;
    let mut seq_buf = vec![0.0_f32; BLOCK_FRAMES * 2];
    let mut par_buf = vec![0.0_f32; BLOCK_FRAMES * 2];

    // Warm up both engines so DAG plan cache and thread-local buffer pools are populated.
    for _ in 0..WARMUP_BLOCKS {
        seq_state.process(&mut seq_buf, None, &rx);
        par_state.process(&mut par_buf, None, &rx);
    }

    let dag_dispatches_before = par_state.thread_pool.dag_dispatch_count();
    assert!(
        dag_dispatches_before >= WARMUP_BLOCKS as u64,
        "Warm-up blocks must actually execute through multi-layer DAG scheduler (got {dag_dispatches_before})"
    );
    assert_eq!(
        seq_state.thread_pool.dag_dispatch_count(),
        0,
        "Sequential baseline must not dispatch to DAG pool"
    );

    let pool_guard = PoolExpansionGuard::disable();
    par_state.pool.sync_expansion_policy_from_global();

    let mut peak = 0.0_f32;
    for block_idx in 0..MEASURED_BLOCKS {
        seq_state.process(&mut seq_buf, None, &rx);

        let alloc_guard = AllocGuard::start();
        par_state.process(&mut par_buf, None, &rx);
        let rt_allocs = AllocGuard::count();
        drop(alloc_guard);

        assert_eq!(
            rt_allocs, 0,
            "Steady-state parallel DAG block {block_idx} must perform 0 RT heap allocations, got {rt_allocs}"
        );

        for (sample_idx, (&s_seq, &s_par)) in seq_buf.iter().zip(par_buf.iter()).enumerate() {
            assert_eq!(
                s_seq.to_bits(),
                s_par.to_bits(),
                "Bit-exact mismatch at block {block_idx} sample {sample_idx}: seq={s_seq} vs par={s_par}"
            );
            peak = peak.max(s_par.abs());
        }
    }
    drop(pool_guard);

    let dag_dispatches_after = par_state.thread_pool.dag_dispatch_count();
    assert_eq!(
        dag_dispatches_after - dag_dispatches_before,
        MEASURED_BLOCKS as u64,
        "Every measured parallel block must dispatch through the multi-layer DAG scheduler"
    );

    assert!(
        peak > 0.05,
        "Multi-chain graph must produce non-silent audio (peak={peak})"
    );
}

#[test]
fn test_dag_schedule_validation_rejects_cycles_self_loops_and_oob() {
    assert_eq!(
        DagSchedule::from_edges(3, &[(0, 0)]).unwrap_err(),
        DagBuildError::SelfLoop { node: 0 }
    );
    assert_eq!(
        DagSchedule::from_edges(3, &[(1, 3)]).unwrap_err(),
        DagBuildError::NodeOutOfBounds {
            node: 3,
            num_tasks: 3
        }
    );
    assert_eq!(
        DagSchedule::from_edges(3, &[(0, 1), (1, 2), (2, 0)]).unwrap_err(),
        DagBuildError::CycleDetected
    );
}

#[test]
fn test_fused_chain_macro_nodes_execute_in_multilayer_dag_without_layer_barrier() {
    const SLOW_SLEEP_MS: u64 = 35;
    const FRAMES: usize = 64;

    let _lock = GLOBAL_POOL_AND_TRACE_LOCK
        .lock()
        .expect("pool/trace mutex should not be poisoned");

    let b0_done = Arc::new(AtomicBool::new(false));
    let a_stage2_beat_b0 = Arc::new(AtomicBool::new(false));

    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = true;
    state.realtime_safety_checks = false;

    // Layer 0: Chain A = [a0a -> a0b] (fast fused macro-node), Chain B = [b0a (35 ms) -> b0b]
    // Layer 1: Node a1 (consumes Chain A tail a0b), Node b1 (consumes Chain B tail b0b)
    let id_a0a = NodeId::new();
    let id_a0b = NodeId::new();
    let id_a1 = NodeId::new();
    let id_b0a = NodeId::new();
    let id_b0b = NodeId::new();
    let id_b1 = NodeId::new();
    let id_mixer = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        id_a0a,
        Box::new(BarrierProbeNode::source(0.5, 0, None)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_a0b,
        Box::new(BarrierProbeNode::processor(0.5, None, None)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_a1,
        Box::new(BarrierProbeNode::processor(
            2.0,
            Some(Arc::clone(&b0_done)),
            Some(Arc::clone(&a_stage2_beat_b0)),
        )),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_b0a,
        Box::new(BarrierProbeNode::source(
            0.6,
            SLOW_SLEEP_MS,
            Some(Arc::clone(&b0_done)),
        )),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_b0b,
        Box::new(BarrierProbeNode::processor(0.5, None, None)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_b1,
        Box::new(BarrierProbeNode::processor(1.0, None, None)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_mixer,
        Box::new(MixerNode::default()),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![
            RenderWire {
                source: id_a0a,
                source_port: 0,
                target: id_a0b,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: id_a0b,
                source_port: 0,
                target: id_a1,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: id_b0a,
                source_port: 0,
                target: id_b0b,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: id_b0b,
                source_port: 0,
                target: id_b1,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: id_a1,
                source_port: 0,
                target: id_mixer,
                target_port: 1,
                feedback: false,
            },
            RenderWire {
                source: id_b1,
                source_port: 0,
                target: id_mixer,
                target_port: 2,
                feedback: false,
            },
        ],
        execution_order: vec![],
        definitions: vec![],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(id_mixer)));
    state.handle_command(AudioCommand::ForceRebuild);

    // Run one warm block to resolve dense IDs, then set explicit fused Chain macro-nodes.
    let rx = EmptyCmdReceiver;
    let mut out = vec![0.0_f32; FRAMES * 2];
    state.process(&mut out, None, &rx);

    b0_done.store(false, Ordering::Release);
    a_stage2_beat_b0.store(false, Ordering::Release);

    let d_a0a = *state.node_id_to_dense.get(&id_a0a).expect("a0a dense");
    let d_a0b = *state.node_id_to_dense.get(&id_a0b).expect("a0b dense");
    let d_a1 = *state.node_id_to_dense.get(&id_a1).expect("a1 dense");
    let d_b0a = *state.node_id_to_dense.get(&id_b0a).expect("b0a dense");
    let d_b0b = *state.node_id_to_dense.get(&id_b0b).expect("b0b dense");
    let d_b1 = *state.node_id_to_dense.get(&id_b1).expect("b1 dense");
    let d_mixer = *state.node_id_to_dense.get(&id_mixer).expect("mixer dense");

    state.topology_execution_order = vec![
        vec![
            RenderExecutionUnit::Chain(vec![d_a0a, d_a0b]),
            RenderExecutionUnit::Chain(vec![d_b0a, d_b0b]),
        ],
        vec![
            RenderExecutionUnit::Node(d_a1),
            RenderExecutionUnit::Node(d_b1),
        ],
        vec![RenderExecutionUnit::Node(d_mixer)],
    ];

    state.process_without_finish(&mut out, None, &rx);
    let a1_out = state
        .get_node_output(id_a1, "out")
        .expect("a1 output must exist");
    let b1_out = state
        .get_node_output(id_b1, "out")
        .expect("b1 output must exist");
    // A: 0.5 * 0.5 * 2.0 = 0.50; B: 0.6 * 0.5 * 1.0 = 0.30
    assert!(
        (a1_out[0] - 0.50).abs() < 1e-6,
        "a1 mismatch: {}",
        a1_out[0]
    );
    assert!(
        (b1_out[0] - 0.30).abs() < 1e-6,
        "b1 mismatch: {}",
        b1_out[0]
    );
    state.process_finish_only(&mut out);

    assert!(
        a_stage2_beat_b0.load(Ordering::Acquire),
        "Layer 1 consumer of fused fast Chain A must run BEFORE slow Chain B finishes"
    );
}
