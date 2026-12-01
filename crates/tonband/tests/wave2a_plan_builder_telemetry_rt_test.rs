#![cfg(all(feature = "all_modules", feature = "std"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use tonband::{
    AudioBufferPool, AudioCommand, BackgroundPlanBuilder, CompiledTopologyPlan, DataBatch,
    DataValue, GraphNode, MIN_PDC_DELAY_CAPACITY, NodeId, PdcDelayAssignment,
    PlanVerificationError, ProcessContext, RenderExecutionUnit, StatusDeliveryPriority,
    StatusQueue, StatusUpdate, TopologyBuildInput, TopologyNodeSpec,
    commands::{IpcCommand, RenderWire},
    cycle_trace::{self, TRACE_POINT_COUNT},
    data_model::{
        AutomationLane, AutomationPoint, CurveType, ParameterId, arranger::AutomationCurve,
    },
    dsp::DelayLine,
    engine::{AudioThreadState, CommandReceiver, types::BufferRef},
    graph::{
        DataType, NodeDefinition, NodeSubsystemRole, PortDefinition, PortType, RenderSubsystemMask,
    },
    modulation::matrix::{ModRoute, ModSourceId, ModTargetId},
    modules::{amplifier::AmplifierNode, oscillator::OscillatorNode, synth::SynthNode},
    plan_builder::compile_topology_plan,
    telemetry::{
        TELEMETRY_LUFS_FLOOR, TELEMETRY_SILENCE_FLOOR_DB, frequency_to_spectrum_bin, linear_to_dbfs,
    },
};

struct PerThreadAllocTracker;

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOCS: Cell<usize> = const { Cell::new(0) };
    static THREAD_DEALLOCS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `System` while tracking per-thread allocation and
// deallocation counts in thread-local `Cell`s without re-entrant heap activity.
unsafe impl GlobalAlloc for PerThreadAllocTracker {
    // SAFETY: Delegates directly to `System::alloc`.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            let _tracked = match THREAD_ALLOCS.try_with(|c| c.set(c.get() + 1)) {
                Ok(()) => true,
                Err(_teardown) => false,
            };
        }
        // SAFETY: Valid delegation to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    // SAFETY: Delegates directly to `System::dealloc`.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            let _tracked = match THREAD_DEALLOCS.try_with(|c| c.set(c.get() + 1)) {
                Ok(()) => true,
                Err(_teardown) => false,
            };
        }
        // SAFETY: Valid delegation to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_TRACKER: PerThreadAllocTracker = PerThreadAllocTracker;

static GLOBAL_TEST_LOCK: Mutex<()> = Mutex::new(());

struct AllocGuard;

impl AllocGuard {
    fn start() -> Self {
        THREAD_ALLOCS.with(|c| c.set(0));
        THREAD_DEALLOCS.with(|c| c.set(0));
        TRACK_THIS_THREAD.with(|c| c.set(true));
        Self
    }

    fn counts() -> (usize, usize) {
        (
            THREAD_ALLOCS.with(Cell::get),
            THREAD_DEALLOCS.with(Cell::get),
        )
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

fn lock_and_clear_pool() -> std::sync::MutexGuard<'static, ()> {
    let guard = GLOBAL_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tonband::buffer_pool::clear_global_pool();
    guard
}

fn run_blocks(state: &mut AudioThreadState, out: &mut [f32], count: usize) {
    let rx = EmptyCmdReceiver;
    for _ in 0..count {
        state.process(out, None, &rx);
    }
}

fn measure_rt<R>(
    state: &mut AudioThreadState,
    f: impl FnOnce(&mut AudioThreadState) -> R,
) -> (R, usize, usize) {
    let rt_guard = tonband::safety::RealTimeGuard::new();
    let alloc_guard = AllocGuard::start();
    let result = f(state);
    let (allocs, deallocs) = AllocGuard::counts();
    drop(alloc_guard);
    drop(rt_guard);
    (result, allocs, deallocs)
}

fn audio_def(name: &str, inputs: usize, outputs: usize) -> NodeDefinition {
    let mk = |pfx: &str, count: usize| {
        (0..count)
            .map(|i| {
                PortDefinition::new(
                    format!("{pfx}_{i}"),
                    vec![DataType::Audio],
                    PortType::Optional,
                    "",
                )
            })
            .collect()
    };
    NodeDefinition {
        name: String::from(name),
        inputs: mk("in", inputs),
        outputs: mk("out", outputs),
    }
}

#[derive(Debug)]
struct DynamicLatencyToneNode {
    latency: Arc<AtomicU32>,
    phase: f32,
    freq_hz: f32,
    amp: f32,
    fast_params: [f32; 4],
    flush_count: Arc<AtomicU32>,
}

impl DynamicLatencyToneNode {
    fn new(latency: Arc<AtomicU32>, freq_hz: f32, amp: f32) -> Self {
        Self {
            latency,
            phase: 0.0,
            freq_hz,
            amp,
            fast_params: [1.0; 4],
            flush_count: Arc::new(AtomicU32::new(0)),
        }
    }
}

impl GraphNode for DynamicLatencyToneNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        audio_def("DynamicLatencyTone", 0, 1)
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn latency_samples(&self) -> u32 {
        self.latency.load(Ordering::Acquire)
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if let Some(slot) = self.fast_params.get_mut(idx as usize) {
            *slot = value;
        }
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        self.fast_params.get(idx as usize).copied()
    }

