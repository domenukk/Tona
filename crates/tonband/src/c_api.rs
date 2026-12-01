use alloc::boxed::Box;
use core::sync::atomic::{AtomicBool, Ordering};
use std::ffi::c_char;

use crossbeam_channel::{Receiver, Sender};
use uuid::Uuid;

use crate::{
    commands::AudioCommand,
    engine::{AudioThreadState, types::MonitorMessage},
    graph::NodeId,
};

#[derive(Debug)]
pub struct TonbandEngine {
    pub state: AudioThreadState,
    pub command_rx: Receiver<AudioCommand>,
    pub command_tx: Sender<AudioCommand>,
    /// Keeps the monitor channel alive so `monitor_tx` inside
    /// `AudioThreadState` never becomes disconnected.
    pub monitor_rx: Receiver<MonitorMessage>,
    /// Busy flag to prevent concurrent reentrant access to `process()`.
    /// Set to `true` while `tonband_engine_process` is executing.
    processing: AtomicBool,
}

/// Create a new `TonbandEngine`.
/// # Safety
/// The caller must ensure that the returned pointer is eventually destroyed by calling `tonband_engine_destroy`.
#[unsafe(no_mangle)]
// SAFETY: Caller must ensure the returned pointer is freed via
// `tonband_engine_destroy`; all internal allocations succeed or panic.
pub unsafe extern "C" fn tonband_engine_create(
    hardware_channels: usize,
    sample_rate: f64,
) -> *mut TonbandEngine {
    let (tx, rx) = crossbeam_channel::unbounded();
    let (monitor_tx, monitor_rx) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(hardware_channels, sample_rate).with_monitor(monitor_tx);
    state.custom_msg_gc_queue = Some(alloc::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    state.arranger_gc_queue = Some(alloc::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    state.node_gc_queue = Some(alloc::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    let engine = Box::new(TonbandEngine {
        state,
        command_rx: rx,
        command_tx: tx,
        monitor_rx,
        processing: AtomicBool::new(false),
    });
    Box::into_raw(engine)
}

/// Helper macro to reduce null-check boilerplate in C API functions.
///
/// Checks that `$engine` is non-null, dereferences it, and binds it to `$name`.
/// Returns `-1` if the pointer is null.
macro_rules! with_engine {
    ($engine:expr, $name:ident) => {
        if $engine.is_null() {
            return -1;
        }
        // SAFETY: `$engine` is verified non-null and the caller guarantees it
        // points to a valid `TonbandEngine` instance.
        let $name = unsafe { &mut *$engine };
    };
}

/// Destroy a `TonbandEngine`.
/// # Safety
/// The caller must ensure that the pointer is valid and was created by `tonband_engine_create`.
#[unsafe(no_mangle)]
// SAFETY: Caller guarantees `engine` was returned by `tonband_engine_create`
// and has not been destroyed yet.
pub unsafe extern "C" fn tonband_engine_destroy(engine: *mut TonbandEngine) {
    if !engine.is_null() {
        // SAFETY: `engine` is checked for null and is guaranteed by the caller to be a valid pointer previously returned by `tonband_engine_create`. Reconstructing and dropping the Box correctly frees the memory.
        unsafe {
            drop(Box::from_raw(engine));
        }
    }
}

/// Process audio.
/// # Safety
/// The caller must ensure that `engine` is valid, and `output` and `input` point to valid buffers of sufficient size.
#[unsafe(no_mangle)]
// SAFETY: Caller guarantees `engine`, `output`, and `input` are valid pointers
// with the sizes described in the `# Safety` section above.
pub unsafe extern "C" fn tonband_engine_process(
    engine: *mut TonbandEngine,
    output: *mut f32,
    output_len: usize,
    input: *const f32,
    input_len: usize,
) -> i32 {
    if engine.is_null() || output.is_null() {
        return -1;
    }

    // SAFETY: `engine` is verified non-null. The caller guarantees it points to
    // a valid `TonbandEngine` for the duration of this call. We access
    // `processing` via the raw pointer to avoid creating a shared reference
    // alongside the mutable reference we need below.
    let processing_ptr = unsafe { core::ptr::addr_of!((*engine).processing) };

    // Prevent concurrent reentrant access. If another thread is already
    // processing, return immediately with an error code.
    // SAFETY: `processing_ptr` points to a valid `AtomicBool` inside the engine.
    // No mutable reference to the engine exists yet.
    if unsafe { &*processing_ptr }
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        // NOLINT: a failed compare-exchange means another thread already holds the processing flag; we reject this reentrant call with -2 below.
        .is_err()
    {
        return -2; // Already processing — concurrent access rejected.
    }

    {
        // SAFETY: The `processing` flag guarantees exclusive access. We use the
        // original `*mut` pointer directly.
        let engine_mut = unsafe { &mut *engine };

        // SAFETY: `output` is verified non-null. The caller guarantees it points to a valid,
        // correctly aligned buffer of at least `output_len` floats that is not aliased.
        let output_slice = unsafe { core::slice::from_raw_parts_mut(output, output_len) };

        let input_slice = if input.is_null() || input_len == 0 {
            None
        } else {
            // SAFETY: `input` is verified non-null. The caller guarantees it points to a valid,
            // correctly aligned buffer of at least `input_len` floats that outlives this call.
            Some(unsafe { core::slice::from_raw_parts(input, input_len) })
        };

        engine_mut
            .state
            .process(output_slice, input_slice, &engine_mut.command_rx);
    }
    // `engine_mut` is dropped here, so no mutable reference exists anymore.

    // SAFETY: `processing_ptr` is still valid (engine was not moved or freed),
    // and the mutable borrow above has ended.
    unsafe { &*processing_ptr }.store(false, Ordering::Release);
    0
}

/// Poll the garbage collection queue to free memory allocated by custom messages.
/// # Safety
/// The caller must ensure that `engine` is valid.
#[unsafe(no_mangle)]
// SAFETY: Caller guarantees `engine` is a valid, non-null pointer to a
// `TonbandEngine` instance that outlives this call.
pub unsafe extern "C" fn tonband_engine_poll_gc(engine: *mut TonbandEngine) -> i32 {
    with_engine!(engine, engine);
    if let Some(gc_q) = &engine.state.custom_msg_gc_queue {
        while let Some(msg) = gc_q.pop() {
            drop(msg);
        }
    }
    if let Some(gc_q) = &engine.state.arranger_gc_queue {
        while let Some(state) = gc_q.pop() {
            drop(state);
        }
    }
    if let Some(gc_q) = &engine.state.node_gc_queue {
        while let Some(node) = gc_q.pop() {
            drop(node);
        }
    }
    0
}

/// Update a parameter.
/// # Safety
/// The caller must ensure that `engine` is valid, `node_id_bytes` points to 16 bytes, and `param_name` is a valid null-terminated string.
#[unsafe(no_mangle)]
// SAFETY: Caller guarantees all pointer arguments are valid per the
// doc-comment `# Safety` contract.
pub unsafe extern "C" fn tonband_engine_update_param(
    engine: *mut TonbandEngine,
    node_id_bytes: *const u8,
    param_name: *const c_char,
    value: f32,
) -> i32 {
    if node_id_bytes.is_null() || param_name.is_null() {
        return -1;
    }
    with_engine!(engine, engine);

    // SAFETY: `node_id_bytes` is verified non-null. The caller guarantees it points
    // to at least 16 valid bytes representing a UUID.
    let uuid_bytes = unsafe { core::slice::from_raw_parts(node_id_bytes, 16) };
    let Ok(uuid) = Uuid::from_slice(uuid_bytes) else {
        return -2;
    };
    let node_id = NodeId(uuid);

    // SAFETY: `param_name` is verified non-null. The caller guarantees it points to
    // a valid null-terminated C string.
    let c_str = unsafe { std::ffi::CStr::from_ptr(param_name) };
    let Ok(name_str) = c_str.to_str() else {
        return -3;
    };
    let cow_name = alloc::borrow::Cow::Owned(alloc::string::String::from(name_str));

    let command = AudioCommand::UpdateParam(node_id, cow_name, value);

    if engine.command_tx.send(command).is_ok() {
        0
    } else {
        -1
    }
}

/// Set transport playing state.
/// # Safety
/// The caller must ensure that `engine` is valid.
#[unsafe(no_mangle)]
// SAFETY: Caller guarantees `engine` is a valid, non-null pointer.
pub unsafe extern "C" fn tonband_engine_set_playing(
    engine: *mut TonbandEngine,
    playing: bool,
) -> i32 {
    with_engine!(engine, engine);
    let command = AudioCommand::SetTransportPlaying(playing);
    if engine.command_tx.send(command).is_ok() {
        0
    } else {
        -1
    }
}

/// Set transport tempo.
/// # Safety
/// The caller must ensure that `engine` is valid.
#[unsafe(no_mangle)]
// SAFETY: Caller guarantees `engine` is a valid, non-null pointer.
pub unsafe extern "C" fn tonband_engine_set_tempo(engine: *mut TonbandEngine, tempo: f32) -> i32 {
    with_engine!(engine, engine);
    let command = AudioCommand::SetTransportTempo(tempo);
    if engine.command_tx.send(command).is_ok() {
        0
    } else {
        -1
    }
}
