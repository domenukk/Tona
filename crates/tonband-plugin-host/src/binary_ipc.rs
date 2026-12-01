//! Binary SHM v2 + dual `KernelEventPair` runtime loops for `tonband-plugin-host`.

use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

#[cfg(windows)]
use audio_engine::modules::plugin_host_common::transport::{
    CLI_ARG_AUDIO_D2H_EVENT, CLI_ARG_AUDIO_H2D_EVENT, CLI_ARG_CTRL_D2H_EVENT,
    CLI_ARG_CTRL_H2D_EVENT,
};
#[cfg(unix)]
use audio_engine::modules::plugin_host_common::transport::{
    CLI_ARG_AUDIO_READ_FD, CLI_ARG_AUDIO_WRITE_FD, CLI_ARG_CTRL_READ_FD, CLI_ARG_CTRL_WRITE_FD,
};
use audio_engine::{
    modules::plugin_host_common::{
        DualKernelEvents, PluginControlRequest, PluginControlStatus, PluginShmDaemonView,
        PluginShmLayout,
        transport::{CLI_ARG_PLUGIN, CLI_ARG_SHM},
    },
    shm::ShmRingBuffer,
};

use crate::{
    json_encode::encode_param_descriptors_json,
    loopback::{LoopbackBlockAction, LoopbackEngine, LoopbackFaultConfig, is_loopback_spec},
    vst3_backend::{SendVst3Backend, Vst3Backend},
};

pub const CLI_ARG_TEST_LOOPBACK: &str = "--test-loopback";
pub const CLI_ARG_TEST_CRASH_AFTER: &str = "--test-crash-after";
pub const CLI_ARG_TEST_HANG_AFTER: &str = "--test-hang-after";

const AUDIO_THREAD_NAME: &str = "tona-vst3-audio";

#[derive(Debug)]
pub struct BinaryIpcArgs {
    pub shm_name: String,
    pub plugin_spec: String,
    #[cfg(unix)]
    pub audio_read_fd: i32,
    #[cfg(unix)]
    pub audio_write_fd: i32,
    #[cfg(unix)]
    pub ctrl_read_fd: i32,
    #[cfg(unix)]
    pub ctrl_write_fd: i32,
    #[cfg(windows)]
    pub audio_d2h_event: String,
    #[cfg(windows)]
    pub audio_h2d_event: String,
    #[cfg(windows)]
    pub ctrl_d2h_event: String,
    #[cfg(windows)]
    pub ctrl_h2d_event: String,
    pub force_loopback: bool,
    pub faults: LoopbackFaultConfig,
}

