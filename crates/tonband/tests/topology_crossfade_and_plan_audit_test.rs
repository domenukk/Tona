//! Gate R regression suite for topology crossfade, off-RT plan swap, lazy buffer gain/silence,
//! non-panicking `DataValue` pool fallback, and subsystem/shadow reachability invariants.

use std::{
    cell::RefCell,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
};

use tonband::{
    AudioBufferPool, AudioCommand, CompiledTopologyPlan, DataBatch, DataValue, GraphNode, NodeId,
    ProcessContext, RenderSubsystemMask, TopologyBuildInput,
    commands::RenderWire,
    engine::{AudioThreadState, CommandReceiver},
    fast_math::sincos_exact_f32,
    graph::{
        DataType, ExecutionUnit, NodeDefinition, NodeSubsystemRole, PolarityMode, PortDefinition,
        PortType, ScalingCurve, patch::ModulationBinding,
    },
    plan_builder::compile_topology_plan,
    track::TrackInputRouting,
};

const TEST_SAMPLE_RATE_HZ: f64 = 48_000.0;
const TEST_CHANNELS: usize = 2;
const TEST_BLOCK_FRAMES: usize = 64;
const TEST_BLOCK_SAMPLES: usize = TEST_BLOCK_FRAMES * TEST_CHANNELS;
const PREWARM_BUFFER_COUNT: usize = 128;
const CROSSFADE_SAMPLES_AT_48K: usize = 240;
const CROSSFADE_MIDPOINT_STEP: usize = 120;
const CROSSFADE_MIDPOINT_ALPHA: f32 = 0.5;
const SAMPLE_TOLERANCE: f32 = 1.0e-4;
const OVERSIZED_DATA_BATCH_CAP: usize = 512;
const SMALL_DATA_BATCH_CAP: usize = 8;
const MAX_POOL_DRAIN_ITERS: usize = 131_072;
const TRACK_ONE_ID: usize = 1;
const PRIMARY_PORT: usize = 0;
const PLAN_GEN_INITIAL: u64 = 1;
const PLAN_GEN_SWAPPED: u64 = 2;

const AMP_GEN_A: f32 = 0.4;
const AMP_GEN_B: f32 = 0.8;
const AMP_GEN_C: f32 = -0.6;
const RAW_UNIT_SAMPLE: f32 = 1.0;
const LAZY_GAIN_OLD: f32 = 0.2;
const LAZY_GAIN_NEW: f32 = 0.4;
const LAZY_GAIN_HALF: f32 = 0.5;
const LAZY_GAIN_QUARTER: f32 = 0.25;
const LAZY_GAIN_SIXTY_PCT: f32 = 0.6;
const LAZY_GAIN_THIRTY_PCT: f32 = 0.3;
const UNZEROED_POISON_SAMPLE: f32 = 0.95;
const UNZEROED_MASTER_POISON: f32 = 0.85;
const SILENT_SAMPLE: f32 = 0.0;
const MOD_DEPTH_HALF: f32 = 0.5;

static TEST_SERIAL_LOCK: Mutex<()> = Mutex::new(());

fn acquire_test_lock() -> MutexGuard<'static, ()> {
    match TEST_SERIAL_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[derive(Debug)]
struct CommandQueueRx {
    cmds: RefCell<Vec<AudioCommand>>,
}

impl CommandQueueRx {
    const fn new(cmds: Vec<AudioCommand>) -> Self {
        Self {
            cmds: RefCell::new(cmds),
        }
    }

    fn push(&self, cmd: AudioCommand) {
        self.cmds.borrow_mut().push(cmd);
    }
}

