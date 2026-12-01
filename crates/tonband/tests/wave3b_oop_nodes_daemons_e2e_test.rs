//! Wave 3 Track 3B end-to-end cross-process tests exercising `ClapNode`, `SandboxedVst3Node`,
//! and `AuNode` against the REAL compiled `tonband-clap-host`, `tonband-plugin-host`, and
//! `tonband-au-host` standalone binaries over binary planar SHM v2 + dual `KernelEventPair` +
//! global `ProcessWatchdog` + non-blocking async reaper + isolated `--scan`.

#![cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, MutexGuard, OnceLock},
    thread,
    time::{Duration, Instant},
};

use tonband::{
    DataBatch, DataValue, GraphNode, ProcessContext, StatusUpdate,
    buffer_pool::AudioBufferPool,
    data_model::arranger::{ParameterId, StandardParameter},
    events::{MidiEvent, TimedMidiEvent},
    graph::Transport,
    modules::{
        au::AuNode,
        clap_host::ClapNode,
        plugin_host_common::{
            DEFAULT_CONTROL_RPC_TIMEOUT, MAX_CONSECUTIVE_BLOCK_TIMEOUTS, PluginFormat,
            PluginGuiMode, PluginGuiParentApi, PluginHostSpawnConfig, PluginShmDaemonView,
            ShmParamEcho, ShowGuiParams, reset_plugin_wait_bound, scan_plugin_out_of_process,
            set_plugin_wait_bound,
        },
        vst3::SandboxedVst3Node,
    },
    shm::ShmRingBuffer,
};

const SAMPLE_RATE: f64 = 48_000.0;
const BLOCK_FRAMES: usize = 64;
const STEREO_CH: usize = 2;
const LOOPBACK_SPEC: &str = "tona-loopback-test";
const CLI_TEST_LOOPBACK: &str = "--test-loopback";
const CLI_TEST_CRASH_AFTER: &str = "--test-crash-after";
const CLI_TEST_HANG_AFTER: &str = "--test-hang-after";

static WAIT_BOUND_LOCK: Mutex<()> = Mutex::new(());
static CLAP_BIN: OnceLock<PathBuf> = OnceLock::new();
static VST3_BIN: OnceLock<PathBuf> = OnceLock::new();
static AU_BIN: OnceLock<PathBuf> = OnceLock::new();

struct WaitBoundGuard<'a> {
    _guard: MutexGuard<'a, ()>,
}

impl WaitBoundGuard<'_> {
    fn acquire(bound: Duration) -> Self {
        let guard = match WAIT_BOUND_LOCK.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        set_plugin_wait_bound(bound);
        Self { _guard: guard }
    }
}

impl Drop for WaitBoundGuard<'_> {
    fn drop(&mut self) {
        reset_plugin_wait_bound();
    }
}

fn daemon_binary_for(format: PluginFormat) -> PathBuf {
    let cell = match format {
        PluginFormat::Clap => &CLAP_BIN,
        PluginFormat::Vst3 => &VST3_BIN,
        PluginFormat::Au => &AU_BIN,
        PluginFormat::Lv2 => panic!("LV2 standalone host is not part of Track 3B"),
    };
    cell.get_or_init(|| build_daemon_binary(format)).clone()
}

fn build_daemon_binary(format: PluginFormat) -> PathBuf {
    let daemon_name = format.default_daemon_binary();
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crate_dir = manifest_dir.parent().expect("crates dir").join(daemon_name);
    let manifest_path = crate_dir.join("Cargo.toml");
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    let mut cmd = Command::new("cargo");
    cmd.arg("build")
        .arg("--manifest-path")
        .arg(&manifest_path)
        .arg("-j")
        .arg("2");
    if !cfg!(debug_assertions) {
        cmd.arg("--release");
    }
    let status = cmd
        .status()
        .unwrap_or_else(|err| panic!("failed to invoke cargo build for {daemon_name}: {err}"));
    assert!(status.success(), "cargo build failed for {daemon_name}");

    let bin_name = if cfg!(windows) {
        format!("{daemon_name}.exe")
    } else {
        daemon_name.to_string()
    };
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let p = PathBuf::from(target_dir).join(profile).join(&bin_name);
        if p.is_file() {
            return p;
        }
    }
    let local_bin = crate_dir.join("target").join(profile).join(&bin_name);
    assert!(
        local_bin.is_file(),
        "expected compiled daemon binary at {}",
        local_bin.display()
    );
    local_bin
}