fn parse_next_str(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

#[cfg(unix)]
fn parse_next_i32(args: &[String], idx: &mut usize, flag: &str) -> Result<i32, String> {
    let raw = parse_next_str(args, idx, flag)?;
    raw.parse::<i32>()
        .map_err(|err| format!("invalid integer for {flag} ('{raw}'): {err}"))
}

fn parse_next_u64(args: &[String], idx: &mut usize, flag: &str) -> Result<u64, String> {
    let raw = parse_next_str(args, idx, flag)?;
    raw.parse::<u64>()
        .map_err(|err| format!("invalid u64 for {flag} ('{raw}'): {err}"))
}

/// Parses `--ipc-v2` CLI arguments emitted by `OutOfProcessPluginHost::spawn`.
///
/// # Errors
///
/// Returns an error string if required SHM or kernel event arguments are missing or invalid.
pub fn parse_binary_ipc_args(args: &[String]) -> Result<BinaryIpcArgs, String> {
    let mut shm_name = String::new();
    let mut plugin_spec = String::new();
    #[cfg(unix)]
    let (mut audio_read_fd, mut audio_write_fd, mut ctrl_read_fd, mut ctrl_write_fd) =
        (-1i32, -1i32, -1i32, -1i32);
    #[cfg(windows)]
    let (mut audio_d2h_event, mut audio_h2d_event, mut ctrl_d2h_event, mut ctrl_h2d_event) =
        (String::new(), String::new(), String::new(), String::new());
    let mut force_loopback = false;
    let mut faults = LoopbackFaultConfig::default();

    let mut idx = 1usize;
    while idx < args.len() {
        let arg = args[idx].as_str();
        match arg {
            CLI_ARG_SHM => shm_name = parse_next_str(args, &mut idx, CLI_ARG_SHM)?,
            CLI_ARG_PLUGIN => plugin_spec = parse_next_str(args, &mut idx, CLI_ARG_PLUGIN)?,
            #[cfg(unix)]
            CLI_ARG_AUDIO_READ_FD => {
                audio_read_fd = parse_next_i32(args, &mut idx, CLI_ARG_AUDIO_READ_FD)?;
            }
            #[cfg(unix)]
            CLI_ARG_AUDIO_WRITE_FD => {
                audio_write_fd = parse_next_i32(args, &mut idx, CLI_ARG_AUDIO_WRITE_FD)?;
            }
            #[cfg(unix)]
            CLI_ARG_CTRL_READ_FD => {
                ctrl_read_fd = parse_next_i32(args, &mut idx, CLI_ARG_CTRL_READ_FD)?;
            }
            #[cfg(unix)]
            CLI_ARG_CTRL_WRITE_FD => {
                ctrl_write_fd = parse_next_i32(args, &mut idx, CLI_ARG_CTRL_WRITE_FD)?;
            }
            #[cfg(windows)]
            CLI_ARG_AUDIO_D2H_EVENT => {
                audio_d2h_event = parse_next_str(args, &mut idx, CLI_ARG_AUDIO_D2H_EVENT)?;
            }
            #[cfg(windows)]
            CLI_ARG_AUDIO_H2D_EVENT => {
                audio_h2d_event = parse_next_str(args, &mut idx, CLI_ARG_AUDIO_H2D_EVENT)?;
            }
            #[cfg(windows)]
            CLI_ARG_CTRL_D2H_EVENT => {
                ctrl_d2h_event = parse_next_str(args, &mut idx, CLI_ARG_CTRL_D2H_EVENT)?;
            }
            #[cfg(windows)]
            CLI_ARG_CTRL_H2D_EVENT => {
                ctrl_h2d_event = parse_next_str(args, &mut idx, CLI_ARG_CTRL_H2D_EVENT)?;
            }
            CLI_ARG_TEST_LOOPBACK => force_loopback = true,
            CLI_ARG_TEST_CRASH_AFTER => {
                faults.crash_after_blocks =
                    Some(parse_next_u64(args, &mut idx, CLI_ARG_TEST_CRASH_AFTER)?);
                force_loopback = true;
            }
            CLI_ARG_TEST_HANG_AFTER => {
                faults.hang_after_blocks =
                    Some(parse_next_u64(args, &mut idx, CLI_ARG_TEST_HANG_AFTER)?);
                force_loopback = true;
            }
            _ => {}
        }
        idx += 1;
    }

    if shm_name.is_empty() {
        return Err("missing required --shm argument".to_string());
    }
    #[cfg(unix)]
    if audio_read_fd < 0 || audio_write_fd < 0 || ctrl_read_fd < 0 || ctrl_write_fd < 0 {
        return Err("missing required inherited event file descriptors".to_string());
    }

    Ok(BinaryIpcArgs {
        shm_name,
        plugin_spec,
        #[cfg(unix)]
        audio_read_fd,
        #[cfg(unix)]
        audio_write_fd,
        #[cfg(unix)]
        ctrl_read_fd,
        #[cfg(unix)]
        ctrl_write_fd,
        #[cfg(windows)]
        audio_d2h_event,
        #[cfg(windows)]
        audio_h2d_event,
        #[cfg(windows)]
        ctrl_d2h_event,
        #[cfg(windows)]
        ctrl_h2d_event,
        force_loopback,
        faults,
    })
}

enum DaemonBackend {
    Loopback(LoopbackEngine),
    Vst3(SendVst3Backend),
}

fn lock_backend(mutex: &Mutex<DaemonBackend>) -> MutexGuard<'_, DaemonBackend> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn write_control_reply(
    view: &mut PluginShmDaemonView<'_>,
    status: PluginControlStatus,
    payload: &[u8],
) {
    let max_len = view.layout().ctrl_scratch_size;
    let copy_len = payload.len().min(max_len);
    if copy_len > 0
        && let Some(dst) = view.ctrl_scratch_mut(copy_len)
    {
        dst.copy_from_slice(&payload[..copy_len]);
    }
    let h = view.header();
    h.ctrl_payload_len.store(copy_len as u32, Ordering::Relaxed);
    h.ctrl_status.store(status.as_u32(), Ordering::Release);
}

