#![cfg(all(
    feature = "all_modules",
    feature = "super-nodes",
    feature = "simd",
    feature = "std"
))]
//! `ML.70d3` Round-2 whole-`audio_engine` adversarial re-proof & remediation regression suite.
//! Verifies inline size (`<= 1,024 B`), `0` RT/worker heap allocs, `NaN`/`Inf`/denormal/port
//! resilience, universal `reset()` bit-exactness across `161+` modules, and 24-track PDC/budget.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    commands::{AudioCommand, RenderWire},
    data_model::{
        NoteEvent,
        arranger::{Clip, ClipData, WarpMode},
    },
    engine::CommandReceiver,
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AutomationBuffer, DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition,
        NodeId, ParameterDefinition, PolarityMode, ProcessContext, ScalingCurve, Transport,
        patch::ModulationBinding,
    },
    modules::{
        audio_in::AudioInNode,
        drum_machine::DrumMachineNode,
        master_bus::MasterBusNode,
        oversample::{OversampleFactor, OversampleMode, OversampleNode},
        sallen_key::SallenKeyNode,
        *,
    },
    offline_renderer::{OfflineCommandSender, OfflineRenderContext},
};

const MIN_EXPECTED_FACTORIES: usize = 161;
const MAX_INLINE_NODE_BYTES: usize = 1_024;
const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const STEREO: usize = 2;
const FRAMES: usize = 512;
const SUB_A: usize = 63;
const SUB_B: usize = 449;
const RESET_EPS: f32 = 1.0e-5;
const PARAM_EPS: f32 = 1.0e-4;
const MAX_DRUM_SR_SPREAD_DB: f32 = 1.0;
const SUBNORMAL_LEVEL: f32 = 1.0e-39;
const NORMAL_LOW_LEVEL: f32 = 1.0e-4;
const MIN_CPU_TIMING_US: f64 = 25.0;
const MAX_DENORMAL_RATIO: f64 = 2.0;
const GRAPH_RELEASE_BUDGET_US: f64 = 1_800.0;
const GRAPH_DEBUG_BUDGET_US: f64 = 30_000.0;
const PAR_SEQ_EPS: f32 = 1.0e-6;
const PDC_GHOST_EPS: f32 = 1.0e-5;
const PDC_ALIGNED_PEAK: f32 = 0.60;
const PDC_ALIGNED_TOL: f32 = 0.02;

struct WholeEngineTrackingAllocator;

static GLOBAL_TRACK_ACTIVE: AtomicBool = AtomicBool::new(false);
static GLOBAL_ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static GLOBAL_ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
static GLOBAL_DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static THREAD_ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static SUITE_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static THREAD_TRACK_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