    fn flush(&mut self) {
        self.flush_count.fetch_add(1, Ordering::AcqRel);
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        inputs.return_to_pool(pool);
        let ch = ctx.channels.max(1);
        let mut out = pool.get_audio_buffer(frames, ch);
        let sr = (ctx.sample_rate as f32).max(1.0);
        let step = core::f32::consts::TAU * self.freq_hz / sr;
        let gain = self.amp * self.fast_params[0];
        let raw = out.as_raw_mut();
        for f in 0..frames {
            let s = libm::sinf(self.phase) * gain;
            self.phase = (self.phase + step) % core::f32::consts::TAU;
            for c in 0..ch {
                raw[f * ch + c] = s;
            }
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

#[derive(Debug)]
struct DropTrackNode {
    name: &'static str,
    dropped: Arc<AtomicBool>,
}

impl Drop for DropTrackNode {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

impl GraphNode for DropTrackNode {
    tonband::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        audio_def(self.name, 0, 1)
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        inputs
    }
}

#[derive(Debug)]
struct TwoInputSumNode;

impl GraphNode for TwoInputSumNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        audio_def("TwoInputSum", 2, 1)
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let ch = ctx.channels.max(1);
        let mut out = pool.get_audio_buffer_zeroed(frames, ch);
        let dst = out.as_raw_mut();
        for val in inputs.iter() {
            if let DataValue::Audio(buf) = val {
                let src = buf.as_raw();
                let len = dst.len().min(src.len());
                for i in 0..len {
                    dst[i] += src[i];
                }
            }
        }
        inputs.return_to_pool(pool);
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

const fn wire(
    source: NodeId,
    source_port: usize,
    target: NodeId,
    target_port: usize,
) -> RenderWire {
    RenderWire {
        source,
        source_port,
        target,
        target_port,
        feedback: false,
    }
}

fn spawn_two_branch_sum_graph(
    lat_a: Arc<AtomicU32>,
    lat_b: Arc<AtomicU32>,
    freq_a: f32,
    freq_b: f32,
    amp: f32,
) -> (AudioThreadState, NodeId, NodeId, NodeId) {
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = false;
    state.realtime_safety_checks = true;
    let id_a = NodeId::new();
    let id_b = NodeId::new();
    let id_sum = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        id_a,
        Box::new(DynamicLatencyToneNode::new(lat_a, freq_a, amp)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        id_b,
        Box::new(DynamicLatencyToneNode::new(lat_b, freq_b, amp)),
    ));
    state.handle_command(AudioCommand::SpawnNode(id_sum, Box::new(TwoInputSumNode)));
    state.handle_command(AudioCommand::SetMasterOutput(Some(id_sum)));
    state.topology_wires = vec![wire(id_a, 0, id_sum, 0), wire(id_b, 0, id_sum, 1)];
    (state, id_a, id_b, id_sum)
}

fn build_valid_branch_and_feedback_input(generation: u64) -> TopologyBuildInput {
    let (id_a, id_b, id_mix, id_fx) = (NodeId::new(), NodeId::new(), NodeId::new(), NodeId::new());
    let spec = |id, dense_id, name, ins, lat, role| TopologyNodeSpec {
        id,
        dense_id,
        definition: audio_def(name, ins, 1),
        latency_samples: lat,
        can_cluster: false,
        bypassed: false,
        subsystem_role: role,
    };
    TopologyBuildInput {
        plan_generation: generation,
        dense_slot_count: 4,
        nodes: vec![
            spec(id_a, 0, "SrcA", 0, 128, NodeSubsystemRole::PureProcessor),
            spec(id_b, 1, "SrcB", 1, 0, NodeSubsystemRole::PureProcessor),
            spec(id_mix, 2, "Mix", 2, 0, NodeSubsystemRole::PureProcessor),
            spec(id_fx, 3, "Fx", 1, 32, NodeSubsystemRole::AudioSink),
        ],
        wires: vec![
            wire(id_a, 0, id_mix, 0),
            wire(id_b, 0, id_mix, 1),
            wire(id_mix, 0, id_fx, 0),
            RenderWire {
                source: id_fx,
                source_port: 0,
                target: id_b,
                target_port: 0,
                feedback: true,
            },
        ],
        master_output_node: Some(3),
        subsystem_mask: RenderSubsystemMask::LIVE_ALL,
        hardware_channels: 2,
    }
}

#[test]
fn test_compiled_topology_plan_verify_valid_and_all_four_error_classes() {
    let input = build_valid_branch_and_feedback_input(7);
    let valid_plan = compile_topology_plan(&input).expect("valid multi-branch + feedback plan");
    assert_eq!(valid_plan.plan_generation, 7);
    assert!(valid_plan.verify().is_ok());
    assert_eq!(valid_plan.pdc_input_delays.len(), 1);
    assert_eq!(valid_plan.pdc_input_delays[0].target_dense, 2);
    assert_eq!(valid_plan.pdc_input_delays[0].target_port, 1);
    assert_eq!(valid_plan.pdc_input_delays[0].delay_samples, 128);
    assert!(valid_plan.pdc_input_delays[0].delay_line.capacity() >= MIN_PDC_DELAY_CAPACITY);
    assert!(
        valid_plan.pdc_input_delays[0]
            .delay_line
            .capacity()
            .is_power_of_two()
    );

    // 1. Topological inversion: swap layer 0 and layer 1 so Mix executes before SrcA.
    let mut inverted = compile_topology_plan(&input).expect("baseline plan");
    inverted.execution_layers.swap(0, 1);
    assert!(matches!(
        inverted.verify(),
        Err(PlanVerificationError::TopologicalViolation { .. })
    ));

    // 2. Duplicate node placement across layers.
    let mut duplicate = compile_topology_plan(&input).expect("baseline plan");
    duplicate.execution_layers[1].push(RenderExecutionUnit::Node(0));
    assert_eq!(
        duplicate.verify(),
        Err(PlanVerificationError::DuplicateNode { node: 0 })
    );

    // 3. Single-producer write-slot aliasing within the same layer.
    let mut aliased = compile_topology_plan(&input).expect("baseline plan");
    let slot_from_a = aliased.buffer_slots.node_allocations[0]
        .as_ref()
        .expect("SrcA")
        .outputs[0];
    aliased.buffer_slots.node_allocations[1]
        .as_mut()
        .expect("SrcB")
        .outputs[0] = slot_from_a;
    assert_eq!(
        aliased.verify(),
        Err(PlanVerificationError::WriteSlotAliasing {
            layer: 0,
            slot: slot_from_a,
            first_node: 0,
            second_node: 1,
        })
    );

    // 4. Invalid PDC target (out-of-range port index and out-of-range dense node).
    for (target_dense, target_port) in [(2usize, 99usize), (42, 0)] {
        let mut bad = compile_topology_plan(&input).expect("baseline plan");
        bad.pdc_input_delays.push(PdcDelayAssignment {
            target_dense,
            target_port,
            delay_samples: 64,
            delay_line: DelayLine::new(MIN_PDC_DELAY_CAPACITY),
        });
        assert_eq!(
            bad.verify(),
            Err(PlanVerificationError::InvalidPdcTarget {
                target_dense,
                target_port
            })
        );
    }

    // Ensure non-empty write-slot alias check ignores BufferRef::Empty.
    let mut empty_check: CompiledTopologyPlan = compile_topology_plan(&input).expect("clean plan");
    empty_check.buffer_slots.node_allocations[0]
        .as_mut()
        .expect("SrcA")
        .outputs[0] = BufferRef::Empty;
    empty_check.buffer_slots.node_allocations[1]
        .as_mut()
        .expect("SrcB")
        .outputs[0] = BufferRef::Empty;
    assert!(empty_check.verify().is_ok());
}

#[test]
fn test_background_plan_builder_burst_coalescing_and_zero_rt_alloc_plan_swap() {
    let _lock = lock_and_clear_pool();
    let (mut state, _id_a, _id_b, _id_sum) = spawn_two_branch_sum_graph(
        Arc::new(AtomicU32::new(128)),
        Arc::new(AtomicU32::new(0)),
        440.0,
        660.0,
        0.25,
    );

    let mut builder = BackgroundPlanBuilder::new().expect("spawn BackgroundPlanBuilder");
    let base_input = state.snapshot_topology_build_input(1);

    // Burst 50 rapid edits via mark_dirty -> must coalesce ("last-state-wins").
    for generation in 1..=50u64 {
        let mut edit = base_input.clone();
        edit.plan_generation = generation;
        builder.mark_dirty(edit);
    }

    let mut sync_input = base_input.clone();
    sync_input.plan_generation = 51;
    assert_eq!(builder.rebuild_sync(sync_input), Ok(51));
    assert!(
        builder.compile_count() < 50,
        "Expected 50 rapid edits to coalesce into < 50 compiles, got {}",
        builder.compile_count()
    );

    let first_plan = builder.try_take_latest_plan().expect("plan gen 51");
    assert_eq!(first_plan.plan_generation, 51);
    assert!(builder.try_take_latest_plan().is_none());

    state.handle_command(AudioCommand::ApplyCompiledPlan(first_plan));
    assert_eq!(state.current_plan_generation(), 51);
    state.drain_gc_queues();

    let mut out = vec![0.0_f32; 256 * 2];
    run_blocks(&mut state, &mut out, 4);

    let mut second_input = base_input;
    second_input.plan_generation = 52;
    assert_eq!(builder.rebuild_sync(second_input), Ok(52));
    let second_plan = builder.try_take_latest_plan().expect("plan gen 52");

    let _pool_guard = PoolExpansionGuard::disable();
    state.pool.sync_expansion_policy_from_global();
    let (rebuild, allocs, deallocs) = measure_rt(&mut state, |s| {
        let r = s.handle_command(AudioCommand::ApplyCompiledPlan(second_plan));
        run_blocks(s, &mut out, 1);
        r
    });

    assert!(!rebuild, "ApplyCompiledPlan must not trigger RT rebuild");
    assert_eq!(state.current_plan_generation(), 52);
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "RT plan swap must be 0 alloc/dealloc"
    );
    assert!(state.plan_gc_queue.as_ref().is_some_and(|q| !q.is_empty()));
    state.drain_gc_queues();
    assert!(state.plan_gc_queue.as_ref().is_some_and(|q| q.is_empty()));
    drop(builder);
}

#[test]
fn test_live_pdc_change_uses_click_free_crossfade_with_zero_rt_allocs_and_gc_retirement() {
    let _lock = lock_and_clear_pool();
    let lat_a = Arc::new(AtomicU32::new(128));
    let (mut state, _id_a, _id_b, id_sum) = spawn_two_branch_sum_graph(
        Arc::clone(&lat_a),
        Arc::new(AtomicU32::new(0)),
        500.0,
        500.0,
        0.35,
    );

    let plan = compile_topology_plan(&state.snapshot_topology_build_input(1)).expect("PDC plan");
    state.handle_command(AudioCommand::ApplyCompiledPlan(Box::new(plan)));
    state.drain_gc_queues();

    let mut out = vec![0.0_f32; 256 * 2];
    run_blocks(&mut state, &mut out, 8);

    let dense_sum = state.node_id_to_dense[&id_sum];
    let pre_cap = state.input_delays[dense_sum]
        .as_ref()
        .and_then(|m| m.get(&1))
        .and_then(Option::as_ref)
        .expect("pre-allocated PDC DelayLine on Sum:1")
        .capacity();
    assert!(pre_cap >= MIN_PDC_DELAY_CAPACITY);

    // Bump branch A latency live from 128 -> 256 frames (512 stereo samples <= 4096 headroom).
    lat_a.store(256, Ordering::Release);
    let _pool_guard = PoolExpansionGuard::disable();
    state.pool.sync_expansion_policy_from_global();
    let ((), allocs, deallocs) = measure_rt(&mut state, |s| run_blocks(s, &mut out, 1));
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "Live PDC bump within headroom must be 0 alloc/dealloc"
    );
    assert_eq!(
        state.input_delay_frames[dense_sum]
            .as_ref()
            .and_then(|m| m.get(&1))
            .copied(),
        Some(256)
    );
    let post_delay = state.input_delays[dense_sum]
        .as_ref()
        .and_then(|m| m.get(&1))
        .and_then(Option::as_ref)
        .expect("DelayLine retained after bump");
    assert_eq!(post_delay.delay(), 512.0);
    assert!(!post_delay.is_crossfading());