fn handle_control_request(backend_lock: &Mutex<DaemonBackend>, view: &mut PluginShmDaemonView<'_>) {
    let req_raw = view.header().ctrl_request_type.load(Ordering::Acquire);
    let payload_len = (view.header().ctrl_payload_len.load(Ordering::Acquire) as usize)
        .min(view.layout().ctrl_scratch_size);
    let Some(request) = PluginControlRequest::from_u32(req_raw) else {
        write_control_reply(view, PluginControlStatus::Unsupported, b"unknown opcode");
        return;
    };

    let (status, payload): (PluginControlStatus, Vec<u8>) = match request {
        PluginControlRequest::None
        | PluginControlRequest::HideGui
        | PluginControlRequest::ResizePorts => (PluginControlStatus::Ok, Vec::new()),
        PluginControlRequest::QueryParams => {
            let params = {
                let backend = lock_backend(backend_lock);
                match &*backend {
                    DaemonBackend::Loopback(_) => LoopbackEngine::parameter_descriptors(),
                    DaemonBackend::Vst3(vst) => vst.query_params(),
                }
            };
            (
                PluginControlStatus::Ok,
                encode_param_descriptors_json(&params).into_bytes(),
            )
        }
        PluginControlRequest::SaveState => {
            let res = {
                let backend = lock_backend(backend_lock);
                match &*backend {
                    DaemonBackend::Loopback(lb) => Ok(lb.save_state()),
                    DaemonBackend::Vst3(vst) => vst.save_state(),
                }
            };
            match res {
                Ok(bytes) => (PluginControlStatus::Ok, bytes),
                Err(st) => (st, b"VST3 save_state failed".to_vec()),
            }
        }
        PluginControlRequest::LoadState => {
            let incoming = if payload_len == 0 {
                Vec::new()
            } else {
                view.ctrl_scratch(payload_len)
                    .map_or_else(Vec::new, <[u8]>::to_vec)
            };
            let (status, new_latency) = {
                let mut backend = lock_backend(backend_lock);
                match &mut *backend {
                    DaemonBackend::Loopback(lb) => {
                        let st = lb.load_state(&incoming);
                        (st, Some(lb.latency_samples()))
                    }
                    DaemonBackend::Vst3(vst) => (vst.load_state(&incoming), None),
                }
            };
            if let Some(lat) = new_latency {
                view.header().latency_samples.store(lat, Ordering::Release);
            }
            (status, Vec::new())
        }
        PluginControlRequest::ShowGui => {
            let status = {
                let backend = lock_backend(backend_lock);
                match &*backend {
                    DaemonBackend::Loopback(_) => LoopbackEngine::handle_show_gui(view),
                    DaemonBackend::Vst3(vst) => {
                        if vst.has_gui() {
                            PluginControlStatus::Ok
                        } else {
                            PluginControlStatus::Unsupported
                        }
                    }
                }
            };
            (status, Vec::new())
        }
        PluginControlRequest::QueryLatency => {
            let (lat, tail) = {
                let backend = lock_backend(backend_lock);
                match &*backend {
                    DaemonBackend::Loopback(lb) => (lb.latency_samples(), lb.tail_samples()),
                    DaemonBackend::Vst3(vst) => (vst.latency_samples(), vst.tail_samples()),
                }
            };
            let h = view.header();
            h.latency_samples.store(lat, Ordering::Release);
            h.tail_samples.store(tail, Ordering::Release);
            (PluginControlStatus::Ok, Vec::new())
        }
    };
    write_control_reply(view, status, &payload);
}