impl CommandReceiver for CommandQueueRx {
    fn try_receive(&self) -> Option<AudioCommand> {
        let mut queue = self.cmds.borrow_mut();
        if queue.is_empty() {
            None
        } else {
            Some(queue.remove(0))
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum BufferEmitMode {
    NormalConst { raw_sample: f32, lazy_gain: f32 },
    PureSilentFromPool,
    UnzeroedSilent { poison_sample: f32 },
}

/// Deterministic generator emitting constant samples, lazy gain, or unzeroed silent buffers.
#[derive(Debug)]
struct AuditSourceNode {
    name: &'static str,
    mode: BufferEmitMode,
    calls: Option<Arc<AtomicUsize>>,
}

impl AuditSourceNode {
    const fn constant(name: &'static str, sample: f32) -> Self {
        Self {
            name,
            mode: BufferEmitMode::NormalConst {
                raw_sample: sample,
                lazy_gain: 1.0,
            },
            calls: None,
        }
    }

    const fn lazy_gain(name: &'static str, raw_sample: f32, lazy_gain: f32) -> Self {
        Self {
            name,
            mode: BufferEmitMode::NormalConst {
                raw_sample,
                lazy_gain,
            },
            calls: None,
        }
    }

    const fn silent_pool(name: &'static str) -> Self {
        Self {
            name,
            mode: BufferEmitMode::PureSilentFromPool,
            calls: None,
        }
    }

    const fn unzeroed_silent(name: &'static str, poison_sample: f32) -> Self {
        Self {
            name,
            mode: BufferEmitMode::UnzeroedSilent { poison_sample },
            calls: None,
        }
    }

    fn with_counter(mut self, calls: Arc<AtomicUsize>) -> Self {
        self.calls = Some(calls);
        self
    }
}

impl GraphNode for AuditSourceNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from(self.name),
            inputs: Vec::new(),
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Optional,
                "Audio out",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn subsystem_role(&self) -> NodeSubsystemRole {
        NodeSubsystemRole::PureProcessor
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) -> DataBatch {
        if let Some(ref counter) = self.calls {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        let channels = context.channels.max(1);
        let mut buf = pool.get_audio_buffer(frames, channels);
        match self.mode {
            BufferEmitMode::NormalConst {
                raw_sample,
                lazy_gain,
            } => {
                buf.as_raw_mut().fill(raw_sample);
                buf.set_gain(lazy_gain);
            }
            BufferEmitMode::PureSilentFromPool => {}
            BufferEmitMode::UnzeroedSilent { poison_sample } => {
                buf.as_raw_mut().fill(poison_sample);
                buf.silent = true;
            }
        }
        inputs.return_to_pool(pool);
        let mut out = DataBatch::with_capacity_and_pool(1, pool);
        out.push_with_pool(DataValue::Audio(buf), pool);
        out
    }
}

/// Passthrough processor that bakes incoming `AudioBuffer` gain and respects `is_silent()`.
#[derive(Debug)]
struct AuditPassthroughNode {
    name: &'static str,
    calls: Option<Arc<AtomicUsize>>,
}

impl AuditPassthroughNode {
    const fn new(name: &'static str) -> Self {
        Self { name, calls: None }
    }

    fn with_counter(mut self, calls: Arc<AtomicUsize>) -> Self {
        self.calls = Some(calls);
        self
    }
}

impl GraphNode for AuditPassthroughNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from(self.name),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Optional,
                "Audio in",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Optional,
                "Audio out",
            )],
        }
    }

    fn subsystem_role(&self) -> NodeSubsystemRole {
        NodeSubsystemRole::PureProcessor
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) -> DataBatch {
        if let Some(ref counter) = self.calls {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        let channels = context.channels.max(1);
        let mut out_buf = pool.get_audio_buffer(frames, channels);
        if let Some(DataValue::Audio(in_buf)) = inputs.get_mut(PRIMARY_PORT)
            && !in_buf.is_silent()
        {
            in_buf.bake_gain();
            let in_ch = in_buf.channels().max(1);
            let in_raw = in_buf.as_raw();
            let out_raw = out_buf.as_raw_mut();
            for f in 0..frames {
                for c in 0..channels {
                    let ic = c.min(in_ch - 1);
                    let sample = in_raw.get(f * in_ch + ic).copied().unwrap_or(SILENT_SAMPLE);
                    out_raw[f * channels + c] = sample;
                }
            }
        }
        inputs.return_to_pool(pool);
        let mut out = DataBatch::with_capacity_and_pool(1, pool);
        out.push_with_pool(DataValue::Audio(out_buf), pool);
        out
    }
}

const fn wire_audio(source: NodeId, target: NodeId) -> RenderWire {
    RenderWire {
        source,
        source_port: PRIMARY_PORT,
        target,
        target_port: PRIMARY_PORT,
        feedback: false,
    }
}

