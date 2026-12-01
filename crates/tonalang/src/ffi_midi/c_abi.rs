//! Panic-contained C-ABI FFI surface for [`NativeMidiManager`] and multi-channel audio input routing.

use alloc::{format, string::String, vec::Vec};
use core::{ffi::c_char, fmt};
use std::{
    ffi::{CStr, CString},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Mutex,
};

use serde::Serialize;

use super::{
    MIDI_FFI_ERR_INTERNAL, MIDI_FFI_ERR_INVALID_PACKET, MIDI_FFI_ERR_NULL_PTR, NativeMidiManager,
};

/// Opaque thread-safe handle passed across the C-ABI boundary (`*mut TonaNativeMidiHandle`).
pub struct TonaNativeMidiHandle {
    inner: Mutex<NativeMidiManager>,
}

impl fmt::Debug for TonaNativeMidiHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TonaNativeMidiHandle")
            .finish_non_exhaustive()
    }
}

fn into_c_json<T: Serialize>(value: &T) -> *mut c_char {
    let serialized = serde_json::to_string(value).unwrap_or_else(|err| {
        tracing::warn!("Failed serializing MIDI FFI JSON response: {err}");
        format!("{{\"error\":\"serialization failed: {err}\"}}")
    });
    match CString::new(serialized.replace('\0', " ")) {
        Ok(cs) => cs.into_raw(),
        Err(err) => {
            tracing::warn!("Failed constructing CString for MIDI FFI: {err}");
            core::ptr::null_mut()
        }
    }
}

fn with_midi_manager<R>(
    handle: *mut TonaNativeMidiHandle,
    on_err: impl FnOnce(&str) -> R,
    f: impl FnOnce(&mut NativeMidiManager) -> R,
) -> R {
    if handle.is_null() {
        return on_err("null TonaNativeMidiHandle");
    }
    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Checked non-null above; caller guarantees handle came from `tona_midi_create`.
        let handle_ref = unsafe { &*handle };
        match handle_ref.inner.lock() {
            Ok(mut guard) => f(&mut guard),
            Err(poisoned) => {
                tracing::warn!("Recovering poisoned TonaNativeMidiHandle mutex");
                let mut guard = poisoned.into_inner();
                f(&mut guard)
            }
        }
    })) {
        Ok(val) => val,
        Err(_panic) => {
            tracing::warn!("Panic caught across tona_midi FFI boundary");
            on_err("panic caught across tona_midi FFI boundary")
        }
    }
}

/// Creates a new [`TonaNativeMidiHandle`] freed via [`tona_midi_destroy`].
// SAFETY: Unmangled `tona_midi_*`-namespaced C-ABI symbol exported for native host bindings.
#[unsafe(no_mangle)]
pub extern "C" fn tona_midi_create() -> *mut TonaNativeMidiHandle {
    match catch_unwind(|| {
        Box::into_raw(Box::new(TonaNativeMidiHandle {
            inner: Mutex::new(NativeMidiManager::new()),
        }))
    }) {
        Ok(ptr) => ptr,
        Err(_panic) => {
            tracing::warn!("Panic caught in tona_midi_create");
            core::ptr::null_mut()
        }
    }
}

/// Closes all open MIDI connections and frees a [`TonaNativeMidiHandle`].
///
/// # Safety
/// `handle` must be null or a valid pointer returned by [`tona_midi_create`] that has not yet been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_destroy(handle: *mut TonaNativeMidiHandle) {
    if handle.is_null() {
        return;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `handle` was allocated by `tona_midi_create` and is uniquely owned here.
        let boxed = unsafe { Box::from_raw(handle) };
        match boxed.inner.lock() {
            Ok(mut mgr) => mgr.close_all(),
            Err(poisoned) => {
                tracing::warn!("Closing poisoned TonaNativeMidiHandle during destroy");
                poisoned.into_inner().close_all();
            }
        }
    })) {
        Ok(()) => {}
        Err(_panic) => tracing::warn!("Panic caught in tona_midi_destroy"),
    }
}

/// Frees a NUL-terminated UTF-8 string returned by any `tona_midi_*_json` or `tona_audio_*_json` call.
///
/// # Safety
/// `ptr` must be null or a pointer previously returned by `CString::into_raw` in this library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_free_string(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    match catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `ptr` originated from `CString::into_raw` in this module.
        unsafe {
            drop(CString::from_raw(ptr));
        }
    })) {
        Ok(()) => {}
        Err(_panic) => tracing::warn!("Panic caught in tona_midi_free_string"),
    }
}

