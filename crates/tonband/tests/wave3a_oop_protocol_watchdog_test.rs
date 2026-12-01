//! Wave 3 Track 3A integration tests covering SSOT `SHM_STATE_RESERVED_SIZE`,
//! typed binary SHM layout & SPSC rings, dual kernel `EventPair` isolation,
//! period-scaled timeouts, global OS `ProcessWatchdog`, unified
//! `OutOfProcessPluginHost` loopback/hung isolation/async reaper, and isolated scanner.

#![cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]

#[cfg(unix)]
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use tonband::modules::plugin_host_common::{
    AttachedHostParts, AudioBlockInput, AudioBlockOutput, DEFAULT_AUDIO_RATE_MOD_STRIDE,
    DEFAULT_CONTROL_RPC_TIMEOUT, MAX_CONSECUTIVE_BLOCK_TIMEOUTS, OutOfProcessPluginHost,
    PluginFailureReason, PluginHostSpawnConfig, PluginParamDescriptor, PluginScanDiagnostic,
    PluginScanEnvelope, PluginScanError, PluginTransportError, ProcessWatchdog, ResizePortsParams,
    ScannedParamInfo, ScannedPluginMetadata, ShowGuiParams, scan_plugin_out_of_process,
    with_plugin_daemon_sandbox,
};
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{NoteExpression, Transport},
    modules::plugin_host_common::{
        DEFAULT_PLUGIN_WAIT_BOUND, DualKernelEvents, EventWaitError, KernelEventPair,
        MAX_MOD_SLOTS, MAX_PLANAR_CHANNELS, MAX_PLANAR_FRAMES, PARAM_ECHO_FLAG_GESTURE_BEGIN,
        PARAM_IN_RING_CAPACITY, PLUGIN_SHM_MAGIC, PLUGIN_SHM_TOTAL_SIZE, PLUGIN_SHM_VERSION,
        PluginControlRequest, PluginControlStatus, PluginFormat, PluginGuiMode, PluginGuiParentApi,
        PluginShmDaemonView, PluginShmHeader, PluginShmHostView, PluginShmLayout, PluginShmView,
        ProtocolError, SHM_CTRL_SCRATCH_SIZE, SHM_STATE_RESERVED_SIZE, ShmInitParams, ShmMidiEvent,
        ShmParamEcho, ShmParamEvent, ShmTransport, init_plugin_shm, plugin_wait_bound_for_period,
        plugin_wait_timeout, reset_plugin_wait_bound, set_plugin_wait_bound,
        shm_state_reserved_size, wait_block_response,
    },
    shm::{self, ShmRingBuffer},
};

static WAIT_BOUND_LOCK: Mutex<()> = Mutex::new(());

struct WaitBoundGuard<'a> {
    _lock: std::sync::MutexGuard<'a, ()>,
}

impl WaitBoundGuard<'_> {
    fn acquire() -> Self {
        let lock = WAIT_BOUND_LOCK
            .lock()
            .expect("WAIT_BOUND_LOCK should not be poisoned");
        reset_plugin_wait_bound();
        Self { _lock: lock }
    }
}

impl Drop for WaitBoundGuard<'_> {
    fn drop(&mut self) {
        reset_plugin_wait_bound();
    }
}

#[cfg(unix)]
fn spawn_sleep_child(seconds: u32) -> std::process::Child {
    std::process::Command::new("sleep")
        .arg(seconds.to_string())
        .spawn()
        .expect("spawn sleep child")
}

#[cfg(unix)]
fn write_executable_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, body).expect("write test script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod test script");
    path
}