    let mut max_step_delta = 0.0_f32;
    for frame in 1..256 {
        let curr = out[frame * 2];
        assert!(curr.is_finite());
        max_step_delta = max_step_delta.max((curr - out[(frame - 1) * 2]).abs());
    }
    assert!(
        max_step_delta < 0.25,
        "Click-free PDC max delta too large: {max_step_delta}"
    );

    // Dropping branch A latency back to 0 retains the pre-allocated DelayLine in-place (crossfading
    // delay -> 0.0 without RT drops) so re-enabling latency reuses it with 0 RT allocs/deallocs.
    lat_a.store(0, Ordering::Release);
    let ((), drop_allocs, drop_deallocs) = measure_rt(&mut state, |s| run_blocks(s, &mut out, 1));
    assert_eq!((drop_allocs, drop_deallocs), (0, 0));
    assert_eq!(
        state.input_delay_frames[dense_sum]
            .as_ref()
            .and_then(|m| m.get(&1))
            .copied(),
        None
    );
    let retained_delay = state.input_delays[dense_sum]
        .as_ref()
        .and_then(|m| m.get(&1))
        .and_then(Option::as_ref)
        .expect("DelayLine retained in-place when PDC drops to 0");
    assert_eq!(retained_delay.capacity(), pre_cap);
    assert_eq!(retained_delay.delay(), 0.0);