fn render_wires_eq(lhs: &[RenderWire], rhs: &[RenderWire]) -> bool {
    lhs.len() == rhs.len()
        && lhs.iter().zip(rhs.iter()).all(|(a, b)| {
            a.source == b.source
                && a.source_port == b.source_port
                && a.target == b.target
                && a.target_port == b.target_port
                && a.feedback == b.feedback
        })
}

fn update_topology_cmd(
    wires: Vec<RenderWire>,
    ordered_nodes: &[NodeId],
    defs: &[(NodeId, NodeDefinition)],
    modulations: Vec<ModulationBinding>,
) -> AudioCommand {
    let execution_order = ordered_nodes
        .iter()
        .copied()
        .map(|id| vec![ExecutionUnit::Node(id)])
        .collect();
    AudioCommand::UpdateTopology {
        wires,
        execution_order,
        definitions: defs.to_vec(),
        modulations,
    }
}

fn compile_plan_for_wires(
    state: &AudioThreadState,
    plan_generation: u64,
    wires: Vec<RenderWire>,
    master_id: NodeId,
) -> CompiledTopologyPlan {
    let mut input: TopologyBuildInput = state.snapshot_topology_build_input(plan_generation);
    input.wires = wires;
    input.master_output_node = state.node_id_to_dense.get(&master_id).copied();
    compile_topology_plan(&input).expect("compile_topology_plan should succeed")
}

fn new_test_state() -> AudioThreadState {
    let mut state = AudioThreadState::new(TEST_CHANNELS, TEST_SAMPLE_RATE_HZ);
    state.pool.ensure_warm(PREWARM_BUFFER_COUNT);
    state.realtime_safety_checks = false;
    state
}

fn run_blocks(state: &mut AudioThreadState, out: &mut [f32], rx: &CommandQueueRx, count: usize) {
    for _ in 0..count {
        state.process(out, None, rx);
    }
}

#[test]
fn test_apply_compiled_plan_clears_stale_port_crossfade_and_updates_committed_wires() {
    let _lock_guard = acquire_test_lock();
    let mut state = new_test_state();

    let gen_a = NodeId::new();
    let gen_b = NodeId::new();
    let gen_c = NodeId::new();
    let fx_old = NodeId::new();
    let master_a = NodeId::new();

    let n_gen_a = Box::new(AuditSourceNode::constant("GenA", AMP_GEN_A));
    let n_gen_b = Box::new(AuditSourceNode::constant("GenB", AMP_GEN_B));
    let n_gen_c = Box::new(AuditSourceNode::constant("GenC", AMP_GEN_C));
    let n_fx_old = Box::new(AuditPassthroughNode::new("FxOld"));
    let n_master_a = Box::new(AuditPassthroughNode::new("MasterA"));

    let defs = vec![
        (gen_a, n_gen_a.definition()),
        (gen_b, n_gen_b.definition()),
        (gen_c, n_gen_c.definition()),
        (fx_old, n_fx_old.definition()),
        (master_a, n_master_a.definition()),
    ];
    let all_ids = [gen_a, gen_b, gen_c, fx_old, master_a];

    let rx = CommandQueueRx::new(vec![
        AudioCommand::SpawnNode(gen_a, n_gen_a),
        AudioCommand::SpawnNode(gen_b, n_gen_b),
        AudioCommand::SpawnNode(gen_c, n_gen_c),
        AudioCommand::SpawnNode(fx_old, n_fx_old),
        AudioCommand::SpawnNode(master_a, n_master_a),
        AudioCommand::SetMasterOutput(Some(master_a)),
        update_topology_cmd(
            vec![wire_audio(gen_a, fx_old), wire_audio(fx_old, master_a)],
            &all_ids,
            &defs,
            Vec::new(),
        ),
    ]);

    let mut out = [SILENT_SAMPLE; TEST_BLOCK_SAMPLES];
    state.process(&mut out, None, &rx);
    assert!((out[0] - AMP_GEN_A).abs() < SAMPLE_TOLERANCE);

    rx.push(update_topology_cmd(
        vec![wire_audio(gen_b, master_a)],
        &all_ids,
        &defs,
        Vec::new(),
    ));
    state.process(&mut out, None, &rx);
    assert_ne!(state.active_port_crossfades.len(), 0);
    assert_ne!(state.shadow_crossfade_wires.len(), 0);
    assert_eq!(state.topology_crossfade_pos, TEST_BLOCK_FRAMES);
    assert_eq!(
        state.topology_crossfade_total_samples,
        CROSSFADE_SAMPLES_AT_48K
    );

    let plan_wires = vec![wire_audio(gen_c, master_a)];
    let plan = compile_plan_for_wires(&state, PLAN_GEN_INITIAL, plan_wires.clone(), master_a);
    state.drain_gc_queues();
    state.apply_compiled_plan(Box::new(plan));

    assert_eq!(state.active_port_crossfades.len(), 0);
    assert_eq!(state.pending_port_crossfades.len(), 0);
    assert_eq!(state.pending_port_fade_ins.len(), 0);
    assert_eq!(state.shadow_crossfade_wires.len(), 0);
    assert_eq!(state.active_master_crossfade_old_buf, None);
    assert_eq!(state.topology_crossfade_pos, 0);
    assert_eq!(state.topology_crossfade_total_samples, 0);
    assert!(render_wires_eq(
        &state.committed_topology_wires,
        &plan_wires
    ));
    assert!(state.plan_gc_queue.as_ref().is_some_and(|q| !q.is_empty()));
    state.drain_gc_queues();

    state.process(&mut out, None, &rx);
    assert!((out[0] - AMP_GEN_C).abs() < SAMPLE_TOLERANCE);
}