#[cfg(unix)]
fn is_process_alive(pid: u32) -> bool {
    // SAFETY: `kill(pid, 0)` checks PID existence without delivering a signal.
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

const fn default_init_params(max_block_size: usize) -> ShmInitParams {
    ShmInitParams {
        sample_rate: 48_000.0,
        max_block_size,
        num_in_channels: 2,
        num_out_channels: 2,
        aux_out_buses: 0,
        sidechain_in_channels: 0,
    }
}

#[test]
fn test_shm_state_reserved_size_ssot_is_4_mib() {
    const EXPECTED_FOUR_MIB: usize = 4 * 1024 * 1024;
    assert_eq!(shm::SHM_STATE_RESERVED_SIZE, EXPECTED_FOUR_MIB);
    assert_eq!(SHM_STATE_RESERVED_SIZE, shm::SHM_STATE_RESERVED_SIZE);
    assert_eq!(SHM_CTRL_SCRATCH_SIZE, shm::SHM_STATE_RESERVED_SIZE);
    assert_eq!(
        PluginShmLayout::DEFAULT.ctrl_scratch_size,
        EXPECTED_FOUR_MIB
    );
    assert_eq!(shm_state_reserved_size(16 * 1024 * 1024), EXPECTED_FOUR_MIB);
    let eight_mib = 8 * 1024 * 1024;
    let reserved = shm_state_reserved_size(eight_mib);
    assert!(reserved > 0 && reserved <= eight_mib / 2);
}

#[test]
fn test_plugin_shm_layout_bounds_disjointness_and_validation() {
    let layout = PluginShmLayout::DEFAULT;
    assert_eq!(PLUGIN_SHM_TOTAL_SIZE, layout.total_size);
    assert_eq!(layout.header_offset, 0);
    assert_eq!(layout.total_size % 4096, 0);
    assert_eq!(layout.max_channels, MAX_PLANAR_CHANNELS);
    assert_eq!(layout.max_frames, MAX_PLANAR_FRAMES);
    assert_eq!(layout.max_mod_slots, MAX_MOD_SLOTS);

    for offset in [
        layout.param_in_ring_offset,
        layout.param_echo_ring_offset,
        layout.midi_in_ring_offset,
        layout.midi_out_ring_offset,
        layout.audio_in_offset,
        layout.audio_out_offset,
        layout.mod_slab_offset,
        layout.ctrl_scratch_offset,
    ] {
        assert_eq!(offset % 64, 0, "region offset {offset} must be 64B-aligned");
    }
    assert!(layout.header_offset < layout.param_in_ring_offset);
    assert!(layout.param_in_ring_offset < layout.param_echo_ring_offset);
    assert!(layout.param_echo_ring_offset < layout.midi_in_ring_offset);
    assert!(layout.midi_in_ring_offset < layout.midi_out_ring_offset);
    assert!(layout.midi_out_ring_offset < layout.audio_in_offset);
    assert!(layout.audio_in_offset + layout.audio_in_bytes <= layout.audio_out_offset);
    assert!(layout.audio_out_offset + layout.audio_out_bytes <= layout.mod_slab_offset);
    assert!(layout.mod_slab_offset + layout.mod_slab_bytes <= layout.ctrl_scratch_offset);
    assert!(layout.ctrl_scratch_offset + layout.ctrl_scratch_size <= layout.total_size);

    let ch0 = layout
        .audio_in_channel_range(0, MAX_PLANAR_FRAMES)
        .expect("ch0");
    let ch1 = layout
        .audio_in_channel_range(1, MAX_PLANAR_FRAMES)
        .expect("ch1");
    assert_eq!(ch0.end, ch1.start);
    assert!(
        layout
            .audio_in_channel_range(MAX_PLANAR_CHANNELS, 64)
            .is_none()
    );
    assert!(
        layout
            .audio_in_channel_range(0, MAX_PLANAR_FRAMES + 1)
            .is_none()
    );
    assert!(layout.mod_slot_range(MAX_MOD_SLOTS, 64).is_none());
    assert!(
        layout
            .ctrl_scratch_range(SHM_CTRL_SCRATCH_SIZE + 1)
            .is_none()
    );

    assert!(PluginShmLayout::compute(0, 128, 4, 4096).is_none());
    assert!(PluginShmLayout::compute(2, 0, 4, 4096).is_none());
    assert!(PluginShmLayout::compute(2, 128, 0, 4096).is_none());
    assert!(PluginShmLayout::compute(2, 128, MAX_MOD_SLOTS + 1, 4096).is_none());
    assert!(PluginShmLayout::compute(usize::MAX, MAX_PLANAR_FRAMES, 1, 4096).is_none());
    assert!(PluginShmLayout::compute(2, 128, 1, usize::MAX).is_none());

    let small_layout = PluginShmLayout::compute(2, 64, 2, 4096).expect("small layout");
    let mut backing = vec![0u64; small_layout.total_size / 8];
    let bytes = bytemuck::cast_slice_mut::<u64, u8>(&mut backing);
    assert!(matches!(
        PluginShmView::attach(&bytes[..64], small_layout),
        Err(ProtocolError::BufferTooSmall { .. })
    ));
    assert!(matches!(
        PluginShmView::attach(bytes, small_layout),
        Err(ProtocolError::InvalidMagic {
            found: 0,
            expected: PLUGIN_SHM_MAGIC
        })
    ));
    init_plugin_shm(bytes, small_layout, default_init_params(64)).expect("init_plugin_shm");
    assert!(PluginShmView::attach(bytes, small_layout).is_ok());

    bytes[4..8].copy_from_slice(&999u32.to_ne_bytes());
    assert!(matches!(
        PluginShmView::attach(bytes, small_layout),
        Err(ProtocolError::UnsupportedVersion {
            found: 999,
            expected: PLUGIN_SHM_VERSION
        })
    ));
}

#[test]
fn test_shm_spsc_rings_concurrent_roundtrip_backpressure_and_atomics() {
    const TOTAL_EVENTS: usize = PARAM_IN_RING_CAPACITY * 3 + 37;
    let layout = PluginShmLayout::compute(4, 256, 4, 64 * 1024).expect("compact layout");
    let mut host_shm =
        ShmRingBuffer::create("wave3a_rings", layout.total_size).expect("create SHM");
    init_plugin_shm(&mut host_shm, layout, default_init_params(256)).expect("init SHM");
    let daemon_shm = ShmRingBuffer::open(&host_shm.name, layout.total_size).expect("open SHM");

    // 1. Full-ring backpressure and FIFO ordering.
    {
        let host = PluginShmHostView::attach(&host_shm, layout).expect("host view");
        let daemon = PluginShmDaemonView::attach(&daemon_shm, layout).expect("daemon view");
        let mut tx = host.param_in_producer();
        let mut rx = daemon.param_in_consumer();
        for i in 0..PARAM_IN_RING_CAPACITY {
            let ev = ShmParamEvent {
                param_id: i as u32,
                sample_offset: (i % 256) as u32,
                value: i as f64 * 0.125,
            };
            assert!(tx.try_push(ev).is_ok(), "push {i} must fit");
        }
        let overflow = ShmParamEvent {
            param_id: 99_999,
            sample_offset: 7,
            value: 0.75,
        };
        assert_eq!(tx.try_push(overflow), Err(overflow));
        for i in 0..PARAM_IN_RING_CAPACITY {
            let popped = rx.try_pop().expect("queued event");
            assert_eq!(popped.param_id, i as u32);
            assert_eq!(popped.sample_offset, (i % 256) as u32);
            assert_eq!(popped.value.to_bits(), (i as f64 * 0.125).to_bits());
        }
        assert!(rx.try_pop().is_none());
    }

    // 2. Concurrent multi-wraparound round-trip across all four SPSC rings.
    let daemon_shm_name = host_shm.name.clone();
    let worker = thread::spawn(move || {
        let peer = ShmRingBuffer::open(&daemon_shm_name, layout.total_size).expect("peer SHM");
        let daemon = PluginShmDaemonView::attach(&peer, layout).expect("peer daemon view");
        let (mut p_rx, mut p_tx) = (daemon.param_in_consumer(), daemon.param_echo_producer());
        let (mut m_rx, mut m_tx) = (daemon.midi_in_consumer(), daemon.midi_out_producer());
        let (mut seen_p, mut seen_m) = (0usize, 0usize);
        while seen_p < TOTAL_EVENTS || seen_m < TOTAL_EVENTS {
            if let Some(ev) = p_rx.try_pop() {
                let echo = ShmParamEcho {
                    param_id: ev.param_id,
                    flags: PARAM_ECHO_FLAG_GESTURE_BEGIN,
                    value: ev.value * 2.0,
                };
                while p_tx.try_push(echo).is_err() {
                    thread::yield_now();
                }
                seen_p += 1;
            }
            if let Some(m) = m_rx.try_pop() {
                while m_tx.try_push(m).is_err() {
                    thread::yield_now();
                }
                seen_m += 1;
            }
        }
    });

    let host = PluginShmHostView::attach(&host_shm, layout).expect("host view");
    let (mut p_tx, mut p_rx) = (host.param_in_producer(), host.param_echo_consumer());
    let (mut m_tx, mut m_rx) = (host.midi_in_producer(), host.midi_out_consumer());
    let (mut sent_p, mut recv_p, mut sent_m, mut recv_m) = (0, 0, 0, 0);
    while recv_p < TOTAL_EVENTS || recv_m < TOTAL_EVENTS {
        if sent_p < TOTAL_EVENTS {
            let ev = ShmParamEvent {
                param_id: sent_p as u32,
                sample_offset: (sent_p % 64) as u32,
                value: sent_p as f64 * 0.25,
            };
            if p_tx.try_push(ev).is_ok() {
                sent_p += 1;
            }
        }
        if sent_m < TOTAL_EVENTS {
            let timed = if sent_m % 2 == 0 {
                TimedMidiEvent {
                    timing: (sent_m % 128) as u32,
                    event: MidiEvent::NoteOn {
                        channel: (sent_m % 16) as u8,
                        note: 60,
                        velocity: 1.0,
                    },
                }
            } else {
                TimedMidiEvent {
                    timing: (sent_m % 128) as u32,
                    event: MidiEvent::NoteExpression {
                        channel: 2,
                        note: 64,
                        expression: NoteExpression::Brightness(0.5),
                    },
                }
            };
            let wire = ShmMidiEvent::from_timed_midi_event(&timed, 0);
            if m_tx.try_push(wire).is_ok() {
                sent_m += 1;
            }
        }
        if let Some(echo) = p_rx.try_pop() {
            assert_eq!(echo.param_id, recv_p as u32);
            assert_eq!(echo.flags, PARAM_ECHO_FLAG_GESTURE_BEGIN);
            assert_eq!(echo.value.to_bits(), (recv_p as f64 * 0.5).to_bits());
            recv_p += 1;
        }
        if let Some(out_m) = m_rx.try_pop() {
            let decoded = out_m.to_timed_midi_event().expect("decode MIDI/MPE");
            assert_eq!(decoded.timing, (recv_m % 128) as u32);
            if recv_m % 2 == 1 {
                assert!(matches!(
                    decoded.event,
                    MidiEvent::NoteExpression {
                        channel: 2,
                        note: 64,
                        expression: NoteExpression::Brightness(_)
                    }
                ));
            }
            recv_m += 1;
        }
    }
    worker.join().expect("ring worker joined");

    // 3. Transport snapshot & typed header atomics (`latency_samples`, `tail_samples`, `state_dirty`).
    let mut tr = Transport::default();
    tr.playing = true;
    tr.recording = true;
    tr.position_samples = 96_000;
    tr.bpm = 132.5;
    tr.bar_beat = 12.25;
    tr.loop_enabled = true;
    tr.loop_start = 4.0;
    tr.loop_end = 16.0;
    let shm_tr = ShmTransport::from_engine_transport(&tr);
    host.header().write_transport(shm_tr);

    let daemon = PluginShmDaemonView::attach(&daemon_shm, layout).expect("daemon view");
    let observed = daemon.header().read_transport();
    assert_eq!(observed, shm_tr);
    assert!(observed.is_playing() && observed.is_recording() && observed.is_loop_enabled());
    assert_eq!(observed.sample_pos, 96_000);
    assert!((observed.bpm() - 132.5).abs() < 1e-6);

    daemon
        .header()
        .latency_samples
        .store(384, Ordering::Release);
    daemon.header().tail_samples.store(1024, Ordering::Release);
    assert!(!host.header().take_state_dirty());
    daemon.header().state_dirty.store(1, Ordering::Release);
    assert_eq!(host.header().latency_samples(), 384);
    assert_eq!(host.header().tail_samples(), 1024);
    assert!(host.header().take_state_dirty());
    assert!(!host.header().take_state_dirty());
}

#[test]
fn test_dual_kernel_event_pair_isolation_and_early_completion() {
    // 1. Early completion before wait is retained and consumed exactly once.
    let pair = KernelEventPair::new().expect("create KernelEventPair");
    let counter = AtomicU32::new(7);
    counter.fetch_add(1, Ordering::Release);
    pair.signal_daw().expect("signal early completion");
    wait_block_response(&counter, 7, &pair, Duration::from_millis(100))
        .expect("early completion must satisfy wait");
    assert!(matches!(
        wait_block_response(&counter, 8, &pair, Duration::from_millis(20)),
        Err(EventWaitError::TimedOut)
    ));

    // 2. Spamming `dual.control` never falsely wakes `wait_block_response` on `dual.audio`.
    let dual = Arc::new(DualKernelEvents::new().expect("create DualKernelEvents"));
    let block_counter = Arc::new(AtomicU32::new(0));
    let dual_spam = Arc::clone(&dual);
    let spammer = thread::spawn(move || {
        for _ in 0..100 {
            dual_spam.control.signal_daw().expect("spam control");
            thread::sleep(Duration::from_micros(300));
        }
    });

    let start = Instant::now();
    let res = wait_block_response(&block_counter, 0, &dual.audio, Duration::from_millis(60));
    assert!(matches!(res, Err(EventWaitError::TimedOut)));
    assert!(start.elapsed() >= Duration::from_millis(50));
    spammer.join().expect("spammer joined");
    dual.control
        .wait_host(Duration::from_millis(50))
        .expect("control retained signals");

    let dual_wake = Arc::clone(&dual);
    let counter_wake = Arc::clone(&block_counter);
    let waker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(15));
        counter_wake.fetch_add(1, Ordering::Release);
        dual_wake
            .audio
            .signal_daw()
            .expect("signal audio completion");
    });
    wait_block_response(&block_counter, 0, &dual.audio, Duration::from_secs(2))
        .expect("audio completion must wake wait");
    assert_eq!(block_counter.load(Ordering::Acquire), 1);
    waker.join().expect("waker joined");
}