fn run_audio_worker(
    shm: Arc<ShmRingBuffer>,
    events: Arc<DualKernelEvents>,
    backend_lock: Arc<Mutex<DaemonBackend>>,
    shutdown: Arc<AtomicBool>,
    ready_to_listen: Arc<AtomicBool>,
) {
    let layout = PluginShmLayout::DEFAULT;
    let mut view = match PluginShmDaemonView::attach(&shm, layout) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("tonband-plugin-host: audio thread SHM attach failed: {err}");
            shutdown.store(true, Ordering::Release);
            return;
        }
    };
    let mut last_req = view.header().block_request_counter.load(Ordering::Acquire);
    ready_to_listen.store(true, Ordering::Release);

    loop {
        if shutdown.load(Ordering::Acquire) || view.header().is_shutdown_requested() {
            break;
        }
        if view.header().block_request_counter.load(Ordering::Acquire) == last_req {
            if let Err(err) = events.audio.wait_daw_forever() {
                eprintln!("tonband-plugin-host: audio wait ended: {err}");
                break;
            }
            if shutdown.load(Ordering::Acquire) || view.header().is_shutdown_requested() {
                break;
            }
            if view.header().block_request_counter.load(Ordering::Acquire) == last_req {
                continue;
            }
        }
        last_req = view.header().block_request_counter.load(Ordering::Acquire);

        let action = {
            let mut backend = lock_backend(&backend_lock);
            match &mut *backend {
                DaemonBackend::Loopback(lb) => lb.process_shm_block(&mut view),
                DaemonBackend::Vst3(vst) => {
                    vst.process_shm_block(&mut view);
                    LoopbackBlockAction::Respond
                }
            }
        };

        match action {
            LoopbackBlockAction::HangForever => LoopbackEngine::hang_until_killed(),
            LoopbackBlockAction::Respond => {
                view.header()
                    .block_response_counter
                    .fetch_add(1, Ordering::Release);
                if let Err(err) = events.audio.signal_daw() {
                    eprintln!("tonband-plugin-host: audio signal_daw failed: {err}");
                    break;
                }
            }
            LoopbackBlockAction::RespondThenCrash => {
                view.header()
                    .block_response_counter
                    .fetch_add(1, Ordering::Release);
                if let Err(err) = events.audio.signal_daw() {
                    eprintln!("tonband-plugin-host: pre-crash signal_daw failed: {err}");
                }
                LoopbackEngine::trigger_simulated_crash();
            }
        }
    }
    shutdown.store(true, Ordering::Release);
}