#[test]
fn test_apply_compiled_plan_clears_stale_master_crossfade() {
    let _lock_guard = acquire_test_lock();
    let mut state = new_test_state();

    let gen_a = NodeId::new();
    let gen_b = NodeId::new();
    let gen_c = NodeId::new();
    let master_a = NodeId::new();
    let master_b = NodeId::new();

    let n_gen_a = Box::new(AuditSourceNode::constant("GenA", AMP_GEN_A));
    let n_gen_b = Box::new(AuditSourceNode::constant("GenB", AMP_GEN_B));
    let n_gen_c = Box::new(AuditSourceNode::constant("GenC", AMP_GEN_C));
    let n_master_a = Box::new(AuditPassthroughNode::new("MasterA"));
    let n_master_b = Box::new(AuditPassthroughNode::new("MasterB"));

    let defs = vec![
        (gen_a, n_gen_a.definition()),
        (gen_b, n_gen_b.definition()),
        (gen_c, n_gen_c.definition()),
        (master_a, n_master_a.definition()),
        (master_b, n_master_b.definition()),
    ];
    let all_ids = [gen_a, gen_b, gen_c, master_a, master_b];

    let rx = CommandQueueRx::new(vec![
        AudioCommand::SpawnNode(gen_a, n_gen_a),
        AudioCommand::SpawnNode(gen_b, n_gen_b),
        AudioCommand::SpawnNode(gen_c, n_gen_c),
        AudioCommand::SpawnNode(master_a, n_master_a),
        AudioCommand::SpawnNode(master_b, n_master_b),
        AudioCommand::SetMasterOutput(Some(master_a)),
        update_topology_cmd(
            vec![wire_audio(gen_a, master_a), wire_audio(gen_b, master_b)],
            &all_ids,
            &defs,
            Vec::new(),
        ),
    ]);

    let mut out = [SILENT_SAMPLE; TEST_BLOCK_SAMPLES];
    run_blocks(&mut state, &mut out, &rx, 2);

    rx.push(AudioCommand::SetMasterOutput(Some(master_b)));
    state.process(&mut out, None, &rx);
    assert!(state.active_master_crossfade_old_buf.is_some());

    let second_plan_wires = vec![wire_audio(gen_c, master_b)];
    let second_plan = compile_plan_for_wires(
        &state,
        PLAN_GEN_SWAPPED,
        second_plan_wires.clone(),
        master_b,
    );
    state.apply_compiled_plan(Box::new(second_plan));
    assert_eq!(state.active_master_crossfade_old_buf, None);
    assert_eq!(state.topology_crossfade_pos, 0);
    assert_eq!(state.topology_crossfade_total_samples, 0);
    assert!(render_wires_eq(
        &state.committed_topology_wires,
        &second_plan_wires
    ));
    state.drain_gc_queues();
}