#[test]
fn test_period_scaled_plugin_wait_bound_math() {
    let _guard = WaitBoundGuard::acquire();
    assert_eq!(
        plugin_wait_bound_for_period(128, 48_000),
        Duration::from_nanos(5_333_333)
    );
    assert_eq!(
        plugin_wait_bound_for_period(512, 48_000),
        Duration::from_nanos(21_333_333)
    );
    assert_eq!(
        plugin_wait_bound_for_period(4096, 48_000),
        DEFAULT_PLUGIN_WAIT_BOUND
    );
    assert_eq!(
        plugin_wait_bound_for_period(0, 48_000),
        DEFAULT_PLUGIN_WAIT_BOUND
    );
    assert_eq!(
        plugin_wait_bound_for_period(256, 0),
        DEFAULT_PLUGIN_WAIT_BOUND
    );

    let b512 = plugin_wait_bound_for_period(512, 48_000);
    set_plugin_wait_bound(b512);
    assert_eq!(plugin_wait_timeout(), b512);
    reset_plugin_wait_bound();
    assert_eq!(plugin_wait_timeout(), DEFAULT_PLUGIN_WAIT_BOUND);
}

#[cfg(unix)]
#[test]
fn test_process_watchdog_real_child_sigkill_and_clean_disarm() {
    let watchdog = ProcessWatchdog::global();

    // 1. Unexpected SIGKILL flips both `bypassed` and `crashed` within < 200 ms.
    let mut child = spawn_sleep_child(30);
    let bypassed = Arc::new(AtomicBool::new(false));
    let crashed = Arc::new(AtomicBool::new(false));
    let guard = watchdog.register(child.id(), Arc::clone(&bypassed), Arc::clone(&crashed));
    assert_eq!(guard.pid(), child.id());
    assert!(guard.is_active());

    let kill_time = Instant::now();
    child.kill().expect("SIGKILL watched child");
    while !(bypassed.load(Ordering::Acquire) && crashed.load(Ordering::Acquire)) {
        assert!(
            kill_time.elapsed() < Duration::from_millis(200),
            "watchdog missed SIGKILL"
        );
        thread::sleep(Duration::from_millis(2));
    }
    let _status = child.wait().expect("reap killed child");
    drop(guard);

    // 2. Dropping `WatchdogGuard` before planned exit leaves flags false.
    let mut clean_child = spawn_sleep_child(30);
    let clean_bypassed = Arc::new(AtomicBool::new(false));
    let clean_crashed = Arc::new(AtomicBool::new(false));
    let clean_guard = watchdog.register(
        clean_child.id(),
        Arc::clone(&clean_bypassed),
        Arc::clone(&clean_crashed),
    );
    drop(clean_guard);
    clean_child.kill().expect("terminate disarmed child");
    let _clean_status = clean_child.wait().expect("reap disarmed child");
    thread::sleep(Duration::from_millis(50));
    assert!(!clean_bypassed.load(Ordering::Acquire));
    assert!(!clean_crashed.load(Ordering::Acquire));
}