#[inline]
fn record_alloc(size: usize) {
    if GLOBAL_TRACK_ACTIVE.load(Ordering::Relaxed) {
        GLOBAL_ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        GLOBAL_ALLOC_BYTES.fetch_add(size, Ordering::Relaxed);
    }
    if matches!(THREAD_TRACK_ACTIVE.try_with(Cell::get), Ok(true)) {
        THREAD_ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: Forwards all allocation requests directly to `std::alloc::System` while updating
// thread-scoped and process-wide atomic counters when tracking scopes are active.
unsafe impl GlobalAlloc for WholeEngineTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc(layout.size());
        // SAFETY: Forwards exact `layout` to `System::alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc(layout.size());
        // SAFETY: Forwards exact `layout` to `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_alloc(new_size);
        // SAFETY: Forwards exact arguments to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if GLOBAL_TRACK_ACTIVE.load(Ordering::Relaxed) {
            GLOBAL_DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards exact `ptr` and `layout` to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: WholeEngineTrackingAllocator = WholeEngineTrackingAllocator;

struct DisallowPoolExpansionGuard;
impl Drop for DisallowPoolExpansionGuard {
    fn drop(&mut self) {
        set_allow_pool_expansion(true);
    }
}

fn assert_zero_thread_allocs<T>(p: &mut Pool, name: &str, f: impl FnOnce(&mut Pool) -> T) -> T {
    set_allow_pool_expansion(false);
    p.set_expansion_policy(false);
    let guard = DisallowPoolExpansionGuard;
    THREAD_ALLOC_COUNT.store(0, Ordering::SeqCst);
    THREAD_TRACK_ACTIVE.with(|a| a.set(true));
    let out = f(p);
    THREAD_TRACK_ACTIVE.with(|a| a.set(false));
    drop(guard);
    p.set_expansion_policy(true);
    let n = THREAD_ALLOC_COUNT.load(Ordering::SeqCst);
    assert_eq!(n, 0, "RT alloc ({n}) on '{name}'");
    out
}

fn measure_process_allocs<T>(f: impl FnOnce() -> T) -> (T, usize, usize, usize) {
    GLOBAL_ALLOC_COUNT.store(0, Ordering::SeqCst);
    GLOBAL_ALLOC_BYTES.store(0, Ordering::SeqCst);
    GLOBAL_DEALLOC_COUNT.store(0, Ordering::SeqCst);
    GLOBAL_TRACK_ACTIVE.store(true, Ordering::SeqCst);
    let out = f();
    GLOBAL_TRACK_ACTIVE.store(false, Ordering::SeqCst);
    let a = GLOBAL_ALLOC_COUNT.load(Ordering::SeqCst);
    let b = GLOBAL_ALLOC_BYTES.load(Ordering::SeqCst);
    (out, a, b, GLOBAL_DEALLOC_COUNT.load(Ordering::SeqCst))
}

#[inline]
fn boxed<N: GraphNode + Default + 'static>() -> Box<dyn GraphNode> {
    Box::new(N::default())
}

type Pool = AudioBufferPool;
type DynNode = dyn GraphNode;
type NodeDef = NodeDefinition;
type NodeFactory = fn() -> Box<DynNode>;

fn with_params(mut node: Box<DynNode>, pairs: &[(&str, f32)]) -> Box<DynNode> {
    for &(k, v) in pairs {
        node.set_parameter(k, DataValue::Control(v));
    }
    node
}

struct ModuleEntry {
    name: String,
    make: Box<dyn Fn() -> Box<DynNode>>,
}

fn make_os(fac: OversampleFactor, mode: OversampleMode) -> Box<DynNode> {
    Box::new(OversampleNode::new_with_factor_and_mode(
        boxed::<AmplifierNode>(),
        fac,
        mode,
    ))
}

fn collect_all_161_factories() -> Vec<ModuleEntry> {
    let mut out: Vec<ModuleEntry> = ModuleRegistry::default()
        .get_registered_modules()
        .iter()
        .map(|d| ModuleEntry {
            name: d.name.to_string(),
            make: Box::new(d.factory),
        })
        .collect();
    let extras: [(&str, NodeFactory); 3] = [
        ("SallenKeyNode(standalone)", boxed::<SallenKeyNode>),
        ("OversampleNode_2x_IIR(standalone)", || {
            make_os(OversampleFactor::X2, OversampleMode::MinimumPhaseIir)
        }),
        ("OversampleNode_4x_FIR(standalone)", || {
            make_os(OversampleFactor::X4, OversampleMode::LinearPhaseFir)
        }),
    ];
    for (n, f) in extras {
        out.push(ModuleEntry {
            name: n.into(),
            make: Box::new(f),
        });
    }
    out
}

#[must_use]
const fn note_on(note: u8, velocity: f32) -> TimedMidiEvent {
    let event = MidiEvent::NoteOn {
        channel: 0,
        note,
        velocity,
    };
    TimedMidiEvent { timing: 0, event }
}

fn lock_suite() -> std::sync::MutexGuard<'static, ()> {
    SUITE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[inline]
fn set_ctrl(node: &mut DynNode, name: &str, val: f32) {
    node.set_parameter(name, DataValue::Control(val));
}

fn active_param_value(p: &ParameterDefinition) -> f32 {
    if p.name.eq_ignore_ascii_case("bypass") || p.name.eq_ignore_ascii_case("mute") {
        0.0
    } else if p.name.eq_ignore_ascii_case("mix") || p.name.eq_ignore_ascii_case("wet") {
        (p.min + 0.65 * (p.max - p.min)).clamp(p.min, p.max)
    } else {
        p.default.clamp(p.min, p.max)
    }
}

fn apply_settled_test_params(node: &mut DynNode, params: &[ParameterDefinition]) {
    for p in params {
        if !matches!(
            p.name.as_str(),
            "bypass" | "Bypass" | "mute" | "Mute" | "gate" | "Gate" | "trigger" | "Trigger"
        ) {
            let v = (p.min + 0.73 * (p.max - p.min)).clamp(p.min, p.max);
            set_ctrl(node, &p.name, v);
        }
    }
}

fn step_block(nd: &mut DynNode, b: DataBatch, cfg: (usize, f32, usize), p: &mut Pool) -> DataBatch {
    nd.process_buffer(
        b,
        cfg.0,
        p,
        &ProcessContext::new(cfg.1, STEREO, cfg.2 as u64),
    )
}

fn step48(nd: &mut DynNode, b: DataBatch, ofs: usize, p: &mut Pool) -> DataBatch {
    step_block(nd, b, (FRAMES, SR_48K, ofs), p)
}

#[must_use]
fn max_slice_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
const fn wire(source: NodeId, target: NodeId, target_port: usize) -> RenderWire {
    RenderWire {
        source,
        source_port: 0,
        target,
        target_port,
        feedback: false,
    }
}

#[must_use]
fn mod_bind(src: NodeId, dst: NodeId, param: &str, amount: f32) -> ModulationBinding {
    ModulationBinding {
        source_node: src,
        source_port: 0,
        target_node: dst,
        target_port: 1,
        target_parameter: param.to_string(),
        amount,
        curve: ScalingCurve::Linear,
        polarity: PolarityMode::Bipolar,
    }
}

fn build_rich_batch(
    def: &NodeDefinition,
    pool: &mut AudioBufferPool,
    (frames, sr, blk, amp): (usize, f32, usize, f32),
) -> DataBatch {
    let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(8), pool);
    let (base, inv_sr) = (blk * frames, 1.0 / sr);
    for (idx, port) in def.inputs.iter().enumerate() {
        if port.data_types.contains(&DataType::Midi) {
            let mut midi = pool.get_midi_buffer();
            if blk == 0 {
                midi.push(note_on(60, 0.85));
            }
            batch.push(DataValue::Midi(midi));
        } else if port.data_types.contains(&DataType::Audio)
            && (!port.data_types.contains(&DataType::Control) || idx == 0)
        {
            let mut buf = pool.get_audio_buffer(frames, STEREO);
            let raw = buf.as_raw_mut();
            for f in 0..frames {
                let t = (base + f) as f32 * inv_sr;
                let (w1, w2) = (
                    core::f32::consts::TAU * 220.0 * t,
                    core::f32::consts::TAU * 880.0 * t,
                );
                raw[f * 2] = amp * (0.55 * w1.sin() + 0.45 * w2.sin());
                raw[f * 2 + 1] = amp * (0.55 * (w1 + 0.5).sin() + 0.45 * (w2 + 1.2).sin());
            }
            batch.push(DataValue::Audio(buf));
        } else if port.data_types.contains(&DataType::Control) && idx == 0 {
            batch.push(DataValue::Control(0.5 * amp));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

fn rich48(def: &NodeDefinition, p: &mut AudioBufferPool, blk: usize, amp: f32) -> DataBatch {
    build_rich_batch(def, p, (FRAMES, SR_48K, blk, amp))
}

#[derive(Clone, Copy)]
enum AdvKind {
    AudioNan,
    AudioPosInf,
    AudioNegInf,
    Nyquist1e6,
    AutomationNan,
    ControlNegInf,
}

impl AdvKind {
    const ALL: [Self; 6] = [
        Self::AudioNan,
        Self::AudioPosInf,
        Self::AudioNegInf,
        Self::Nyquist1e6,
        Self::AutomationNan,
        Self::ControlNegInf,
    ];
}

fn build_adv_batch(def: &NodeDefinition, pool: &mut AudioBufferPool, kind: AdvKind) -> DataBatch {
    let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len().max(8), pool);
    for port in &def.inputs {
        let dt = &port.data_types;
        if dt.contains(&DataType::Midi) {
            batch.push(DataValue::Midi(pool.get_midi_buffer()));
        } else if matches!(kind, AdvKind::AutomationNan)
            && (dt.contains(&DataType::Control) || dt.contains(&DataType::Automation))
        {
            let mut abuf = pool.get_audio_buffer(FRAMES, 1);
            abuf.as_raw_mut().fill(f32::NAN);
            batch.push(DataValue::Automation(AutomationBuffer { audio: abuf }));
        } else if matches!(kind, AdvKind::ControlNegInf) && dt.contains(&DataType::Control) {
            batch.push(DataValue::Control(f32::NEG_INFINITY));
        } else if dt.contains(&DataType::Audio) {
            let mut buf = pool.get_audio_buffer(FRAMES, STEREO);
            match kind {
                AdvKind::AudioPosInf => buf.as_raw_mut().fill(f32::INFINITY),
                AdvKind::AudioNegInf => buf.as_raw_mut().fill(f32::NEG_INFINITY),
                AdvKind::Nyquist1e6 => {
                    for (i, s) in buf.as_raw_mut().iter_mut().enumerate() {
                        *s = if i.is_multiple_of(2) { 1.0e6 } else { -1.0e6 };
                    }
                }
                AdvKind::AudioNan | AdvKind::AutomationNan | AdvKind::ControlNegInf => {
                    buf.as_raw_mut().fill(f32::NAN);
                }
            }
            batch.push(DataValue::Audio(buf));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

fn recycle_batch(mut batch: DataBatch, pool: &mut Pool) {
    for val in batch.drain_all() {
        val.recycle(pool);
    }
    batch.return_to_pool(pool);
}

fn extract_outputs(mut batch: DataBatch, pool: &mut Pool) -> Vec<f32> {
    let mut out = Vec::new();
    for val in batch.drain_all() {
        match &val {
            DataValue::Audio(buf) => out.extend_from_slice(buf.as_raw()),
            DataValue::Control(c) => out.push(*c),
            DataValue::Automation(a) => out.extend_from_slice(a.as_raw()),
            _ => {}
        }
        val.recycle(pool);
    }
    batch.return_to_pool(pool);
    out
}

fn count_bad(batch: DataBatch, pool: &mut Pool) -> usize {
    extract_outputs(batch, pool)
        .into_iter()
        .filter(|s| !s.is_finite())
        .count()
}

fn sink_rich48(nd: &mut DynNode, def: &NodeDef, p: &mut Pool, b: usize, amp: f32) {
    let batch = rich48(def, p, b, amp);
    recycle_batch(step48(nd, batch, b * FRAMES, p), p);
}

fn eval_rich48(nd: &mut DynNode, def: &NodeDef, p: &mut Pool, b: usize, amp: f32) -> Vec<f32> {
    let batch = rich48(def, p, b, amp);
    extract_outputs(step48(nd, batch, b * FRAMES, p), p)
}

#[cfg(unix)]
fn thread_cpu_micros() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid stack `timespec` populated by `clock_gettime`.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut ts) };
    assert_eq!(rc, 0);
    (ts.tv_sec as f64) * 1.0e6 + (ts.tv_nsec as f64) * 1.0e-3
}

#[cfg(not(unix))]
fn thread_cpu_micros() -> f64 {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64() * 1.0e6
}

#[cfg(target_arch = "x86_64")]
fn clear_hardware_ftz_daz() {
    let mut mxcsr: u32 = 0;
    // SAFETY: Reading and clearing FTZ/DAZ bits in MXCSR is safe on the current test thread.
    unsafe {
        core::arch::asm!("stmxcsr [{}]", in(reg) &raw mut mxcsr);
        let cleared = mxcsr & !0x8040;
        core::arch::asm!("ldmxcsr [{}]", in(reg) &raw const cleared);
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn clear_hardware_ftz_daz() {}

fn measure_const_blocks_us(
    node: &mut dyn GraphNode,
    def: &NodeDefinition,
    pool: &mut AudioBufferPool,
    lvl: f32,
) -> f64 {
    let batches: Vec<DataBatch> = (0..16)
        .map(|_| {
            let mut b = DataBatch::with_capacity_and_pool(def.inputs.len().max(4), pool);
            for port in &def.inputs {
                if port.data_types.contains(&DataType::Audio) {
                    let mut buf = pool.get_audio_buffer(FRAMES, STEREO);
                    buf.as_raw_mut().fill(lvl);
                    b.push(DataValue::Audio(buf));
                } else {
                    b.push(DataValue::None);
                }
            }
            b
        })
        .collect();
    clear_hardware_ftz_daz();
    let t0 = thread_cpu_micros();
    for (i, b) in batches.into_iter().enumerate() {
        recycle_batch(step48(node, b, i * FRAMES, pool), pool);
    }
    (thread_cpu_micros() - t0) / 16.0
}

struct EmptyCmdRx;
impl CommandReceiver for EmptyCmdRx {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

struct GraphBuilder {
    ctx: OfflineRenderContext,
    tx: OfflineCommandSender,
    defs: Vec<(NodeId, NodeDefinition)>,
    wires: Vec<RenderWire>,
    mods: Vec<ModulationBinding>,
    units: Vec<ExecutionUnit>,
    outs: Vec<NodeId>,
    synths: Vec<(NodeId, Vec<u8>)>,
}

impl GraphBuilder {
    fn new(parallel: bool) -> Self {
        let mut ctx = OfflineRenderContext::new(f64::from(SR_48K), STEREO);
        ctx.state.parallel_enabled = parallel;
        let tx = ctx.command_sender();
        Self {
            ctx,
            tx,
            defs: vec![],
            wires: vec![],
            mods: vec![],
            units: vec![],
            outs: vec![],
            synths: vec![],
        }
    }

    fn spawn(&mut self, mut node: Box<DynNode>) -> NodeId {
        let id = NodeId::new();
        node.activate(f64::from(SR_48K), FRAMES);
        self.defs.push((id, node.definition()));
        self.units.push(ExecutionUnit::Node(id));
        self.tx
            .send(AudioCommand::SpawnNode(id, node))
            .expect("spawn");
        id
    }

    fn track(&mut self, notes: &[u8], stages: Vec<Box<DynNode>>) -> Vec<NodeId> {
        let mut ids: Vec<NodeId> = stages.into_iter().map(|n| self.spawn(n)).collect();
        let tb = self.spawn(boxed::<AmplifierNode>());
        ids.push(tb);
        for pair in ids.windows(2) {
            self.wires.push(wire(pair[0], pair[1], 0));
        }
        if !notes.is_empty() {
            self.synths.push((ids[0], notes.to_vec()));
        }
        self.outs.push(tb);
        ids
    }

    fn finish(self, master: NodeId, playing: bool) -> OfflineRenderContext {
        let Self {
            ctx,
            tx,
            defs,
            wires,
            mods,
            units,
            synths,
            ..
        } = self;
        let send = |c| tx.send(c).expect("audio command");
        send(AudioCommand::UpdateTopology {
            wires,
            execution_order: vec![units],
            definitions: defs,
            modulations: mods,
        });
        send(AudioCommand::SetMasterOutput(Some(master)));
        if playing {
            send(AudioCommand::SetTransportPlaying(true));
            for (s_id, notes) in &synths {
                send(AudioCommand::InjectMidi(
                    *s_id,
                    notes.iter().map(|&n| note_on(n, 0.82)).collect(),
                ));
            }
        }
        ctx
    }
}

#[test]
fn test_ml70d3_all_161_modules_struct_size_and_zero_rt_allocs_48k_96k_and_subblocks() {
    let _serial = lock_suite();
    let factories = collect_all_161_factories();
    assert!(factories.len() >= MIN_EXPECTED_FACTORIES);

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(512);

    for entry in &factories {
        let mut node = (entry.make)();
        let sz = core::mem::size_of_val(&*node);
        assert!(sz <= MAX_INLINE_NODE_BYTES, "'{}'", entry.name);

        node.activate(f64::from(SR_48K), FRAMES);
        let def = node.definition();
        let params = node.parameters();
        for p in &params {
            set_ctrl(&mut *node, &p.name, active_param_value(p));
        }

        let batch0 = rich48(&def, &mut pool, 0, 0.5);
        let out0 =
            assert_zero_thread_allocs(&mut pool, &entry.name, |p| step48(&mut *node, batch0, 0, p));
        recycle_batch(out0, &mut pool);

        let batch1 = rich48(&def, &mut pool, 1, 0.5);
        let sub_a = build_rich_batch(&def, &mut pool, (SUB_A, SR_48K, 2, 0.5));
        let sub_b = build_rich_batch(&def, &mut pool, (SUB_B, SR_48K, 3, 0.5));
        let outs = assert_zero_thread_allocs(&mut pool, &entry.name, |p| {
            for (p_idx, param) in params.iter().enumerate() {
                let val = param.min + 0.55 * (param.max - param.min);
                set_ctrl(&mut *node, &param.name, val);
                node.set_parameter_fast(p_idx as u32, val);
            }
            node.handle_midi_event(note_on(64, 0.8));
            let r1 = step48(&mut *node, batch1, FRAMES, p);
            let ra = step_block(&mut *node, sub_a, (SUB_A, SR_48K, 2 * FRAMES), p);
            let rb = step_block(&mut *node, sub_b, (SUB_B, SR_48K, 2 * FRAMES + SUB_A), p);
            node.reset();
            [r1, ra, rb]
        });
        for b in outs {
            recycle_batch(b, &mut pool);
        }
        node.activate(f64::from(SR_96K), FRAMES);
        let b96_w = build_rich_batch(&def, &mut pool, (FRAMES, SR_96K, 0, 0.5));
        let w_out = step_block(&mut *node, b96_w, (FRAMES, SR_96K, 0), &mut pool);
        recycle_batch(w_out, &mut pool);
        let b96 = build_rich_batch(&def, &mut pool, (FRAMES, SR_96K, 1, 0.5));
        let out96 = assert_zero_thread_allocs(&mut pool, &entry.name, |p| {
            step_block(&mut *node, b96, (FRAMES, SR_96K, FRAMES), p)
        });
        recycle_batch(out96, &mut pool);
    }
}

#[test]
fn test_ml70d3_all_161_modules_nan_inf_overload_and_denormal_resilience() {
    let _serial = lock_suite();
    let factories = collect_all_161_factories();
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(512);

    // Explicit regression check for MixerNode port-driven VCA assignment when vca_assignments_f32 == -1.0
    {
        let mut mixer = MixerNode::default();
        mixer.activate(f64::from(SR_48K), FRAMES);
        let def = mixer.definition();
        let mut batch = DataBatch::with_capacity_and_pool(def.inputs.len(), &mut pool);
        for port in &def.inputs {
            let val = if port.name == "in0" {
                let mut abuf = pool.get_audio_buffer(FRAMES, STEREO);
                abuf.as_raw_mut().fill(0.25);
                DataValue::Audio(abuf)
            } else if port.name == "vca_assign0" {
                DataValue::Control(0.0)
            } else {
                DataValue::None
            };
            batch.push(val);
        }
        let m_out = step48(&mut mixer, batch, 0, &mut pool);
        assert_eq!(count_bad(m_out, &mut pool), 0);
    }

    // Explicit regression check for OversampleNode sparse port-index alignment across DataValue::None gaps
    {
        let dist = with_params(boxed::<DistortionNode>(), &[("oversample", 0.0)]);
        let mut os = OversampleNode::new_with_factor(dist, OversampleFactor::X2);
        os.activate(f64::from(SR_48K), 256);
        let mut in_buf = pool.get_audio_buffer(256, STEREO);
        in_buf.as_raw_mut().fill(0.25);
        let sparse = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::None,
            DataValue::Control(9.0),
        ]);
        let os_out = step_block(&mut os, sparse, (256, SR_48K, 0), &mut pool);
        recycle_batch(os_out, &mut pool);
        let ctrl = |k| os.get_parameter(k).and_then(|v| v.as_control()).expect(k);
        assert!(ctrl("mode").abs() <= 1.0e-5 && (ctrl("drive") - 9.0).abs() <= 1.0e-5);
    }

    for entry in &factories {
        let mut node = (entry.make)();
        node.activate(f64::from(SR_48K), FRAMES);
        let def = node.definition();
        let params = node.parameters();
        for (idx, p) in params.iter().enumerate() {
            set_ctrl(&mut *node, &p.name, active_param_value(p));
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                set_ctrl(&mut *node, &p.name, bad);
                node.set_parameter_fast(idx as u32, bad);
                if let Some(DataValue::Control(v)) = node.get_parameter(&p.name) {
                    assert!(v.is_finite(), "'{}' param '{}'={v}", entry.name, p.name);
                }
            }
        }
        let clean = rich48(&def, &mut pool, 0, 0.5);
        let c_out = step48(&mut *node, clean, 0, &mut pool);
        assert_eq!(count_bad(c_out, &mut pool), 0);

        for kind in AdvKind::ALL {
            let mut tnode = (entry.make)();
            tnode.activate(f64::from(SR_48K), FRAMES);
            for p in &params {
                set_ctrl(&mut *tnode, &p.name, active_param_value(p));
            }
            let adv = build_adv_batch(&def, &mut pool, kind);
            let bad1 = count_bad(step48(&mut *tnode, adv, 0, &mut pool), &mut pool);
            let rec = rich48(&def, &mut pool, 1, 0.35);
            let bad2 = count_bad(step48(&mut *tnode, rec, FRAMES, &mut pool), &mut pool);
            assert_eq!(bad1 + bad2, 0, "'{}'", entry.name);
        }
    }

    for mut node in [
        boxed::<ChorusNode>(),
        boxed::<ZdfFilterNode>(),
        boxed::<SallenKeyNode>(),
        boxed::<TruePeakMaximizerNode>(),
        boxed::<MixerNode>(),
    ] {
        node.activate(f64::from(SR_48K), FRAMES);
        let def = node.definition();
        let norm_us = measure_const_blocks_us(&mut *node, &def, &mut pool, NORMAL_LOW_LEVEL);
        node.reset();
        let sub_us = measure_const_blocks_us(&mut *node, &def, &mut pool, SUBNORMAL_LEVEL);
        assert!(sub_us / norm_us.max(MIN_CPU_TIMING_US) < MAX_DENORMAL_RATIO);
    }
}

#[test]
fn test_ml70d3_all_deterministic_modules_reset_equivalence_param_preservation_and_drum_sr() {
    let _serial = lock_suite();
    let factories = collect_all_161_factories();
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(256);

    let mut verified_count = 0usize;
    for entry in &factories {
        let mut node_a = (entry.make)();
        node_a.activate(f64::from(SR_48K), FRAMES);
        let def = node_a.definition();
        let params = node_a.parameters();
        apply_settled_test_params(&mut *node_a, &params);

        let settled: Vec<(String, f32)> = params
            .iter()
            .filter_map(|p| Some((p.name.clone(), node_a.get_parameter(&p.name)?.as_control()?)))
            .collect();

        node_a.handle_midi_event(note_on(57, 0.9));
        for b in 0..4 {
            sink_rich48(&mut *node_a, &def, &mut pool, b, 0.8);
        }
        node_a.reset();

        for (pname, expected) in &settled {
            if let Some(DataValue::Control(after)) = node_a.get_parameter(pname) {
                assert!(
                    (after - *expected).abs() <= PARAM_EPS,
                    "'{}' {pname}",
                    entry.name
                );
            }
        }

        let mut node_b = (entry.make)();
        node_b.activate(f64::from(SR_48K), FRAMES);
        apply_settled_test_params(&mut *node_b, &params);
        node_b.reset();

        let mut dj_energy = 0.0_f32;
        for b in 0..4 {
            let oa = eval_rich48(&mut *node_a, &def, &mut pool, b, 0.5);
            let ob = eval_rich48(&mut *node_b, &def, &mut pool, b, 0.5);
            assert_eq!(oa.len(), ob.len());
            dj_energy += oa.iter().map(|s| s * s).sum::<f32>();
            assert!(
                max_slice_diff(&oa, &ob) <= RESET_EPS,
                "'{}' reset leak",
                entry.name
            );
        }
        if entry.name == "DjStems" {
            assert!(dj_energy > 1.0e-2, "DjStemsNode must emit non-zero stems");
        }
        verified_count += 1;
    }
    assert!(verified_count >= MIN_EXPECTED_FACTORIES);

    // Populated SequencerNode & ArrangerNode reset() state-clearing verification
    let mut seq = SequencerNode::default();
    seq.activate(f64::from(SR_48K), FRAMES);
    seq.sequence_data.tracks[0].patterns[0]
        .notes
        .push(NoteEvent {
            step: 0.0,
            note: 60,
            velocity: 0.9,
            duration: 1.0,
            ..NoteEvent::default()
        });
    let playing = Transport {
        playing: true,
        bpm: 120.0,
        ..Transport::default()
    };
    let mut seq_ctx = ProcessContext::new(SR_48K, STEREO, 0);
    seq_ctx.transport = &playing;
    let seq_b = rich48(&seq.definition(), &mut pool, 0, 0.0);
    recycle_batch(
        seq.process_buffer(seq_b, FRAMES, &mut pool, &seq_ctx),
        &mut pool,
    );
    seq.reset();
    assert!(seq.current_step == usize::MAX && seq.engine.active_notes.is_empty());

    let mut arr = ArrangerNode::default();
    arr.state.clips.push(Clip {
        start_beat: 1.0,
        length_beats: 4.0,
        start_bar: 0,
        length_bars: 1,
        track_target: 0,
        data: ClipData::String("Intro".into()),
        preset_override: None,
        detected_bpm: None,
        target_duration_beats: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        warp_mode: WarpMode::None,
        warp_markers: vec![],
        pitch_curve: None,
        length_override: None,
        dynamic_length_variations: vec![],
    });
    let mut pos_buf = pool.get_audio_buffer(FRAMES, 1);
    for (i, s) in pos_buf.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32) * 0.01;
    }
    let arr_in = DataBatch::new(vec![DataValue::Audio(pos_buf)]);
    let arr_out = arr.process_buffer(
        arr_in,
        FRAMES,
        &mut pool,
        &ProcessContext::new(SR_48K, 1, 0),
    );
    assert!(extract_outputs(arr_out, &mut pool).contains(&1.0));
    arr.reset();
    assert_eq!(arr.last_position, 0.0);

    // MIDI-triggered analog drum circuits sample-rate invariance (44.1k vs 48k vs 96k)
    let drum_specs: [(&str, NodeFactory, u8); 4] = [
        ("KickSynth", boxed::<KickSynthNode>, 36),
        ("SnareSynth", boxed::<SnareSynthNode>, 38),
        ("HiHatSynth", boxed::<HiHatSynthNode>, 42),
        ("ClapSynth", boxed::<ClapSynthNode>, 39),
    ];
    for (label, make, note) in drum_specs {
        let mut rms_db = [0.0_f32; 3];
        for (idx, &sr) in [SR_44K1, SR_48K, SR_96K].iter().enumerate() {
            let mut node = make();
            node.activate(f64::from(sr), 256);
            node.handle_midi_event(note_on(note, 0.9));
            let total_blocks = ((0.25 * sr) as usize / 256).max(4);
            let (mut energy, mut samples) = (0.0_f64, 0usize);
            for b in 0..total_blocks {
                let b_out = step_block(
                    &mut *node,
                    DataBatch::default(),
                    (256, sr, b * 256),
                    &mut pool,
                );
                for ch in extract_outputs(b_out, &mut pool).as_chunks::<STEREO>().0 {
                    energy += f64::from(ch[0]) * f64::from(ch[0]);
                    samples += 1;
                }
            }
            assert!(energy > 1.0e-4, "{label} did not trigger");
            rms_db[idx] = (10.0 * (energy / (samples as f64)).log10()) as f32;
        }
        let hi = rms_db.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let lo = rms_db.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(hi - lo < MAX_DRUM_SR_SPREAD_DB, "{label} spread");
    }
}