    lat_a.store(128, Ordering::Release);
    let ((), reuse_allocs, reuse_deallocs) = measure_rt(&mut state, |s| run_blocks(s, &mut out, 1));
    assert_eq!((reuse_allocs, reuse_deallocs), (0, 0));

    // Applying a zero-PDC compiled plan retires displaced DelayLines to delay_gc_queue with 0 RT deallocs.
    lat_a.store(0, Ordering::Release);
    let zero_pdc_plan = Box::new(
        compile_topology_plan(&state.snapshot_topology_build_input(2)).expect("zero PDC plan"),
    );
    let ((), retire_allocs, retire_deallocs) = measure_rt(&mut state, |s| {
        s.handle_command(AudioCommand::ApplyCompiledPlan(zero_pdc_plan));
    });
    assert_eq!((retire_allocs, retire_deallocs), (0, 0));
    assert!(state.delay_gc_queue.as_ref().is_some_and(|q| !q.is_empty()));
    state.drain_gc_queues();
    assert!(state.delay_gc_queue.as_ref().is_some_and(|q| q.is_empty()));
}

#[test]
fn test_update_automation_zero_rt_dealloc_selective_rebuild_spawn_gc_and_ipc_commands() {
    let _lock = lock_and_clear_pool();

    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = false;
    state.realtime_safety_checks = true;

    let synth_id = NodeId::new();
    let synth = SynthNode::new(8);
    state.handle_command(AudioCommand::SpawnNode(synth_id, Box::new(synth)));

    let tone_id = NodeId::new();
    let flush_counter = Arc::new(AtomicU32::new(0));
    let mut tone_node = DynamicLatencyToneNode::new(Arc::new(AtomicU32::new(0)), 440.0, 0.25);
    tone_node.flush_count = Arc::clone(&flush_counter);
    state.handle_command(AudioCommand::SpawnNode(tone_id, Box::new(tone_node)));
    state.handle_command(AudioCommand::SetMasterOutput(Some(synth_id)));
    state.handle_command(AudioCommand::ForceRebuild);

    // 1. Seed initial automation curve on (synth_id, "cutoff").
    let make_curve = |target: NodeId, param: &'static str, v0: f32, v1: f32| AutomationCurve {
        node_target: target,
        target_param: ParameterId::Custom(param.into()),
        lane: AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: 0.0,
                    value: v0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 4.0,
                    value: v1,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: None,
            loop_end_idx: None,
        },
    };

    assert!(
        state.handle_command(AudioCommand::UpdateAutomation(vec![make_curve(
            synth_id, "cutoff", 500.0, 2000.0,
        )]))
    );
    state.drain_gc_queues();

    let rx = EmptyCmdReceiver;
    let mut out = vec![0.0_f32; 256 * 2];
    for _ in 0..4 {
        state.process(&mut out, None, &rx);
    }

    // 2. Same-target breakpoint edit -> rebuild == false, 0 RT allocs, 0 RT deallocs!
    let updated_same_target = vec![make_curve(synth_id, "cutoff", 900.0, 3500.0)];
    let rt_guard = tonband::safety::RealTimeGuard::new();
    let alloc_guard = AllocGuard::start();
    let rebuild_same = state.handle_command(AudioCommand::UpdateAutomation(updated_same_target));
    let (auto_allocs, auto_deallocs) = AllocGuard::counts();
    drop(alloc_guard);
    drop(rt_guard);

    assert!(!rebuild_same, "Same-target edit must NOT trigger rebuild");
    assert_eq!((auto_allocs, auto_deallocs), (0, 0));
    assert!(
        state
            .automation_gc_queue
            .as_ref()
            .is_some_and(|q| !q.is_empty())
    );
    state.drain_gc_queues();

    // 3. Different-target automation edit -> rebuild == true.
    assert!(
        state.handle_command(AudioCommand::UpdateAutomation(vec![make_curve(
            synth_id, "gain", 0.2, 0.8,
        )]))
    );
    state.drain_gc_queues();

    // 4. Test handle_spawn_node GC overflow safety (no GraphNode::drop on RT when node_gc_queue is full).
    let tiny_node_gc = Arc::new(crossbeam_queue::ArrayQueue::new(1));
    state.node_gc_queue = Some(Arc::clone(&tiny_node_gc));
    let filler_dropped = Arc::new(AtomicBool::new(false));
    let old_dropped = Arc::new(AtomicBool::new(false));
    let new_dropped = Arc::new(AtomicBool::new(false));
    let drop_target_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        drop_target_id,
        Box::new(DropTrackNode {
            name: "OldNode",
            dropped: Arc::clone(&old_dropped),
        }),
    ));
    assert!(
        tiny_node_gc
            .push(Box::new(DropTrackNode {
                name: "FillerNode",
                dropped: Arc::clone(&filler_dropped),
            }) as Box<dyn GraphNode>)
            .is_ok()
    );
    let rt_guard_spawn = tonband::safety::RealTimeGuard::new();
    state.handle_command(AudioCommand::SpawnNode(
        drop_target_id,
        Box::new(DropTrackNode {
            name: "NewNode",
            dropped: Arc::clone(&new_dropped),
        }),
    ));
    drop(rt_guard_spawn);
    assert!(
        !filler_dropped.load(Ordering::Acquire)
            && !old_dropped.load(Ordering::Acquire)
            && !new_dropped.load(Ordering::Acquire),
        "handle_spawn_node must never drop evicted or displaced GraphNode on RT"
    );

    // 5. Exhaustive IpcCommand wiring via ipc_command_queue.
    let ipc_cmd_q = Arc::new(crossbeam_queue::ArrayQueue::new(32));
    let ipc_status_q = Arc::new(crossbeam_queue::ArrayQueue::new(32));
    state = state.with_ipc_queues(ipc_status_q, Arc::clone(&ipc_cmd_q));

    let tone_dense = state.node_id_to_dense[&tone_id] as u32;
    for cmd in [
        IpcCommand::SetParam {
            node_id: tone_dense,
            param_idx: 0,
            value: 0.42,
        },
        IpcCommand::BeginGesture {
            node_id: tone_dense,
            param_idx: 2,
        },
        IpcCommand::SetPlaying(true),
        IpcCommand::SetTempo(142.5),
        IpcCommand::NoteOn {
            timing: 0,
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
        IpcCommand::Flush,
    ] {
        assert!(ipc_cmd_q.push(cmd).is_ok());
    }

    state.process(&mut out, None, &rx);
    assert!(state.transport.playing);
    assert!((state.transport.bpm - 142.5).abs() < 1e-4);
    assert!(state.parameter_overrides[tone_dense as usize][2]);
    assert_eq!(
        state.nodes[tone_dense as usize]
            .as_ref()
            .and_then(|n| n.get_parameter_fast(0)),
        Some(0.42)
    );

    let mut peak_on = 0.0_f32;
    for _ in 0..8 {
        state.process(&mut out, None, &rx);
        for &s in &out {
            peak_on = peak_on.max(s.abs());
        }
    }
    assert!(
        peak_on > 0.01,
        "IpcCommand::NoteOn must trigger audible SynthNode output, got {peak_on}"
    );

    for cmd in [
        IpcCommand::NoteOff {
            timing: 0,
            channel: 0,
            note: 60,
        },
        IpcCommand::EndGesture {
            node_id: tone_dense,
            param_idx: 2,
        },
        IpcCommand::SetPlaying(false),
    ] {
        assert!(ipc_cmd_q.push(cmd).is_ok());
    }
    state.process(&mut out, None, &rx);
    assert!(!state.transport.playing);
    assert!(!state.parameter_overrides[tone_dense as usize][2]);
}