#[cfg(unix)]
fn spawn_loopback_audio_daemon(
    shm_name: String,
    layout: PluginShmLayout,
    events: KernelEventPair,
    simulate_hang: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let peer_shm = ShmRingBuffer::open(&shm_name, layout.total_size).expect("audio peer SHM");
        let mut daemon = PluginShmDaemonView::attach(&peer_shm, layout).expect("audio daemon view");
        let mut gain = 0.5_f32;

        while !stop.load(Ordering::Acquire) {
            match events.wait_daw(Duration::from_millis(20)) {
                Ok(()) => {}
                Err(EventWaitError::TimedOut) => continue,
                Err(EventWaitError::Disconnected | EventWaitError::InvalidEndpoint) => break,
                Err(EventWaitError::Io(err)) => panic!("audio daemon wait error: {err}"),
            }
            if daemon.header().is_shutdown_requested() {
                break;
            }
            if simulate_hang.load(Ordering::Acquire) {
                continue;
            }
            let (mut p_rx, mut p_tx) = (daemon.param_in_consumer(), daemon.param_echo_producer());
            while let Some(ev) = p_rx.try_pop() {
                if ev.param_id == 0 {
                    gain = ev.value as f32;
                }
                assert!(
                    p_tx.try_push(ShmParamEcho {
                        param_id: ev.param_id,
                        flags: 0,
                        value: ev.value
                    })
                    .is_ok()
                );
            }
            let (mut m_rx, mut m_tx) = (daemon.midi_in_consumer(), daemon.midi_out_producer());
            while let Some(mut m) = m_rx.try_pop() {
                m.data1 = m.data1.saturating_add(12);
                assert!(m_tx.try_push(m).is_ok());
            }
            let frames = daemon.header().block_size.load(Ordering::Acquire) as usize;
            let num_out = daemon.header().num_out_channels.load(Ordering::Acquire) as usize;
            let mod_count = daemon.header().mod_slot_count.load(Ordering::Acquire) as usize;
            for ch in 0..num_out {
                let in_s = daemon
                    .audio_in_channel(ch, frames)
                    .map_or_else(|| vec![0.0; frames], <[f32]>::to_vec);
                let mod_s = if mod_count > 0 {
                    daemon
                        .mod_slot(0, frames)
                        .map_or_else(|| vec![0.0; frames], <[f32]>::to_vec)
                } else {
                    vec![0.0; frames]
                };
                if let Some(out_s) = daemon.audio_out_channel_mut(ch, frames) {
                    for i in 0..frames {
                        out_s[i] = in_s[i] * (gain + mod_s[i]);
                    }
                }
            }
            let h = daemon.header();
            h.latency_samples.store(256, Ordering::Release);
            h.tail_samples.store(512, Ordering::Release);
            h.state_dirty.store(1, Ordering::Release);
            h.block_response_counter.fetch_add(1, Ordering::Release);
            events.signal_daw().expect("signal DAW audio completion");
        }
    })
}