#[cfg(unix)]
fn is_process_alive(pid: u32) -> bool {
    // SAFETY: `kill(pid, 0)` probes process existence without delivering a signal.
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(target_os = "linux")]
fn is_process_zombie(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(contents) => contents
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .is_some_and(|state| state == "Z"),
        Err(err) => {
            assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
            false
        }
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn is_process_zombie(_pid: u32) -> bool {
    false
}

#[cfg(unix)]
fn assert_reaped_with_zero_zombies(pid: u32, deadline: Duration) {
    let start = Instant::now();
    while is_process_alive(pid) || is_process_zombie(pid) {
        assert!(
            start.elapsed() < deadline,
            "child pid {pid} still alive or zombie after {deadline:?}"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

fn make_loopback_config(format: PluginFormat, extra_args: Vec<String>) -> PluginHostSpawnConfig {
    let bin = daemon_binary_for(format);
    let mut cfg =
        PluginHostSpawnConfig::new(format, bin, LOOPBACK_SPEC, SAMPLE_RATE as f32, BLOCK_FRAMES);
    cfg.extra_args = extra_args;
    cfg.reaper_grace_period = Duration::from_millis(150);
    cfg
}

fn make_context(transport: &Transport) -> ProcessContext<'_> {
    ProcessContext {
        sample_rate: SAMPLE_RATE,
        transport,
        delta_time: (1.0 / SAMPLE_RATE) as f32,
        channels: STEREO_CH,
        ..ProcessContext::default()
    }
}

fn make_stereo_input(pool: &mut AudioBufferPool, left: f32, right: f32) -> DataBatch {
    let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
    let raw = buf.as_raw_mut();
    for f in 0..BLOCK_FRAMES {
        raw[f * 2] = left;
        raw[f * 2 + 1] = right;
    }
    DataBatch::new(vec![DataValue::Audio(buf)])
}

/// Unified test adapter exercising all three migrated OOP nodes symmetrically.
enum AnyOopNode {
    Clap(ClapNode),
    Vst3(SandboxedVst3Node),
    Au(AuNode),
}

impl AnyOopNode {
    fn spawn(format: PluginFormat, extra_args: Vec<String>) -> Self {
        let cfg = make_loopback_config(format, extra_args);
        match format {
            PluginFormat::Clap => Self::Clap(ClapNode::spawn_with_config(cfg).expect("spawn clap")),
            PluginFormat::Vst3 => {
                Self::Vst3(SandboxedVst3Node::spawn_with_config(cfg).expect("spawn vst3"))
            }
            PluginFormat::Au => Self::Au(AuNode::spawn_with_config(cfg).expect("spawn au")),
            PluginFormat::Lv2 => panic!("unsupported format"),
        }
    }

    fn as_graph_node_mut(&mut self) -> &mut dyn GraphNode {
        match self {
            Self::Clap(n) => n,
            Self::Vst3(n) => n,
            Self::Au(n) => n,
        }
    }

    const fn pid(&self) -> u32 {
        match self {
            Self::Clap(n) => n.daemon_pid,
            Self::Vst3(n) => n.daemon_pid,
            Self::Au(n) => n.daemon_pid,
        }
    }

    fn shm_name(&self) -> &str {
        match self {
            Self::Clap(n) => &n.shm_name,
            Self::Vst3(n) => &n.shm_name,
            Self::Au(n) => &n.shm_name,
        }
    }

    const fn host(&self) -> &tonband::modules::plugin_host_common::OutOfProcessPluginHost {
        match self {
            Self::Clap(n) => n.host().expect("clap host"),
            Self::Vst3(n) => n.host().expect("vst3 host"),
            Self::Au(n) => n.host().expect("au host"),
        }
    }

    fn save_state(&mut self) -> Result<Vec<u8>, String> {
        match self {
            Self::Clap(n) => n.save_state(),
            Self::Vst3(n) => n.save_state(),
            Self::Au(n) => n.save_state(),
        }
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self {
            Self::Clap(n) => n.load_state(bytes),
            Self::Vst3(n) => n.load_state(bytes),
            Self::Au(n) => n.load_state(bytes),
        }
    }

    fn query_latency(&mut self) -> Result<u32, String> {
        match self {
            Self::Clap(n) => n.query_latency(),
            Self::Vst3(n) => n.query_latency(),
            Self::Au(n) => n.query_latency(),
        }
    }

    fn show_gui(&mut self) -> Result<(u32, u32), String> {
        let params = ShowGuiParams {
            mode: PluginGuiMode::Floating,
            parent_api: PluginGuiParentApi::None,
            parent_window: 0,
            width: 0,
            height: 0,
        };
        match self {
            Self::Clap(n) => n.show_gui(params),
            Self::Vst3(n) => n.show_gui(params),
            Self::Au(n) => n.show_gui(params),
        }
    }

    fn hide_gui(&mut self) -> Result<(), String> {
        match self {
            Self::Clap(n) => n.hide_gui(),
            Self::Vst3(n) => n.hide_gui(),
            Self::Au(n) => n.hide_gui(),
        }
    }
}

#[test]
fn test_wave3b_all_three_daemons_audio_params_midi_mod_aux_pdc_state_roundtrip() {
    let _wb = WaitBoundGuard::acquire(Duration::from_millis(250));
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut transport = Transport {
        bpm: 128.0,
        playing: true,
        bar_beat: 4.5,
        loop_enabled: true,
        loop_start: 0.0,
        loop_end: 16.0,
        ..Transport::default()
    };

    for format in [PluginFormat::Clap, PluginFormat::Vst3, PluginFormat::Au] {
        let mut node = AnyOopNode::spawn(format, vec![CLI_TEST_LOOPBACK.to_string()]);
        let pid = node.pid();
        assert!(pid > 0, "{format}: expected live daemon PID");
        let mut pool = AudioBufferPool::new();

        // 1. Activate and verify default 1.0 gain planar audio round-trip.
        node.as_graph_node_mut().activate(SAMPLE_RATE, BLOCK_FRAMES);
        let ctx = make_context(&transport);
        let out0 = node.as_graph_node_mut().process_buffer(
            make_stereo_input(&mut pool, 0.8, -0.4),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let buf0 = out0[0].as_audio().expect("audio_out");
        assert!((buf0.as_raw()[0] - 0.8).abs() < 1e-5, "{format} L gain 1.0");
        assert!(
            (buf0.as_raw()[1] - (-0.4)).abs() < 1e-5,
            "{format} R gain 1.0"
        );

        // 2. Parameter updates + bi-directional param_echo_ring + dynamic atomic latency PDC.
        node.as_graph_node_mut()
            .set_parameter("gain", DataValue::Control(0.25));
        node.as_graph_node_mut()
            .set_parameter("latency_samples", DataValue::Control(384.0));

        // 3. Full MIDI in (NoteOn, CC, PitchBend) -> MIDI out (NoteOn +12, CC, PitchBend).
        node.as_graph_node_mut().handle_midi_event(TimedMidiEvent {
            timing: 4,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });
        node.as_graph_node_mut().handle_midi_event(TimedMidiEvent {
            timing: 8,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 74,
                value: 0.5,
            },
        });
        node.as_graph_node_mut().handle_midi_event(TimedMidiEvent {
            timing: 12,
            event: MidiEvent::PitchBend {
                channel: 0,
                value: 0.5,
            },
        });

        transport.position_samples += BLOCK_FRAMES as i64;
        let ctx2 = make_context(&transport);
        let out1 = node.as_graph_node_mut().process_buffer(
            make_stereo_input(&mut pool, 0.8, -0.4),
            BLOCK_FRAMES,
            &mut pool,
            &ctx2,
        );
        let buf1 = out1[0].as_audio().expect("audio_out after gain=0.25");
        assert!(
            (buf1.as_raw()[0] - 0.2).abs() < 1e-5 && (buf1.as_raw()[1] - (-0.1)).abs() < 1e-5,
            "{format}: expected [0.2, -0.1], got [{}, {}]",
            buf1.as_raw()[0],
            buf1.as_raw()[1]
        );
        assert_eq!(
            node.as_graph_node_mut().latency_samples(),
            384,
            "{format}: dynamic atomic latency_samples() must reflect param 1 = 384"
        );
        assert_eq!(node.query_latency().expect("query_latency"), 384);

        // Drain parameter echoes surfaced via poll_status().
        let mut saw_gain_echo = false;
        while let Some(status) = node.as_graph_node_mut().poll_status() {
            if let StatusUpdate::ParameterUpdate {
                param_id: ParameterId::Standard(StandardParameter::Gain),
                value,
                ..
            } = status
                && (value - 0.25).abs() < 1e-5
            {
                saw_gain_echo = true;
            }
        }
        assert!(
            saw_gain_echo,
            "{format}: expected Gain ParameterUpdate echo"
        );

        // Verify stopped-mode GUI parameter echo draining in poll_status() without process().
        {
            let layout = node.host().layout();
            let peer_shm =
                ShmRingBuffer::open(node.shm_name(), layout.total_size).expect("open peer SHM");
            let daemon_view = PluginShmDaemonView::attach(&peer_shm, layout).expect("daemon view");
            let mut echo_tx = daemon_view.param_echo_producer();
            echo_tx
                .try_push(ShmParamEcho {
                    param_id: 2,
                    flags: 0,
                    value: 4_200.0,
                })
                .expect("push stopped GUI echo");
        }
        let stopped_status = node
            .as_graph_node_mut()
            .poll_status()
            .expect("stopped poll_status must drain param_echo_ring");
        match stopped_status {
            StatusUpdate::ParameterUpdate {
                param_id: ParameterId::Standard(StandardParameter::Cutoff),
                value,
                ..
            } => assert!((value - 4_200.0).abs() < 1e-3),
            other => panic!("{format}: unexpected stopped status: {other:?}"),
        }
        assert_eq!(
            node.as_graph_node_mut().get_parameter("cutoff"),
            Some(DataValue::Control(4_200.0))
        );

        // Verify MIDI out events.
        let midi_out = node
            .as_graph_node_mut()
            .get_midi_output()
            .expect("midi_out events");
        assert_eq!(midi_out.len(), 3, "{format}: expected 3 MIDI out events");
        assert!(matches!(
            midi_out[0].event,
            MidiEvent::NoteOn {
                channel: 0,
                note: 72,
                ..
            }
        ));
        assert!(matches!(
            midi_out[1].event,
            MidiEvent::ControlChange {
                channel: 0,
                controller: 74,
                ..
            }
        ));
        assert!(matches!(
            midi_out[2].event,
            MidiEvent::PitchBend {
                channel: 0,
                value,
            } if value > 0.45
        ));

        // 4. SaveState -> mutate -> LoadState round-trip restoring DSP gain & latency.
        let saved_state = node.save_state().expect("save_state");
        assert!(!saved_state.is_empty(), "{format}: saved state non-empty");
        node.as_graph_node_mut()
            .set_parameter("gain", DataValue::Control(1.0));
        node.as_graph_node_mut()
            .set_parameter("latency_samples", DataValue::Control(0.0));
        let out_mutated = node.as_graph_node_mut().process_buffer(
            make_stereo_input(&mut pool, 0.8, -0.4),
            BLOCK_FRAMES,
            &mut pool,
            &ctx2,
        );
        assert!(
            (out_mutated[0].as_audio().expect("audio").as_raw()[0] - 0.8).abs() < 1e-5,
            "{format}: mutated gain must be 1.0"
        );
        assert_eq!(node.as_graph_node_mut().latency_samples(), 0);

        node.load_state(&saved_state).expect("load_state");
        let out_restored = node.as_graph_node_mut().process_buffer(
            make_stereo_input(&mut pool, 0.8, -0.4),
            BLOCK_FRAMES,
            &mut pool,
            &ctx2,
        );
        assert!(
            (out_restored[0].as_audio().expect("audio").as_raw()[0] - 0.2).abs() < 1e-5,
            "{format}: LoadState must restore gain = 0.25"
        );
        assert_eq!(
            node.as_graph_node_mut().latency_samples(),
            384,
            "{format}: LoadState must restore latency = 384"
        );

        // 5. ShowGui / HideGui control RPCs.
        assert_eq!(node.show_gui().expect("show_gui"), (640, 480));
        node.hide_gui().expect("hide_gui");

        // 6. 16-sample audio-rate modulation + multi-bus aux_out_1..2 on CLAP & VST3.
        match &mut node {
            AnyOopNode::Clap(clap) => {
                clap.set_num_aux_outputs(2);
                verify_mod_and_aux(clap, &mut pool, &ctx2, "clap");
            }
            AnyOopNode::Vst3(vst3) => {
                vst3.set_num_aux_outputs(2);
                verify_mod_and_aux(vst3, &mut pool, &ctx2, "vst3");
            }
            AnyOopNode::Au(_) => {}
        }

        // 7. Non-blocking async reaper on Drop leaves zero zombies.
        let drop_t0 = Instant::now();
        drop(node);
        assert!(
            drop_t0.elapsed() < Duration::from_millis(100),
            "{format}: Drop must not block on child exit"
        );
        #[cfg(unix)]
        assert_reaped_with_zero_zombies(pid, Duration::from_secs(3));
    }
}

fn verify_mod_and_aux(
    node: &mut dyn GraphNode,
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext<'_>,
    label: &str,
) {
    let mut audio_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
    audio_in.as_raw_mut().fill(1.0);

    let mut mod_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
    let mod_raw = mod_in.as_raw_mut();
    for (f, slot) in mod_raw.iter_mut().enumerate() {
        *slot = match f / 16 {
            0 => 0.25,
            1 => 0.50,
            2 => 0.75,
            _ => 1.00,
        };
    }

    let batch = DataBatch::new(vec![
        DataValue::Audio(audio_in),
        DataValue::Audio(mod_in),
        DataValue::Control(0.0),
    ]);
    let outs = node.process_buffer(batch, BLOCK_FRAMES, pool, ctx);
    let main = outs[0].as_audio().expect("main audio_out").as_raw();
    assert!((main[0] - 0.25).abs() < 1e-5, "{label}: mod frame 0");
    assert!((main[16 * 2] - 0.50).abs() < 1e-5, "{label}: mod frame 16");
    assert!((main[32 * 2] - 0.75).abs() < 1e-5, "{label}: mod frame 32");
    assert!((main[48 * 2] - 1.00).abs() < 1e-5, "{label}: mod frame 48");

    let aux1 = outs[1].as_audio().expect("aux_out_1").as_raw();
    let aux2 = outs[2].as_audio().expect("aux_out_2").as_raw();
    let aux3 = outs[3].as_audio().expect("aux_out_3").as_raw();
    assert!((aux1[0] - 0.5).abs() < 1e-5, "{label}: aux_out_1 = 0.5");
    assert!((aux2[0] - 0.25).abs() < 1e-5, "{label}: aux_out_2 = 0.25");
    assert!((aux3[0]).abs() < 1e-6, "{label}: unused aux_out_3 silent");
}

#[test]
fn test_wave3b_real_os_crash_isolation_watchdog_and_pdc_drop_to_zero() {
    let _wb = WaitBoundGuard::acquire(Duration::from_millis(200));
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let transport = Transport::default();
    let ctx = make_context(&transport);

    for format in [PluginFormat::Clap, PluginFormat::Vst3, PluginFormat::Au] {
        let mut node = AnyOopNode::spawn(
            format,
            vec![
                CLI_TEST_LOOPBACK.to_string(),
                CLI_TEST_CRASH_AFTER.to_string(),
                "2".to_string(),
            ],
        );
        let pid = node.pid();
        let mut pool = AudioBufferPool::new();

        node.as_graph_node_mut()
            .set_parameter("gain", DataValue::Control(0.5));
        node.as_graph_node_mut()
            .set_parameter("latency_samples", DataValue::Control(256.0));

        // Block 1 & Block 2 complete normally; daemon exits right after block 2.
        for block_idx in 0..2 {
            let outs = node.as_graph_node_mut().process_buffer(
                make_stereo_input(&mut pool, 0.8, -0.6),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let out = outs[0].as_audio().expect("audio_out").as_raw();
            assert!(
                (out[0] - 0.4).abs() < 1e-5,
                "{format}: block {block_idx} expected 0.4"
            );
            assert_eq!(node.as_graph_node_mut().latency_samples(), 256);
        }

        // Wait for ProcessWatchdog to observe OS process death asynchronously.
        let wd_deadline = Instant::now() + Duration::from_secs(3);
        while !(node.host().is_crashed() && node.host().is_bypassed()) {
            assert!(
                Instant::now() < wd_deadline,
                "{format}: ProcessWatchdog did not detect crash of pid {pid}"
            );
            thread::sleep(Duration::from_millis(5));
        }

        // Latency must drop immediately to 0 for automatic PDC recalculation.
        assert_eq!(
            node.as_graph_node_mut().latency_samples(),
            0,
            "{format}: crashed plugin must report 0 latency"
        );

        // Subsequent blocks bypass cleanly with zero RT timeouts.
        let bypass_start = Instant::now();
        for _ in 0..10 {
            let outs = node.as_graph_node_mut().process_buffer(
                make_stereo_input(&mut pool, 0.8, -0.6),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let out = outs[0].as_audio().expect("passthrough audio").as_raw();
            assert!((out[0] - 0.8).abs() < 1e-6 && (out[1] - (-0.6)).abs() < 1e-6);
        }
        assert!(
            bypass_start.elapsed() < Duration::from_millis(20),
            "{format}: crashed host bypass must incur 0 RT timeouts"
        );

        // One-shot crash StatusUpdate::RuntimeError emitted via poll_status().
        let status = node
            .as_graph_node_mut()
            .poll_status()
            .expect("crash StatusUpdate expected");
        match status {
            StatusUpdate::RuntimeError(msg) => {
                assert!(msg.contains("crashed"), "{format}: unexpected msg: {msg}");
            }
            other => panic!("{format}: expected RuntimeError, got {other:?}"),
        }

        drop(node);
        #[cfg(unix)]
        assert_reaped_with_zero_zombies(pid, Duration::from_secs(3));
    }
}

#[test]
fn test_wave3b_real_hung_host_isolation_fast_bypass_and_async_reaper() {
    let _wb = WaitBoundGuard::acquire(Duration::from_millis(20));
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let transport = Transport::default();
    let ctx = make_context(&transport);

    for format in [PluginFormat::Clap, PluginFormat::Vst3, PluginFormat::Au] {
        let mut node = AnyOopNode::spawn(
            format,
            vec![
                CLI_TEST_LOOPBACK.to_string(),
                CLI_TEST_HANG_AFTER.to_string(),
                "2".to_string(),
            ],
        );
        #[cfg(unix)]
        let pid = node.pid();
        let mut pool = AudioBufferPool::new();

        node.as_graph_node_mut()
            .set_parameter("gain", DataValue::Control(0.5));
        node.as_graph_node_mut()
            .set_parameter("latency_samples", DataValue::Control(192.0));

        for _ in 0..2 {
            let outs = node.as_graph_node_mut().process_buffer(
                make_stereo_input(&mut pool, 0.8, -0.4),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            assert!((outs[0].as_audio().expect("audio").as_raw()[0] - 0.4).abs() < 1e-5);
        }
        assert_eq!(node.as_graph_node_mut().latency_samples(), 192);

        // Consecutive timeouts trigger permanent hung-host bypass isolation.
        for _ in 0..MAX_CONSECUTIVE_BLOCK_TIMEOUTS {
            let outs = node.as_graph_node_mut().process_buffer(
                make_stereo_input(&mut pool, 0.8, -0.4),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let out = outs[0].as_audio().expect("bypass audio").as_raw();
            assert!((out[0] - 0.8).abs() < 1e-6);
        }
        assert!(node.host().is_hung() && node.host().is_bypassed());
        assert_eq!(node.as_graph_node_mut().latency_samples(), 0);

        let status = node
            .as_graph_node_mut()
            .poll_status()
            .expect("hung StatusUpdate expected");
        match status {
            StatusUpdate::RuntimeError(msg) => {
                assert!(msg.contains("hung"), "{format}: unexpected msg: {msg}");
            }
            other => panic!("{format}: expected RuntimeError, got {other:?}"),
        }

        // Subsequent blocks must bypass instantaneously (< 100 µs/block).
        let fast_blocks: u32 = 50;
        let fast_start = Instant::now();
        for _ in 0..fast_blocks {
            let outs = node.as_graph_node_mut().process_buffer(
                make_stereo_input(&mut pool, 0.8, -0.4),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            assert!((outs[0].as_audio().expect("audio").as_raw()[0] - 0.8).abs() < 1e-6);
        }
        let avg_us = fast_start.elapsed().as_micros() / u128::from(fast_blocks);
        assert!(
            avg_us < 100,
            "{format}: hung host bypass averaged {avg_us} µs/block (expected < 100 µs)"
        );

        // Drop returns immediately; async reaper escalates to SIGKILL and leaves zero zombies.
        let drop_start = Instant::now();
        drop(node);
        assert!(
            drop_start.elapsed() < Duration::from_millis(50),
            "{format}: async reaper drop blocked"
        );
        #[cfg(unix)]
        assert_reaped_with_zero_zombies(pid, Duration::from_secs(3));
    }
}

#[test]
fn test_wave3b_isolated_scanner_valid_and_missing_paths_all_three_daemons() {
    for (format, missing_ext) in [
        (PluginFormat::Clap, "clap"),
        (PluginFormat::Vst3, "vst3"),
        (PluginFormat::Au, "component"),
    ] {
        let bin = daemon_binary_for(format);

        // 1. Valid deterministic test spec -> full typed ScannedPluginMetadata.
        let valid = scan_plugin_out_of_process(
            &bin,
            format,
            Path::new(LOOPBACK_SPEC),
            DEFAULT_CONTROL_RPC_TIMEOUT,
        )
        .unwrap_or_else(|err| panic!("{format}: scan on loopback spec failed: {err}"));
        assert_eq!(valid.format, format);
        assert_eq!(valid.audio_inputs, 2);
        assert_eq!(valid.audio_outputs, 2);
        assert_eq!(valid.aux_out_buses, 4);
        assert!(valid.has_midi_input);
        assert!(valid.has_midi_output);
        assert!(valid.has_gui);
        assert_eq!(valid.parameters.len(), 4);
        assert!(
            valid.errors.is_empty(),
            "{format}: unexpected scan errors: {:?}",
            valid.errors
        );

        // 2. Nonexistent plugin path -> clean structured PluginScanDiagnostic.
        let missing_path = PathBuf::from(format!("/nonexistent/wave3b_missing.{missing_ext}"));
        let missing =
            scan_plugin_out_of_process(&bin, format, &missing_path, DEFAULT_CONTROL_RPC_TIMEOUT)
                .unwrap_or_else(|err| panic!("{format}: scan on missing path failed: {err}"));
        assert_eq!(missing.format, format);
        assert!(
            !missing.errors.is_empty(),
            "{format}: expected structured PluginScanDiagnostic for missing plugin"
        );
        assert_ne!(missing.errors[0].message, "");
        assert_eq!(
            missing.errors[0].bundle_path.as_deref(),
            Some(missing_path.to_string_lossy().as_ref())
        );
    }
}