#[test]
fn test_triple_buffer_telemetry_audible_playhead_post_stop_decay_and_status_priority() {
    const SR: f64 = 48_000.0;
    const BLOCK_FRAMES: usize = 256;
    const OUTPUT_LATENCY: u64 = 512;

    let _lock = lock_and_clear_pool();

    // Verify StatusDeliveryPriority classification across BestEffort and Guaranteed variants.
    let priority_cases = [
        (
            StatusUpdate::MasterPeak(0.5),
            StatusDeliveryPriority::BestEffort,
        ),
        (
            StatusUpdate::TransportPosition {
                current_step: 0,
                position_samples: 0,
                position_beats: 0.0,
                bpm: 120.0,
                playing: true,
                loop_enabled: false,
                loop_start: 0.0,
                loop_end: 4.0,
            },
            StatusDeliveryPriority::BestEffort,
        ),
        (
            StatusUpdate::HardwareLatency {
                node_id: NodeId::new(),
                latency_samples: 128,
            },
            StatusDeliveryPriority::Guaranteed,
        ),
        (
            StatusUpdate::UncompensatedLatency {
                node_id: NodeId::new(),
                uncompensated_samples: 64,
            },
            StatusDeliveryPriority::Guaranteed,
        ),
        (
            StatusUpdate::RecordingFinished { target_pad: 0 },
            StatusDeliveryPriority::Guaranteed,
        ),
        (
            StatusUpdate::StreamStall(true),
            StatusDeliveryPriority::Guaranteed,
        ),
    ];
    for (update, expected) in priority_cases {
        assert_eq!(update.delivery_priority(), expected);
    }

    let mut state = AudioThreadState::new(2, SR);
    state.parallel_enabled = false;
    state.realtime_safety_checks = true;
    state.set_output_latency_frames(OUTPUT_LATENCY);

    let status_queue = Arc::new(StatusQueue::with_capacity(256));
    state.status_queue = Some(Arc::clone(&status_queue));

    let mut meter_rx = state
        .take_meter_snapshot_consumer()
        .expect("meter snapshot consumer");
    let mut transport_rx = state
        .take_transport_snapshot_consumer()
        .expect("transport snapshot consumer");
    let mut mod_rx = state
        .take_modulation_snapshot_consumer()
        .expect("modulation snapshot consumer");
    // Second take must return None (single consumer ownership).
    assert!(state.take_meter_snapshot_consumer().is_none());

    let osc_id = NodeId::new();
    let amp_id = NodeId::new();
    let mut osc = OscillatorNode::default();
    osc.freq = 440.0;
    let mut amp = AmplifierNode::default();
    amp.set_parameter("gain", DataValue::Control(0.5));
    state.handle_command(AudioCommand::SpawnNode(osc_id, Box::new(osc)));
    state.handle_command(AudioCommand::SpawnNode(amp_id, Box::new(amp)));
    state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![wire(osc_id, 0, amp_id, 0)],
        execution_order: vec![
            vec![tonband::graph::ExecutionUnit::Node(osc_id)],
            vec![tonband::graph::ExecutionUnit::Node(amp_id)],
        ],
        definitions: vec![],
        modulations: vec![],
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(amp_id)));
    state.handle_command(AudioCommand::SetTransportPlaying(true));
    state.handle_command(AudioCommand::ForceRebuild);

    // Wire one real modulation route on a secondary node so Oscillator->Amplifier stays pure 440 Hz.
    let mod_node_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        mod_node_id,
        Box::new(DynamicLatencyToneNode::new(
            Arc::new(AtomicU32::new(0)),
            220.0,
            0.25,
        )),
    ));
    let mod_dense = state.node_id_to_dense[&mod_node_id];
    assert_eq!(state.bind_modulation_target(mod_dense, "gain", 0.2, 0.8), 0);
    state.modulation_macros[0] = 0.5;
    state.modulation_matrix.set_route(ModRoute {
        source: ModSourceId::Macro(0),
        target: ModTargetId {
            node_id: 0,
            param_index: 0,
        },
        amount: 0.4,
        is_bipolar: false,
        is_active: true,
    });

    let rx = EmptyCmdReceiver;
    let mut out = vec![0.0_f32; BLOCK_FRAMES * 2];

    // Warm up 2 blocks to fill buffer pool, then run 18 blocks (total 20 blocks = 5120 frames > 4096 FFT).
    for _ in 0..2 {
        state.process(&mut out, None, &rx);
    }

    let _pool_guard = PoolExpansionGuard::disable();
    state.pool.sync_expansion_policy_from_global();
    let alloc_guard = AllocGuard::start();
    for _ in 0..18 {
        state.process(&mut out, None, &rx);
    }
    let (rt_allocs, rt_deallocs) = AllocGuard::counts();
    drop(alloc_guard);

    assert_eq!(
        rt_allocs, 0,
        "TripleBuffer telemetry + FFT + LUFS publish must allocate 0 bytes on RT, got {rt_allocs}"
    );
    assert_eq!(
        rt_deallocs, 0,
        "TripleBuffer telemetry publish must deallocate 0 bytes on RT, got {rt_deallocs}"
    );

    // Verify MeterTelemetrySnapshot carries real peak, RMS, LUFS, and 440 Hz FFT bin.
    assert!(meter_rx.refresh());
    let playing_meter = meter_rx.read_buffer().clone();
    assert!(!playing_meter.decaying_after_stop);
    assert!(
        playing_meter.frame.peak_db > -20.0,
        "Expected active peak_db > -20 dBFS, got {}",
        playing_meter.frame.peak_db
    );
    assert!(playing_meter.frame.rms_db > -25.0);
    assert!(playing_meter.frame.momentary_lufs > TELEMETRY_LUFS_FLOOR);
    let expected_440_bin = frequency_to_spectrum_bin(440.0);
    let (dom_bin, dom_db) = playing_meter.frame.dominant_spectrum_bin();
    assert!(
        dom_bin.abs_diff(expected_440_bin) <= 1 && dom_db > -30.0,
        "Expected 440 Hz dominant FFT bin near {expected_440_bin}, got bin {dom_bin} ({dom_db} dB)"
    );

    // Verify TransportSnapshot audible_sample = render_sample.saturating_sub(output_latency_frames).
    assert!(transport_rx.refresh());
    let transport_snap = *transport_rx.read_buffer();
    assert!(transport_snap.playing);
    assert_eq!(transport_snap.render_sample, (20 * BLOCK_FRAMES) as u64);
    assert_eq!(transport_snap.output_latency_frames, OUTPUT_LATENCY);
    assert_eq!(
        transport_snap.audible_sample,
        transport_snap.render_sample.saturating_sub(OUTPUT_LATENCY)
    );
    assert!(transport_snap.bar_beat > 0.0);

    // Verify ModulationTelemetrySnapshot.
    assert!(mod_rx.refresh());
    let mod_snap = mod_rx.read_buffer();
    assert_eq!(mod_snap.active_entries().len(), 1);
    assert!(mod_snap.active_entries()[0].current_value > 0.5);

    // Verify BestEffort StatusQueue throttling when triple-buffer consumer is attached.
    let mut peak_updates = 0usize;
    while let Some(status) = status_queue.try_receive() {
        if matches!(status, StatusUpdate::MasterPeak(_)) {
            peak_updates += 1;
        }
    }
    assert!(
        peak_updates < 10,
        "Expected BestEffort MasterPeak throttling (< 10 pushes across 20 blocks), got {peak_updates}"
    );

    // Stop playback (transport stopped + master amp muted so live audio drops to silence)
    // and verify smooth 1-second linear post-stop meter decay instead of instant snap to -120 dBFS.
    state.handle_command(AudioCommand::SetTransportPlaying(false));
    state.handle_command(AudioCommand::SetGain(amp_id, 0.0));
    let pre_stop_peak_db = playing_meter.frame.peak_db;

    // 0.25 s of stopped blocks (12,000 samples ≈ 47 blocks of 256).
    for _ in 0..47 {
        state.process(&mut out, None, &rx);
    }
    assert!(meter_rx.refresh());
    let decay_25 = meter_rx.read_buffer().clone();
    assert!(
        decay_25.decaying_after_stop,
        "Meters should be decaying at 0.25 s post-stop"
    );
    assert!(
        decay_25.frame.peak_db < pre_stop_peak_db
            && decay_25.frame.peak_db > TELEMETRY_SILENCE_FLOOR_DB,
        "0.25 s decay peak ({}) must sit strictly between pre-stop ({pre_stop_peak_db}) and silence floor",
        decay_25.frame.peak_db
    );

    // 0.50 s of stopped blocks (additional 47 blocks -> 24,064 samples ≈ 0.501 s -> ~ -6 dB below pre-stop).
    for _ in 0..47 {
        state.process(&mut out, None, &rx);
    }
    assert!(meter_rx.refresh());
    let decay_50 = meter_rx.read_buffer().clone();
    assert!(decay_50.decaying_after_stop);
    assert!(
        decay_50.frame.peak_db < decay_25.frame.peak_db,
        "0.50 s decay peak ({}) must be strictly below 0.25 s peak ({})",
        decay_50.frame.peak_db,
        decay_25.frame.peak_db
    );
    let expected_half_drop = linear_to_dbfs(0.5);
    let actual_drop = decay_50.frame.peak_db - pre_stop_peak_db;
    assert!(
        (actual_drop - expected_half_drop).abs() < 1.0,
        "Expected ~{expected_half_drop:.2} dB drop at 0.5 s linear decay, got {actual_drop:.2} dB"
    );

    // Finish remaining 0.50 s (> 48,000 total stopped samples) -> settled at silence floor.
    for _ in 0..100 {
        state.process(&mut out, None, &rx);
    }
    assert!(meter_rx.refresh());
    let decay_done = meter_rx.read_buffer().clone();
    assert!(
        !decay_done.decaying_after_stop,
        "Post-stop decay must finish after 1.0 s"
    );
    assert_eq!(decay_done.frame.peak_db, TELEMETRY_SILENCE_FLOOR_DB);
    assert_eq!(decay_done.frame.rms_db, TELEMETRY_SILENCE_FLOOR_DB);
}