#[cfg(unix)]
fn spawn_loopback_ctrl_daemon(
    shm_name: String,
    layout: PluginShmLayout,
    events: KernelEventPair,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        #[derive(serde::Serialize)]
        struct ParamsDto {
            parameters: Vec<PluginParamDescriptor>,
        }
        let peer_shm = ShmRingBuffer::open(&shm_name, layout.total_size).expect("ctrl peer SHM");
        let mut daemon = PluginShmDaemonView::attach(&peer_shm, layout).expect("ctrl daemon view");
        let mut stored_state = b"default-state".to_vec();

        while !stop.load(Ordering::Acquire) {
            match events.wait_daw(Duration::from_millis(20)) {
                Ok(()) => {}
                Err(EventWaitError::TimedOut) => continue,
                Err(EventWaitError::Disconnected | EventWaitError::InvalidEndpoint) => break,
                Err(EventWaitError::Io(err)) => panic!("ctrl daemon wait error: {err}"),
            }
            if daemon.header().is_shutdown_requested() {
                break;
            }
            let req = PluginControlRequest::from_u32(
                daemon.header().ctrl_request_type.load(Ordering::Acquire),
            );
            let req_len = daemon.header().ctrl_payload_len.load(Ordering::Acquire) as usize;
            let (status, resp_len) = match req {
                Some(PluginControlRequest::QueryParams) => {
                    let json = serde_json::to_vec(&ParamsDto {
                        parameters: vec![PluginParamDescriptor::new(0, "Gain", 0.0, 2.0, 1.0)],
                    })
                    .expect("serialize params");
                    daemon
                        .ctrl_scratch_mut(json.len())
                        .expect("scratch")
                        .copy_from_slice(&json);
                    (PluginControlStatus::Ok, json.len())
                }
                Some(PluginControlRequest::LoadState) => {
                    stored_state = daemon.ctrl_scratch(req_len).expect("load_state").to_vec();
                    (PluginControlStatus::Ok, 0)
                }
                Some(PluginControlRequest::SaveState) => {
                    daemon
                        .ctrl_scratch_mut(stored_state.len())
                        .expect("save_state")
                        .copy_from_slice(&stored_state);
                    (PluginControlStatus::Ok, stored_state.len())
                }
                Some(PluginControlRequest::ShowGui) => {
                    daemon.header().gui_width.store(800, Ordering::Release);
                    daemon.header().gui_height.store(600, Ordering::Release);
                    (PluginControlStatus::Ok, 0)
                }
                Some(
                    PluginControlRequest::HideGui
                    | PluginControlRequest::ResizePorts
                    | PluginControlRequest::QueryLatency,
                ) => (PluginControlStatus::Ok, 0),
                _ => (PluginControlStatus::Unsupported, 0),
            };
            daemon
                .header()
                .ctrl_payload_len
                .store(resp_len as u32, Ordering::Release);
            daemon
                .header()
                .ctrl_status
                .store(status.as_u32(), Ordering::Release);
            daemon
                .header()
                .ctrl_response_counter
                .fetch_add(1, Ordering::Release);
            events.signal_daw().expect("signal DAW ctrl completion");
        }
    })
}