#[test]
fn test_port_crossfade_honors_lazy_gain_and_silent_buffers() {
    let _lock_guard = acquire_test_lock();
    let mut state = new_test_state();

    let old_lazy = NodeId::new();
    let new_lazy = NodeId::new();
    let silent_gen = NodeId::new();
    let poison_silent = NodeId::new();
    let master = NodeId::new();

    let n_old = Box::new(AuditSourceNode::lazy_gain(
        "OldLazy",
        RAW_UNIT_SAMPLE,
        LAZY_GAIN_OLD,
    ));
    let n_new = Box::new(AuditSourceNode::lazy_gain(
        "NewLazy",
        RAW_UNIT_SAMPLE,
        LAZY_GAIN_NEW,
    ));
    let n_silent = Box::new(AuditSourceNode::silent_pool("SilentGen"));
    let n_poison = Box::new(AuditSourceNode::unzeroed_silent(
        "PoisonSilent",
        UNZEROED_POISON_SAMPLE,
    ));
    let n_master = Box::new(AuditPassthroughNode::new("Master"));

    let defs = vec![
        (old_lazy, n_old.definition()),
        (new_lazy, n_new.definition()),
        (silent_gen, n_silent.definition()),
        (poison_silent, n_poison.definition()),
        (master, n_master.definition()),
    ];
    let all_ids = [old_lazy, new_lazy, silent_gen, poison_silent, master];

    let rx = CommandQueueRx::new(vec![
        AudioCommand::SpawnNode(old_lazy, n_old),
        AudioCommand::SpawnNode(new_lazy, n_new),
        AudioCommand::SpawnNode(silent_gen, n_silent),
        AudioCommand::SpawnNode(poison_silent, n_poison),
        AudioCommand::SpawnNode(master, n_master),
        AudioCommand::SetMasterOutput(Some(master)),
        update_topology_cmd(
            vec![wire_audio(old_lazy, master)],
            &all_ids,
            &defs,
            Vec::new(),
        ),
    ]);

    let mut out = [SILENT_SAMPLE; TEST_BLOCK_SAMPLES];
    state.process(&mut out, None, &rx);
    assert!((out[0] - LAZY_GAIN_OLD).abs() < SAMPLE_TOLERANCE);

    rx.push(update_topology_cmd(
        vec![wire_audio(new_lazy, master)],
        &all_ids,
        &defs,
        Vec::new(),
    ));
    state.process(&mut out, None, &rx);
    assert!((out[0] - LAZY_GAIN_OLD).abs() < SAMPLE_TOLERANCE);

    state.process(&mut out, None, &rx);
    let local_mid = CROSSFADE_MIDPOINT_STEP - TEST_BLOCK_FRAMES;
    let (s_mid, c_mid) = sincos_exact_f32(core::f32::consts::FRAC_PI_2 * CROSSFADE_MIDPOINT_ALPHA);
    let expected_mid = s_mid.mul_add(LAZY_GAIN_NEW, c_mid * LAZY_GAIN_OLD);
    assert!((out[local_mid * TEST_CHANNELS] - expected_mid).abs() < SAMPLE_TOLERANCE);

    run_blocks(&mut state, &mut out, &rx, 4);
    assert!((out[0] - LAZY_GAIN_NEW).abs() < SAMPLE_TOLERANCE);

    // Blend audible `new_lazy (0.4)` into initially silent `silent_gen` (`is_silent() == true`).
    rx.push(update_topology_cmd(
        vec![wire_audio(silent_gen, master)],
        &all_ids,
        &defs,
        Vec::new(),
    ));
    state.process(&mut out, None, &rx);
    assert!((out[0] - LAZY_GAIN_NEW).abs() < SAMPLE_TOLERANCE);
    run_blocks(&mut state, &mut out, &rx, 4);

    // Blend unzeroed `poison_silent` (`silent == true`, `raw == 0.95`) into `new_lazy (0.4)`.
    rx.push(update_topology_cmd(
        vec![wire_audio(poison_silent, master)],
        &all_ids,
        &defs,
        Vec::new(),
    ));
    run_blocks(&mut state, &mut out, &rx, 5);
    rx.push(update_topology_cmd(
        vec![wire_audio(new_lazy, master)],
        &all_ids,
        &defs,
        Vec::new(),
    ));
    state.process(&mut out, None, &rx);
    assert!(out[0].abs() < SAMPLE_TOLERANCE);
}