#[test]
fn test_cycle_trace_instrumentation_captures_real_audio_thread_state_process_cycles() {
    let _lock = lock_and_clear_pool();
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.parallel_enabled = false;
    state.realtime_safety_checks = true;

    let osc_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        osc_id,
        Box::new(OscillatorNode::default()),
    ));
    state.handle_command(AudioCommand::SetMasterOutput(Some(osc_id)));
    state.handle_command(AudioCommand::ForceRebuild);

    let mut out = vec![0.0_f32; 256 * 2];
    run_blocks(&mut state, &mut out, 2);

    cycle_trace::set_enabled_for_test(true);
    cycle_trace::reset();

    let _pool_guard = PoolExpansionGuard::disable();
    state.pool.sync_expansion_policy_from_global();
    let ((), allocs, deallocs) = measure_rt(&mut state, |s| run_blocks(s, &mut out, 8));
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "cycle_trace in process() must be 0 alloc/dealloc"
    );

    let snap = cycle_trace::snapshot_histograms();
    assert_eq!(
        (
            snap.total_cycles,
            snap.total_callback.samples,
            snap.dsp_graph.samples
        ),
        (8, 8, 8)
    );
    assert!(snap.total_callback.max_ns > 0 && snap.dsp_graph.max_ns > 0);

    let slot = cycle_trace::slot_snapshot(8).expect("cycle 8 slot must exist");
    for idx in 0..TRACE_POINT_COUNT {
        assert!(slot.points_ns[idx] > 0, "TracePoint {idx} must be stamped");
        if idx > 0 {
            assert!(slot.points_ns[idx] >= slot.points_ns[idx - 1]);
        }
    }

    cycle_trace::set_enabled_for_test(false);
    cycle_trace::reset();
}