#[cfg(unix)]
#[test]
fn test_oop_host_loopback_dsp_control_rpc_hung_isolation_and_async_reaper() {
    const FRAMES: usize = 64;
    const FAST_ITERS: u32 = 100;
    let _wait_guard = WaitBoundGuard::acquire();
    set_plugin_wait_bound(Duration::from_millis(25));

    let layout = PluginShmLayout::compute(4, 256, 4, 64 * 1024).expect("layout");
    let mut shm =
        ShmRingBuffer::create("wave3a_oop_loopback", layout.total_size).expect("create SHM");
    init_plugin_shm(&mut shm, layout, default_init_params(128)).expect("init SHM");
    let shm_name = shm.name.clone();

    let events = DualKernelEvents::new().expect("create dual events");
    let (ar, aw, cr, cw) = (
        events.audio.daemon_read_fd().expect("audio r"),
        events.audio.daemon_write_fd().expect("audio w"),
        events.control.daemon_read_fd().expect("ctrl r"),
        events.control.daemon_write_fd().expect("ctrl w"),
    );
    // SAFETY: Duplicates valid open pipe FDs for the in-process daemon threads.
    let (dar, daw, dcr, dcw) = unsafe {
        (
            libc::fcntl(ar, libc::F_DUPFD_CLOEXEC, 0),
            libc::fcntl(aw, libc::F_DUPFD_CLOEXEC, 0),
            libc::fcntl(cr, libc::F_DUPFD_CLOEXEC, 0),
            libc::fcntl(cw, libc::F_DUPFD_CLOEXEC, 0),
        )
    };
    assert!(dar >= 0 && daw >= 0 && dcr >= 0 && dcw >= 0);
    events.close_daemon_ends();

    let daemon_audio_ev = KernelEventPair::from_inherited_fds(dar, daw).expect("daemon audio ev");
    let daemon_ctrl_ev = KernelEventPair::from_inherited_fds(dcr, dcw).expect("daemon ctrl ev");
    let hung_child = spawn_sleep_child(60);
    let hung_child_pid = hung_child.id();

    let host = OutOfProcessPluginHost::attach(AttachedHostParts {
        format: PluginFormat::Clap,
        shm,
        layout,
        events,
        child: Some(hung_child),
        reaper_grace_period: Duration::from_millis(120),
        label: "Wave3A Loopback",
    })
    .expect("attach host");

    let simulate_hang = Arc::new(AtomicBool::new(false));
    let stop_threads = Arc::new(AtomicBool::new(false));
    let audio_thread = spawn_loopback_audio_daemon(
        shm_name.clone(),
        layout,
        daemon_audio_ev,
        Arc::clone(&simulate_hang),
        Arc::clone(&stop_threads),
    );
    let ctrl_thread =
        spawn_loopback_ctrl_daemon(shm_name, layout, daemon_ctrl_ev, Arc::clone(&stop_threads));

    // 1. Audio DSP + modulation + param echo + MIDI out + dynamic latency.
    let (in_l, in_r, mod_buf) = ([1.0_f32; FRAMES], [-0.5_f32; FRAMES], [0.25_f32; FRAMES]);
    let (mut out_l, mut out_r) = ([0.0_f32; FRAMES], [0.0_f32; FRAMES]);
    let mut param_echoes = [ShmParamEcho::default(); 8];
    let mut midi_out = [ShmMidiEvent::default(); 8];
    let input_midi = [ShmMidiEvent::from_timed_midi_event(
        &TimedMidiEvent {
            timing: 4,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.75,
            },
        },
        0,
    )];
    let input_params = [ShmParamEvent {
        param_id: 0,
        sample_offset: 0,
        value: 0.5,
    }];

    let res = host.process_audio_block(
        &AudioBlockInput {
            frames: FRAMES,
            sample_rate: 48_000.0,
            inputs: &[&in_l, &in_r],
            param_events: &input_params,
            midi_events: &input_midi,
            mod_slots: &[(0, &mod_buf)],
            mod_stride: DEFAULT_AUDIO_RATE_MOD_STRIDE,
            transport: ShmTransport::default(),
        },
        &mut AudioBlockOutput {
            outputs: &mut [&mut out_l, &mut out_r],
            param_echoes: &mut param_echoes,
            midi_out: &mut midi_out,
        },
    );
    assert!(!res.bypassed && res.state_dirty);
    assert_eq!((res.param_echo_count, res.midi_out_count), (1, 1));
    assert_eq!((res.latency_samples, res.tail_samples), (256, 512));
    assert_eq!(midi_out[0].data1, 72);
    assert!((out_l[0] - 0.75).abs() < 1e-6 && (out_r[0] - (-0.375)).abs() < 1e-6);

    // 2. Off-RT control RPCs on isolated `ctrl_events`.
    assert_eq!(
        host.query_params(DEFAULT_CONTROL_RPC_TIMEOUT)
            .expect("query_params")[0]
            .name,
        "Gain"
    );
    let custom_state = b"custom-synth-patch-blob-42";
    host.load_state(custom_state, DEFAULT_CONTROL_RPC_TIMEOUT)
        .expect("load_state");
    assert_eq!(
        host.save_state(DEFAULT_CONTROL_RPC_TIMEOUT)
            .expect("save_state"),
        custom_state
    );
    assert_eq!(
        host.show_gui(
            ShowGuiParams {
                mode: PluginGuiMode::Embedded,
                parent_api: PluginGuiParentApi::X11,
                parent_window: 0xDEAD_BEEF,
                width: 640,
                height: 480,
            },
            DEFAULT_CONTROL_RPC_TIMEOUT,
        )
        .expect("show_gui"),
        (800, 600)
    );
    host.hide_gui(DEFAULT_CONTROL_RPC_TIMEOUT)
        .expect("hide_gui");
    host.resize_ports(
        ResizePortsParams {
            num_in_channels: 2,
            num_out_channels: 4,
            aux_out_buses: 1,
            sidechain_in_channels: 0,
        },
        DEFAULT_CONTROL_RPC_TIMEOUT,
    )
    .expect("resize_ports");
    assert_eq!(
        host.query_latency(DEFAULT_CONTROL_RPC_TIMEOUT)
            .expect("query_latency"),
        256
    );

    // 3. Consecutive-timeout hung-host isolation (3 timeouts -> permanently bypassed).
    simulate_hang.store(true, Ordering::Release);
    for _ in 0..MAX_CONSECUTIVE_BLOCK_TIMEOUTS {
        let r = host.process_audio_block(
            &AudioBlockInput {
                frames: FRAMES,
                sample_rate: 48_000.0,
                inputs: &[&in_l, &in_r],
                param_events: &[],
                midi_events: &[],
                mod_slots: &[],
                mod_stride: DEFAULT_AUDIO_RATE_MOD_STRIDE,
                transport: ShmTransport::default(),
            },
            &mut AudioBlockOutput {
                outputs: &mut [&mut out_l, &mut out_r],
                param_echoes: &mut param_echoes,
                midi_out: &mut midi_out,
            },
        );
        assert!(r.bypassed && (out_l[0] - 1.0).abs() < 1e-6);
    }
    assert!(host.is_hung() && host.is_bypassed());
    assert_eq!(
        host.take_crash_or_hang_event(),
        Some(PluginFailureReason::HostHung {
            consecutive_timeouts: MAX_CONSECUTIVE_BLOCK_TIMEOUTS
        })
    );
    assert_eq!(host.take_crash_or_hang_event(), None);

    // Block 4+: must bypass with zero syscalls in < 50 µs/block instead of stalling 25 ms.
    let fast_start = Instant::now();
    for _ in 0..FAST_ITERS {
        let r = host.process_audio_block(
            &AudioBlockInput {
                frames: FRAMES,
                sample_rate: 48_000.0,
                inputs: &[&in_l, &in_r],
                param_events: &[],
                midi_events: &[],
                mod_slots: &[],
                mod_stride: DEFAULT_AUDIO_RATE_MOD_STRIDE,
                transport: ShmTransport::default(),
            },
            &mut AudioBlockOutput {
                outputs: &mut [&mut out_l, &mut out_r],
                param_echoes: &mut param_echoes,
                midi_out: &mut midi_out,
            },
        );
        assert!(r.bypassed);
    }
    let avg_us = fast_start.elapsed().as_micros() / u128::from(FAST_ITERS);
    assert!(
        avg_us < 50,
        "isolated hung host took {avg_us} µs/block; expected < 50 µs"
    );

    // 4. Non-blocking async reaper on `Drop`: returns immediately & reaps hung child with zero zombies.
    let drop_start = Instant::now();
    drop(host);
    assert!(drop_start.elapsed() < Duration::from_millis(50));
    stop_threads.store(true, Ordering::Release);
    audio_thread.join().expect("audio daemon joined");
    ctrl_thread.join().expect("ctrl daemon joined");

    let reap_deadline = Instant::now() + Duration::from_secs(3);
    while is_process_alive(hung_child_pid) || is_process_zombie(hung_child_pid) {
        assert!(
            Instant::now() < reap_deadline,
            "reaper leaked pid {hung_child_pid}"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(unix)]
#[test]
fn test_oop_host_spawn_fails_fast_on_early_crash_and_timeout_cleans_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let crash_script = write_executable_script(dir.path(), "crash_host.sh", "#!/bin/sh\nexit 7\n");
    let mut crash_cfg =
        PluginHostSpawnConfig::new(PluginFormat::Vst3, crash_script, "test.vst3", 48_000.0, 256);
    crash_cfg.ready_timeout = Duration::from_secs(10);

    let start = Instant::now();
    assert!(matches!(
        OutOfProcessPluginHost::spawn(crash_cfg),
        Err(PluginTransportError::ExitedBeforeReady { status: Some(7) })
    ));
    assert!(start.elapsed() < Duration::from_secs(2));

    let hang_script =
        write_executable_script(dir.path(), "hang_host.sh", "#!/bin/sh\nexec sleep 30\n");
    let mut hang_cfg = PluginHostSpawnConfig::new(
        PluginFormat::Au,
        hang_script,
        "test.component",
        48_000.0,
        256,
    );
    hang_cfg.ready_timeout = Duration::from_millis(80);
    assert!(matches!(
        OutOfProcessPluginHost::spawn(hang_cfg),
        Err(PluginTransportError::ReadyTimeout { .. })
    ));

    let sandbox_res = with_plugin_daemon_sandbox(|| {
        OutOfProcessPluginHost::spawn(PluginHostSpawnConfig::new(
            PluginFormat::Clap,
            PathBuf::from("/bin/false"),
            "test.clap",
            48_000.0,
            256,
        ))
    });
    assert!(matches!(
        sandbox_res,
        Err(PluginTransportError::SandboxBlocked)
    ));
}