#[test]
fn test_master_output_and_master_crossfade_honor_lazy_gain_and_silent_flag() {
    let _lock_guard = acquire_test_lock();
    let mut state = new_test_state();

    let master_quarter = NodeId::new();
    let master_sixty = NodeId::new();
    let master_poison = NodeId::new();
    let master_thirty = NodeId::new();

    let n_quarter = Box::new(AuditSourceNode::lazy_gain(
        "MasterQuarter",
        RAW_UNIT_SAMPLE,
        LAZY_GAIN_QUARTER,
    ));
    let n_sixty = Box::new(AuditSourceNode::lazy_gain(
        "MasterSixty",
        RAW_UNIT_SAMPLE,
        LAZY_GAIN_SIXTY_PCT,
    ));
    let n_poison = Box::new(AuditSourceNode::unzeroed_silent(
        "MasterPoison",
        UNZEROED_MASTER_POISON,
    ));
    let n_thirty = Box::new(AuditSourceNode::lazy_gain(
        "MasterThirty",
        RAW_UNIT_SAMPLE,
        LAZY_GAIN_THIRTY_PCT,
    ));

    let defs = vec![
        (master_quarter, n_quarter.definition()),
        (master_sixty, n_sixty.definition()),
        (master_poison, n_poison.definition()),
        (master_thirty, n_thirty.definition()),
    ];
    let all_ids = [master_quarter, master_sixty, master_poison, master_thirty];

    let rx = CommandQueueRx::new(vec![
        AudioCommand::SpawnNode(master_quarter, n_quarter),
        AudioCommand::SpawnNode(master_sixty, n_sixty),
        AudioCommand::SpawnNode(master_poison, n_poison),
        AudioCommand::SpawnNode(master_thirty, n_thirty),
        AudioCommand::SetMasterOutput(Some(master_quarter)),
        update_topology_cmd(Vec::new(), &all_ids, &defs, Vec::new()),
    ]);

    let mut out = [SILENT_SAMPLE; TEST_BLOCK_SAMPLES];
    state.process(&mut out, None, &rx);
    assert!((out[0] - LAZY_GAIN_QUARTER).abs() < SAMPLE_TOLERANCE);

    rx.push(AudioCommand::SetMasterOutput(Some(master_sixty)));
    state.process(&mut out, None, &rx);
    assert!((out[0] - LAZY_GAIN_QUARTER).abs() < SAMPLE_TOLERANCE);

    state.process(&mut out, None, &rx);
    let local_mid = CROSSFADE_MIDPOINT_STEP - TEST_BLOCK_FRAMES;
    let (s_mid, c_mid) = sincos_exact_f32(core::f32::consts::FRAC_PI_2 * CROSSFADE_MIDPOINT_ALPHA);
    let expected_mid = s_mid.mul_add(LAZY_GAIN_SIXTY_PCT, c_mid * LAZY_GAIN_QUARTER);
    assert!((out[local_mid * TEST_CHANNELS] - expected_mid).abs() < SAMPLE_TOLERANCE);
    run_blocks(&mut state, &mut out, &rx, 4);

    rx.push(AudioCommand::SetMasterOutput(Some(master_poison)));
    run_blocks(&mut state, &mut out, &rx, 5);
    assert!(out[0].abs() < SAMPLE_TOLERANCE);

    rx.push(AudioCommand::SetMasterOutput(Some(master_thirty)));
    state.process(&mut out, None, &rx);
    assert!(out[0].abs() < SAMPLE_TOLERANCE);
}