/// Entry point for `--ipc-v2` binary SHM mode.
pub fn run_binary_ipc(args: &[String]) -> i32 {
    let cfg = match parse_binary_ipc_args(args) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("tonband-plugin-host: argument error: {err}");
            return 1;
        }
    };
    let layout = PluginShmLayout::DEFAULT;
    let shm = match ShmRingBuffer::open(&cfg.shm_name, layout.total_size) {
        Ok(buf) => Arc::new(buf),
        Err(err) => {
            eprintln!(
                "tonband-plugin-host: failed to open SHM '{}' ({} B): {err}",
                cfg.shm_name, layout.total_size
            );
            return 1;
        }
    };
    let mut ctrl_view = match PluginShmDaemonView::attach(&shm, layout) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("tonband-plugin-host: SHM protocol validation failed: {err}");
            return 1;
        }
    };

    #[cfg(unix)]
    let events_res = DualKernelEvents::from_inherited_fds(
        cfg.audio_read_fd,
        cfg.audio_write_fd,
        cfg.ctrl_read_fd,
        cfg.ctrl_write_fd,
    );
    #[cfg(windows)]
    let events_res = DualKernelEvents::from_named_events(
        &cfg.audio_d2h_event,
        &cfg.audio_h2d_event,
        &cfg.ctrl_d2h_event,
        &cfg.ctrl_h2d_event,
    );
    let events = match events_res {
        Ok(ev) => Arc::new(ev),
        Err(err) => {
            eprintln!("tonband-plugin-host: failed to attach kernel events: {err}");
            return 1;
        }
    };

    let sample_rate = f64::from(ctrl_view.header().sample_rate());
    let max_frames = ctrl_view.header().block_size.load(Ordering::Acquire) as usize;
    let backend = if cfg.force_loopback || is_loopback_spec(&cfg.plugin_spec) {
        DaemonBackend::Loopback(LoopbackEngine::new(cfg.faults))
    } else {
        match Vst3Backend::open(&cfg.plugin_spec, sample_rate, max_frames) {
            Ok(vst) => {
                ctrl_view
                    .header()
                    .latency_samples
                    .store(vst.latency_samples(), Ordering::Release);
                ctrl_view
                    .header()
                    .tail_samples
                    .store(vst.tail_samples(), Ordering::Release);
                DaemonBackend::Vst3(SendVst3Backend::new(vst))
            }
            Err(err) => {
                eprintln!(
                    "tonband-plugin-host: failed to load VST3 plugin '{}': {err}",
                    cfg.plugin_spec
                );
                return 1;
            }
        }
    };

    let backend_lock = Arc::new(Mutex::new(backend));
    let shutdown = Arc::new(AtomicBool::new(false));
    let ready_to_listen = Arc::new(AtomicBool::new(false));

    let audio_handle = match thread::Builder::new()
        .name(AUDIO_THREAD_NAME.to_string())
        .spawn({
            let shm_c = Arc::clone(&shm);
            let ev_c = Arc::clone(&events);
            let bk_c = Arc::clone(&backend_lock);
            let sd_c = Arc::clone(&shutdown);
            let rd_c = Arc::clone(&ready_to_listen);
            move || run_audio_worker(shm_c, ev_c, bk_c, sd_c, rd_c)
        }) {
        Ok(h) => h,
        Err(err) => {
            eprintln!("tonband-plugin-host: failed to spawn audio worker thread: {err}");
            return 1;
        }
    };

    while !ready_to_listen.load(Ordering::Acquire) && !shutdown.load(Ordering::Acquire) {
        thread::yield_now();
    }
    if shutdown.load(Ordering::Acquire) {
        if let Err(err) = audio_handle.join() {
            eprintln!("tonband-plugin-host: audio thread join failed: {err:?}");
        }
        return 1;
    }

    let mut last_ctrl = ctrl_view
        .header()
        .ctrl_request_counter
        .load(Ordering::Acquire);
    ctrl_view.header().ready.store(1, Ordering::Release);

    loop {
        if shutdown.load(Ordering::Acquire) || ctrl_view.header().is_shutdown_requested() {
            break;
        }
        if ctrl_view
            .header()
            .ctrl_request_counter
            .load(Ordering::Acquire)
            == last_ctrl
        {
            if let Err(err) = events.control.wait_daw_forever() {
                eprintln!("tonband-plugin-host: control wait ended: {err}");
                break;
            }
            if shutdown.load(Ordering::Acquire) || ctrl_view.header().is_shutdown_requested() {
                break;
            }
            if ctrl_view
                .header()
                .ctrl_request_counter
                .load(Ordering::Acquire)
                == last_ctrl
            {
                continue;
            }
        }
        last_ctrl = ctrl_view
            .header()
            .ctrl_request_counter
            .load(Ordering::Acquire);
        handle_control_request(&backend_lock, &mut ctrl_view);
        ctrl_view
            .header()
            .ctrl_response_counter
            .fetch_add(1, Ordering::Release);
        if let Err(err) = events.control.signal_daw() {
            eprintln!("tonband-plugin-host: control signal_daw failed: {err}");
            break;
        }
    }

    shutdown.store(true, Ordering::Release);
    if let Err(err) = audio_handle.join() {
        eprintln!("tonband-plugin-host: audio thread join error during shutdown: {err:?}");
    }
    0
}