#[cfg(feature = "realtime-cpal")]
#[test]
fn test_realtime_driver_exposes_triple_buffer_consumers_and_audible_latency() {
    use tonband::{RealtimeAudioConfig, RealtimeAudioDriver};

    let config = RealtimeAudioConfig {
        sample_rate: 48_000,
        buffer_size: 256,
        device_name: None,
        ..RealtimeAudioConfig::default()
    };
    let mut driver = RealtimeAudioDriver::new_headless(config);
    driver.set_output_latency_frames(512);
    assert_eq!(driver.output_latency_frames(), 512);

    assert!(driver.play().is_ok());

    let mut observed_transport = None;
    let mut observed_meter = None;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(10));
        if let Some(t) = driver.latest_transport_snapshot()
            && t.render_sample > 512
        {
            observed_transport = Some(t);
        }
        if let Some(m) = driver.latest_meter_snapshot() {
            observed_meter = Some(m);
        }
        if observed_transport.is_some() && observed_meter.is_some() {
            break;
        }
    }

    let transport = observed_transport.expect("headless driver must publish TransportSnapshot");
    assert!(transport.playing);
    assert_eq!(transport.output_latency_frames, 512);
    assert_eq!(
        transport.audible_sample,
        transport.render_sample.saturating_sub(512)
    );
    assert!(
        observed_meter.is_some(),
        "headless driver must publish MeterTelemetrySnapshot"
    );

    driver.shutdown();
}