#[test]
fn test_get_data_value_vec_never_panics_when_expansion_disabled() {
    let _lock_guard = acquire_test_lock();

    let mut pool = AudioBufferPool::new();
    pool.set_expansion_policy(false);
    assert_eq!(pool.exhaustion_count(), 0);

    let oversized_vec = pool.get_data_value_vec(OVERSIZED_DATA_BATCH_CAP);
    assert!(pool.exhaustion_count() >= 1);
    pool.return_data_value_vec(oversized_vec);

    let mut held_vecs = Vec::new();
    for _ in 0..MAX_POOL_DRAIN_ITERS {
        let v = pool.get_data_value_vec(SMALL_DATA_BATCH_CAP);
        if v.capacity() == 0 {
            break;
        }
        held_vecs.push(v);
    }
    let before_empty = pool.exhaustion_count();
    let fallback_empty = pool.get_data_value_vec(SMALL_DATA_BATCH_CAP);
    assert_eq!(fallback_empty.capacity(), 0);
    assert!(pool.exhaustion_count() > before_empty);

    pool.return_data_value_vec(fallback_empty);
    for v in held_vecs {
        pool.return_data_value_vec(v);
    }
}

#[test]
fn test_subsystem_pruning_keeps_outgoing_master_and_upstream_active_during_crossfade() {
    let _lock_guard = acquire_test_lock();
    let mut state = new_test_state();
    state.subsystem_mask = RenderSubsystemMask::HEADLESS_AUDIO_ONLY;

    let gen_old_calls = Arc::new(AtomicUsize::new(0));
    let master_old_calls = Arc::new(AtomicUsize::new(0));

    let gen_old = NodeId::new();
    let master_old = NodeId::new();
    let gen_new = NodeId::new();
    let master_new = NodeId::new();

    let n_gen_old = Box::new(
        AuditSourceNode::constant("GenOld", LAZY_GAIN_HALF)
            .with_counter(Arc::clone(&gen_old_calls)),
    );
    let n_master_old = Box::new(
        AuditPassthroughNode::new("MasterOld").with_counter(Arc::clone(&master_old_calls)),
    );
    let n_gen_new = Box::new(AuditSourceNode::constant("GenNew", LAZY_GAIN_OLD));
    let n_master_new = Box::new(AuditPassthroughNode::new("MasterNew"));

    let defs = vec![
        (gen_old, n_gen_old.definition()),
        (master_old, n_master_old.definition()),
        (gen_new, n_gen_new.definition()),
        (master_new, n_master_new.definition()),
    ];
    let all_ids = [gen_old, master_old, gen_new, master_new];

    let rx = CommandQueueRx::new(vec![
        AudioCommand::SpawnNode(gen_old, n_gen_old),
        AudioCommand::SpawnNode(master_old, n_master_old),
        AudioCommand::SpawnNode(gen_new, n_gen_new),
        AudioCommand::SpawnNode(master_new, n_master_new),
        AudioCommand::SetMasterOutput(Some(master_old)),
        update_topology_cmd(
            vec![
                wire_audio(gen_old, master_old),
                wire_audio(gen_new, master_new),
            ],
            &all_ids,
            &defs,
            Vec::new(),
        ),
    ]);

    let mut out = [SILENT_SAMPLE; TEST_BLOCK_SAMPLES];
    state.process(&mut out, None, &rx);
    assert!((out[0] - LAZY_GAIN_HALF).abs() < SAMPLE_TOLERANCE);

    let calls_before_switch = gen_old_calls.load(Ordering::Relaxed);
    let master_calls_before = master_old_calls.load(Ordering::Relaxed);

    rx.push(AudioCommand::SetMasterOutput(Some(master_new)));
    state.process(&mut out, None, &rx);

    assert!(gen_old_calls.load(Ordering::Relaxed) > calls_before_switch);
    assert!(master_old_calls.load(Ordering::Relaxed) > master_calls_before);
    assert!((out[0] - LAZY_GAIN_HALF).abs() < SAMPLE_TOLERANCE);
}