#[cfg(unix)]
#[test]
fn test_isolated_oop_plugin_scanner_envelope_crash_and_timeout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fake_plugin = dir.path().join("DemoSynth.clap");

    let envelope = PluginScanEnvelope {
        data: ScannedPluginMetadata {
            format: PluginFormat::Clap,
            id: "com.example.demosynth".to_string(),
            name: "Demo Synth".to_string(),
            vendor: "Example Audio".to_string(),
            version: "1.2.3".to_string(),
            category: "Instrument|Synth".to_string(),
            path: fake_plugin.to_string_lossy().into_owned(),
            audio_inputs: 0,
            audio_outputs: 2,
            aux_out_buses: 1,
            sidechain_inputs: 0,
            has_midi_input: true,
            has_midi_output: false,
            has_gui: true,
            latency_samples: 64,
            parameters: vec![ScannedParamInfo {
                id: 1,
                name: "Filter Cutoff".to_string(),
                module: "Filter".to_string(),
                min: 20.0,
                max: 20_000.0,
                default_value: 1_200.0,
                step_count: 0,
                automatable: true,
            }],
            errors: Vec::new(),
            warnings: Vec::new(),
        },
        errors: vec![PluginScanDiagnostic {
            message: "optional extension missing".to_string(),
            plugin_id: Some("com.example.demosynth".to_string()),
            plugin_name: Some("Demo Synth".to_string()),
            bundle_path: None,
        }],
        warnings: vec![PluginScanDiagnostic {
            message: "deprecated audio port flag".to_string(),
            plugin_id: Some("com.example.demosynth".to_string()),
            plugin_name: None,
            bundle_path: None,
        }],
    };
    let json_path = dir.path().join("scan_payload.json");
    std::fs::write(
        &json_path,
        serde_json::to_string(&envelope).expect("serialize"),
    )
    .expect("write");

    let ok_scanner = write_executable_script(
        dir.path(),
        "ok_scanner.sh",
        &format!(
            "#!/bin/sh\nif [ \"$1\" != \"--scan\" ] || [ \"$2\" != \"--format\" ] || [ \"$3\" != \"clap\" ]; then exit 2; fi\ncat \"{}\"\n",
            json_path.display()
        ),
    );
    let scanned = scan_plugin_out_of_process(
        &ok_scanner,
        PluginFormat::Clap,
        &fake_plugin,
        Duration::from_secs(5),
    )
    .expect("scan succeeded");
    assert_eq!(scanned.id, "com.example.demosynth");
    assert_eq!(
        scanned.parameters[0].to_descriptor().normalized_name(),
        "filter_cutoff"
    );
    assert_eq!((scanned.errors.len(), scanned.warnings.len()), (1, 1));

    let crash_scanner = write_executable_script(
        dir.path(),
        "crash_scanner.sh",
        "#!/bin/sh\necho 'segfault' >&2\nexit 139\n",
    );
    assert!(matches!(
        scan_plugin_out_of_process(
            &crash_scanner,
            PluginFormat::Vst3,
            &fake_plugin,
            Duration::from_secs(5)
        ),
        Err(PluginScanError::ProcessFailed {
            exit_code: Some(139),
            ..
        })
    ));

    let hang_scanner =
        write_executable_script(dir.path(), "hang_scanner.sh", "#!/bin/sh\nexec sleep 30\n");
    let t0 = Instant::now();
    assert!(matches!(
        scan_plugin_out_of_process(
            &hang_scanner,
            PluginFormat::Lv2,
            &fake_plugin,
            Duration::from_millis(120)
        ),
        Err(PluginScanError::TimedOut { .. })
    ));
    assert!(t0.elapsed() < Duration::from_secs(2));

    let sandbox_err = with_plugin_daemon_sandbox(|| {
        scan_plugin_out_of_process(
            &ok_scanner,
            PluginFormat::Clap,
            &fake_plugin,
            Duration::from_secs(1),
        )
    });
    assert!(matches!(sandbox_err, Err(PluginScanError::SandboxBlocked)));
}