fn build_24_track_audiograph(parallel_enabled: bool) -> OfflineRenderContext {
    let mut gb = GraphBuilder::new(parallel_enabled);
    let lfo1 = gb.spawn(boxed::<LfoNode>());
    let lfo2 = gb.spawn(boxed::<LfoNode>());

    for t in 0..4u8 {
        let ps = with_params(
            Box::new(PolySynthNode::new(8)),
            &[("sustain", 0.9), ("release", 4.0)],
        );
        let flt = with_params(
            boxed::<ZdfFilterNode>(),
            &[("cutoff", 1200.0), ("resonance", 0.45)],
        );
        let cmp = with_params(boxed::<CompressorNode>(), &[("threshold", -20.0)]);
        let ids = gb.track(
            &[48 + t, 55 + t, 60 + t, 64 + t],
            vec![ps, flt, boxed::<ChorusNode>(), cmp],
        );
        gb.mods.push(mod_bind(lfo1, ids[1], "cutoff", 0.35));
    }

    for t in 0..4u8 {
        let base: Box<DynNode> = if t.is_multiple_of(2) {
            Box::new(FmSynthNode::new(8))
        } else {
            boxed::<WavetableNode>()
        };
        let syn = with_params(base, &[("sustain", 0.85), ("release", 3.0)]);
        let fx = vec![
            syn,
            boxed::<LadderFilterNode>(),
            boxed::<PingPongDelayNode>(),
            boxed::<EqNode>(),
        ];
        let ids = gb.track(&[50 + t, 57 + t, 62 + t], fx);
        gb.mods.push(mod_bind(lfo2, ids[1], "cutoff", 0.25));
    }

    for _ in 0..2 {
        let fx = vec![
            boxed::<DrumMachineNode>(),
            boxed::<TransientShaperNode>(),
            boxed::<SaturationNode>(),
        ];
        gb.track(&[36, 38, 42, 46], fx);
    }

    for (ds, n) in [
        (boxed::<KickSynthNode>(), 36),
        (boxed::<SnareSynthNode>(), 38),
        (boxed::<HiHatSynthNode>(), 42),
        (boxed::<ClapSynthNode>(), 39),
    ] {
        gb.track(
            &[n],
            vec![ds, boxed::<OverdriveNode>(), boxed::<CompressorNode>()],
        );
    }

    for (i, es) in [
        boxed::<AdditiveNode>(),
        boxed::<PhaseDistortionNode>(),
        boxed::<VectorSynthNode>(),
        boxed::<WaveguideNode>(),
    ]
    .into_iter()
    .enumerate()
    {
        let fx = vec![es, boxed::<PhaserNode>(), boxed::<StereoImagerNode>()];
        let ids = gb.track(&[52 + i as u8, 59 + i as u8], fx);
        gb.mods.push(mod_bind(lfo1, ids[2], "width", 0.2));
    }

    for (i, fxn) in [
        boxed::<ReverbNode>(),
        boxed::<ShimmerNode>(),
        boxed::<SpringReverbNode>(),
        boxed::<DelayNode>(),
    ]
    .into_iter()
    .enumerate()
    {
        let src = gb.outs[i];
        let ids = gb.track(&[], vec![fxn]);
        gb.wires.push(wire(src, ids[0], 0));
    }

    let mixer_a = gb.spawn(boxed::<MixerNode>());
    let mixer_b = gb.spawn(boxed::<MixerNode>());
    for (idx, &tb) in gb.outs.clone().iter().enumerate() {
        let mix = if idx < 12 { mixer_a } else { mixer_b };
        gb.wires.push(wire(tb, mix, 3 + (idx % 12)));
    }

    let mbc_a = gb.spawn(boxed::<MultibandCompressorNode>());
    let mbc_b = gb.spawn(boxed::<MultibandCompressorNode>());
    let master_sum = gb.spawn(boxed::<MixerNode>());
    let master_bus = gb.spawn(boxed::<MasterBusNode>());
    let maximizer = gb.spawn(boxed::<TruePeakMaximizerNode>());
    for (s, t, p) in [
        (mixer_a, mbc_a, 0),
        (mixer_b, mbc_b, 0),
        (mbc_a, master_sum, 3),
        (mbc_b, master_sum, 4),
        (master_sum, master_bus, 0),
        (master_bus, maximizer, 0),
    ] {
        gb.wires.push(wire(s, t, p));
    }
    gb.finish(maximizer, true)
}