#[test]
fn test_crossfade_new_live_includes_implicit_wires() {
    let _lock_guard = acquire_test_lock();
    let mut state = new_test_state();

    let gen_stale = NodeId::new();
    let gen_direct = NodeId::new();
    let shared_bus = NodeId::new();
    let track_fx = NodeId::new();
    let master = NodeId::new();

    let n_stale = Box::new(AuditSourceNode::constant("GenStale", AMP_GEN_B));
    let n_direct = Box::new(AuditSourceNode::constant("GenDirect", AMP_GEN_A));
    let n_bus = Box::new(AuditPassthroughNode::new("SharedBus"));
    let n_track_fx = Box::new(AuditPassthroughNode::new("TrackFx"));
    let n_master = Box::new(AuditPassthroughNode::new("Master"));

    let defs = vec![
        (gen_stale, n_stale.definition()),
        (gen_direct, n_direct.definition()),
        (shared_bus, n_bus.definition()),
        (track_fx, n_track_fx.definition()),
        (master, n_master.definition()),
    ];
    let all_ids = [gen_stale, gen_direct, shared_bus, track_fx, master];

    let rx = CommandQueueRx::new(vec![
        AudioCommand::SpawnNode(gen_stale, n_stale),
        AudioCommand::SpawnNode(gen_direct, n_direct),
        AudioCommand::SpawnNode(shared_bus, n_bus),
        AudioCommand::SpawnNode(track_fx, n_track_fx),
        AudioCommand::SpawnNode(master, n_master),
        AudioCommand::SetMasterOutput(Some(master)),
        update_topology_cmd(
            vec![
                wire_audio(gen_stale, shared_bus),
                wire_audio(shared_bus, master),
            ],
            &all_ids,
            &defs,
            Vec::new(),
        ),
    ]);

    let mut out = [SILENT_SAMPLE; TEST_BLOCK_SAMPLES];
    state.process(&mut out, None, &rx);

    state.track_first_fx_nodes.insert(TRACK_ONE_ID, track_fx);
    state.track_output_nodes.insert(TRACK_ONE_ID, track_fx);
    state.node_to_track_id.insert(track_fx, TRACK_ONE_ID);
    state.track_input_routings.insert(
        TRACK_ONE_ID,
        TrackInputRouting::NodeOutput(shared_bus, PRIMARY_PORT),
    );

    rx.push(update_topology_cmd(
        vec![wire_audio(gen_direct, master)],
        &all_ids,
        &defs,
        Vec::new(),
    ));
    state.process(&mut out, None, &rx);

    assert_eq!(state.shadow_crossfade_wires.len(), 0);
}

#[test]
fn test_crossfade_new_live_includes_topology_modulations() {
    let _lock_guard = acquire_test_lock();
    let mut state = new_test_state();

    let gen_stale = NodeId::new();
    let gen_direct = NodeId::new();
    let mod_node = NodeId::new();
    let master = NodeId::new();

    let n_stale = Box::new(AuditSourceNode::constant("GenStale", AMP_GEN_B));
    let n_direct = Box::new(AuditSourceNode::constant("GenDirect", AMP_GEN_A));
    let n_mod = Box::new(AuditPassthroughNode::new("ModNode"));
    let n_master = Box::new(AuditPassthroughNode::new("Master"));

    let defs = vec![
        (gen_stale, n_stale.definition()),
        (gen_direct, n_direct.definition()),
        (mod_node, n_mod.definition()),
        (master, n_master.definition()),
    ];
    let all_ids = [gen_stale, gen_direct, mod_node, master];

    let rx = CommandQueueRx::new(vec![
        AudioCommand::SpawnNode(gen_stale, n_stale),
        AudioCommand::SpawnNode(gen_direct, n_direct),
        AudioCommand::SpawnNode(mod_node, n_mod),
        AudioCommand::SpawnNode(master, n_master),
        AudioCommand::SetMasterOutput(Some(master)),
        update_topology_cmd(
            vec![
                wire_audio(gen_stale, mod_node),
                wire_audio(mod_node, master),
            ],
            &all_ids,
            &defs,
            Vec::new(),
        ),
    ]);

    let mut out = [SILENT_SAMPLE; TEST_BLOCK_SAMPLES];
    state.process(&mut out, None, &rx);

    let mod_binding = ModulationBinding {
        source_node: mod_node,
        source_port: PRIMARY_PORT,
        target_node: master,
        target_port: PRIMARY_PORT,
        target_parameter: String::from("gain"),
        amount: MOD_DEPTH_HALF,
        curve: ScalingCurve::Linear,
        polarity: PolarityMode::Bipolar,
    };
    rx.push(update_topology_cmd(
        vec![wire_audio(gen_direct, master)],
        &all_ids,
        &defs,
        vec![mod_binding],
    ));
    state.process(&mut out, None, &rx);

    assert_eq!(state.shadow_crossfade_wires.len(), 0);
}