/// Enumerates all native `midir` input and output ports, returning a JSON `NativeMidiPortSnapshot`.
///
/// # Safety
/// `handle` must be null or a valid live [`TonaNativeMidiHandle`]. Free the returned string with [`tona_midi_free_string`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_list_ports_json(
    handle: *mut TonaNativeMidiHandle,
) -> *mut c_char {
    with_midi_manager(
        handle,
        |_err| core::ptr::null_mut(),
        |mgr| into_c_json(&mgr.enumerate_ports()),
    )
}

/// Subscribes to all available hardware `midir` input ports, returning a JSON `NativeMidiSubscribeReport`.
///
/// # Safety
/// `handle` must be null or a valid live [`TonaNativeMidiHandle`]. Free the returned string with [`tona_midi_free_string`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_subscribe_inputs_json(
    handle: *mut TonaNativeMidiHandle,
) -> *mut c_char {
    with_midi_manager(
        handle,
        |_err| core::ptr::null_mut(),
        |mgr| into_c_json(&mgr.subscribe_all_inputs()),
    )
}

/// Drains up to `max_events` queued incoming MIDI packets, returning a JSON `NativeMidiPollSnapshot`.
///
/// # Safety
/// `handle` must be null or a valid live [`TonaNativeMidiHandle`]. Free the returned string with [`tona_midi_free_string`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_poll_events_json(
    handle: *mut TonaNativeMidiHandle,
    max_events: u32,
) -> *mut c_char {
    with_midi_manager(
        handle,
        |_err| core::ptr::null_mut(),
        |mgr| into_c_json(&mgr.drain_events(max_events as usize)),
    )
}

/// Sends `len` raw MIDI 1.0 bytes to `target_port_id` (or broadcasts when `target_port_id` is null/empty).
/// Returns the non-negative count of ports written, or a negative `MIDI_FFI_ERR_*` status code.
///
/// # Safety
/// `handle` must be a valid live [`TonaNativeMidiHandle`], `data` must be valid for `len` bytes,
/// and `target_port_id` must be null or a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_send_bytes(
    handle: *mut TonaNativeMidiHandle,
    target_port_id: *const c_char,
    data: *const u8,
    len: usize,
) -> i32 {
    if data.is_null() || len == 0 {
        return MIDI_FFI_ERR_INVALID_PACKET;
    }
    with_midi_manager(
        handle,
        |err| {
            if err.contains("null") {
                MIDI_FFI_ERR_NULL_PTR
            } else {
                MIDI_FFI_ERR_INTERNAL
            }
        },
        |mgr| {
            // SAFETY: `data` verified non-null and `len > 0`; caller guarantees `len` readable bytes.
            let bytes = unsafe { core::slice::from_raw_parts(data, len) };
            let target = if target_port_id.is_null() {
                None
            } else {
                // SAFETY: `target_port_id` verified non-null; caller guarantees NUL-terminated string.
                Some(unsafe { CStr::from_ptr(target_port_id) }.to_string_lossy())
            };
            match mgr.send_bytes(target.as_deref(), bytes) {
                Ok(count) => i32::from(count.min(usize::from(u16::MAX)) as u16),
                Err(err) => {
                    mgr.last_error = Some(err.to_string());
                    err.ffi_code()
                }
            }
        },
    )
}

/// Attaches a bidirectional loopback MIDI port pair, returning a JSON `LoopbackPortPair`.
///
/// # Safety
/// `handle` must be a valid live [`TonaNativeMidiHandle`] and `port_name` must be null or a valid C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_attach_loopback_json(
    handle: *mut TonaNativeMidiHandle,
    port_name: *const c_char,
) -> *mut c_char {
    with_midi_manager(
        handle,
        |_err| core::ptr::null_mut(),
        |mgr| {
            let name = if port_name.is_null() {
                alloc::borrow::Cow::Borrowed("Loopback Controller")
            } else {
                // SAFETY: Verified non-null above; caller guarantees NUL-terminated C string.
                unsafe { CStr::from_ptr(port_name) }.to_string_lossy()
            };
            into_c_json(&mgr.attach_loopback(&name))
        },
    )
}