#[test]
fn test_plugin_shm_header_size_and_typed_enums() {
    assert_eq!(core::mem::size_of::<PluginShmHeader>(), 256);
    assert_eq!(
        PluginControlRequest::from_u32(PluginControlRequest::QueryParams.as_u32()),
        Some(PluginControlRequest::QueryParams)
    );
    assert_eq!(
        PluginControlRequest::from_u32(PluginControlRequest::QueryLatency.as_u32()),
        Some(PluginControlRequest::QueryLatency)
    );
    assert_eq!(PluginControlRequest::from_u32(999), None);
    assert_eq!(
        PluginControlStatus::from_u32(PluginControlStatus::Ok.as_u32()),
        Some(PluginControlStatus::Ok)
    );
    assert_eq!(
        PluginGuiMode::from_u32(PluginGuiMode::Embedded.as_u32()),
        Some(PluginGuiMode::Embedded)
    );
    assert_eq!(
        PluginGuiParentApi::from_u32(PluginGuiParentApi::Wayland.as_u32()),
        Some(PluginGuiParentApi::Wayland)
    );
    assert_eq!(
        (
            PluginFormat::Clap.as_cli_str(),
            PluginFormat::Vst3.as_cli_str(),
            PluginFormat::Au.as_cli_str(),
            PluginFormat::Lv2.as_cli_str(),
        ),
        ("clap", "vst3", "au", "lv2")
    );
}