#[test]
fn test_ml70d3_24_track_audiograph_budget_zero_worker_allocs_parallel_equiv_and_pdc() {
    let _serial = lock_suite();
    let mut ctx_par = build_24_track_audiograph(true);
    let mut ctx_seq = build_24_track_audiograph(false);
    let (rx_par, rx_seq) = (
        ctx_par.command_sender().receiver(),
        ctx_seq.command_sender().receiver(),
    );
    let mut blk_par = vec![0.0_f32; FRAMES * STEREO];
    let mut blk_seq = vec![0.0_f32; FRAMES * STEREO];

    for b in 0..6 {
        let r_par: &dyn CommandReceiver = if b == 0 { &rx_par } else { &EmptyCmdRx };
        let r_seq: &dyn CommandReceiver = if b == 0 { &rx_seq } else { &EmptyCmdRx };
        ctx_par.state.process(&mut blk_par, None, r_par);
        ctx_seq.state.process(&mut blk_seq, None, r_seq);
        assert!(max_slice_diff(&blk_par, &blk_seq) <= PAR_SEQ_EPS);
    }
    assert!(blk_par.iter().any(|&s| s.abs() > 1.0e-3));

    set_allow_pool_expansion(false);
    ctx_par.state.pool.set_expansion_policy(false);
    let ((), allocs, bytes, deallocs) = measure_process_allocs(|| {
        for _ in 0..8 {
            ctx_par.state.process(&mut blk_par, None, &EmptyCmdRx);
        }
    });
    set_allow_pool_expansion(true);
    ctx_par.state.pool.set_expansion_policy(true);
    assert_eq!(
        allocs + deallocs,
        0,
        "churn: {allocs} ({bytes} B) / {deallocs}"
    );

    let bench_runs = if cfg!(debug_assertions) { 12 } else { 40 };
    let mut durations_us: Vec<f64> = (0..bench_runs)
        .map(|_| {
            let t0 = Instant::now();
            ctx_par.state.process(&mut blk_par, None, &EmptyCmdRx);
            t0.elapsed().as_nanos() as f64 / 1_000.0
        })
        .collect();
    durations_us.sort_by(f64::total_cmp);
    let budget_us = if cfg!(debug_assertions) {
        GRAPH_DEBUG_BUDGET_US
    } else {
        GRAPH_RELEASE_BUDGET_US
    };
    assert!(durations_us[bench_runs / 2] < budget_us);

    // 3-branch asymmetric PDC sample-accurate impulse alignment (0 vs 240 vs 1023 samples)
    let mut pdc_gb = GraphBuilder::new(true);
    let hw_in = pdc_gb.spawn(boxed::<AudioInNode>());
    let sum_mix = pdc_gb.spawn(boxed::<MixerNode>());
    for (slot, br_node) in [
        (3, boxed::<LinearPhaseEqNode>()),
        (4, boxed::<TruePeakMaximizerNode>()),
        (5, boxed::<AmplifierNode>()),
    ] {
        let br = pdc_gb.spawn(br_node);
        pdc_gb
            .wires
            .extend([wire(hw_in, br, 0), wire(br, sum_mix, slot)]);
    }
    let mut pdc_ctx = pdc_gb.finish(sum_mix, false);
    let pdc_rx = pdc_ctx.command_sender().receiver();

    let mut pdc_mono = Vec::with_capacity(4 * FRAMES);
    for b in 0..4 {
        let mut in_pcm = vec![0.0_f32; FRAMES * STEREO];
        if b == 0 {
            in_pcm[0] = 0.25;
            in_pcm[1] = 0.25;
        }
        let mut out_pcm = vec![0.0_f32; FRAMES * STEREO];
        let rx: &dyn CommandReceiver = if b == 0 { &pdc_rx } else { &EmptyCmdRx };
        pdc_ctx.state.process(&mut out_pcm, Some(&in_pcm), rx);
        pdc_mono.extend(out_pcm.as_chunks::<STEREO>().0.iter().map(|ch| ch[0]));
    }
    assert!(pdc_mono[0].abs() < PDC_GHOST_EPS && pdc_mono[240].abs() < PDC_GHOST_EPS);
    assert!((pdc_mono[1023] - PDC_ALIGNED_PEAK).abs() < PDC_ALIGNED_TOL);
}