/// Injects `len` raw MIDI bytes into a loopback input port's lock-free SPSC ring (`0` on success).
///
/// # Safety
/// `handle`, `port_id`, and `data` (for `len` bytes) must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_push_loopback_input(
    handle: *mut TonaNativeMidiHandle,
    port_id: *const c_char,
    data: *const u8,
    len: usize,
    timestamp_us: u64,
) -> i32 {
    if port_id.is_null() {
        return MIDI_FFI_ERR_NULL_PTR;
    }
    if data.is_null() || len == 0 {
        return MIDI_FFI_ERR_INVALID_PACKET;
    }
    with_midi_manager(
        handle,
        |err| {
            if err.contains("null") {
                MIDI_FFI_ERR_NULL_PTR
            } else {
                MIDI_FFI_ERR_INTERNAL
            }
        },
        |mgr| {
            // SAFETY: `port_id` and `data` verified non-null; caller guarantees NUL-terminated ID and `len` bytes.
            let id = unsafe { CStr::from_ptr(port_id) }.to_string_lossy();
            // SAFETY: Verified non-null and `len > 0` above.
            let bytes = unsafe { core::slice::from_raw_parts(data, len) };
            match mgr.push_loopback_input(&id, bytes, timestamp_us) {
                Ok(()) => 0,
                Err(err) => {
                    mgr.last_error = Some(err.to_string());
                    err.ffi_code()
                }
            }
        },
    )
}

/// Drains outbound feedback MIDI packets recorded by a loopback output port as JSON `Vec<Vec<u8>>`.
///
/// # Safety
/// `handle` and `port_id` must be valid non-null pointers. Free the returned string with [`tona_midi_free_string`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_drain_loopback_output_json(
    handle: *mut TonaNativeMidiHandle,
    port_id: *const c_char,
) -> *mut c_char {
    if port_id.is_null() {
        return core::ptr::null_mut();
    }
    with_midi_manager(
        handle,
        |_err| core::ptr::null_mut(),
        |mgr| {
            // SAFETY: `port_id` verified non-null; caller guarantees NUL-terminated C string.
            let id = unsafe { CStr::from_ptr(port_id) }.to_string_lossy();
            match mgr.drain_loopback_output(&id) {
                Ok(packets) => into_c_json(&packets),
                Err(err) => {
                    mgr.last_error = Some(err.to_string());
                    core::ptr::null_mut()
                }
            }
        },
    )
}

/// Returns the most recent MIDI diagnostic message as a NUL-terminated C string (or null if none).
///
/// # Safety
/// `handle` must be null or a valid live [`TonaNativeMidiHandle`]. Free with [`tona_midi_free_string`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_midi_last_error(handle: *mut TonaNativeMidiHandle) -> *mut c_char {
    with_midi_manager(
        handle,
        |_err| core::ptr::null_mut(),
        |mgr| match mgr.last_error() {
            Some(msg) => CString::new(msg.replace('\0', " "))
                .map_or(core::ptr::null_mut(), CString::into_raw),
            None => core::ptr::null_mut(),
        },
    )
}

/// Returns the canonical list of [`crate::audio_engine_bridge::AudioInputRoute`] descriptors for
/// an audio interface with `hardware_input_channels` inputs as a JSON array.
// SAFETY: Unmangled `tona_audio_*`-namespaced C-ABI symbol exported for native host bindings.
#[unsafe(no_mangle)]
pub extern "C" fn tonband_enumerate_input_routes_json(hardware_input_channels: u16) -> *mut c_char {
    #[derive(Serialize)]
    struct RouteDto {
        spec: String,
        label: String,
        channels: u16,
        route: crate::audio_engine_bridge::AudioInputRoute,
    }
    match catch_unwind(|| {
        let dtos: Vec<RouteDto> =
            crate::audio_engine_bridge::AudioInputRoute::enumerate_for_interface(
                hardware_input_channels,
            )
            .into_iter()
            .map(|route| RouteDto {
                spec: route.short_spec(),
                label: route.display_label(),
                channels: route.channel_count(),
                route,
            })
            .collect();
        into_c_json(&dtos)
    }) {
        Ok(ptr) => ptr,
        Err(_panic) => core::ptr::null_mut(),
    }
}
