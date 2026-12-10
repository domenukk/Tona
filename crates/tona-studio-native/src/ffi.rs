//! C-ABI Foreign Function Interface for `tona_studio_native`.
//!
//! Provides thread-safe, non-blocking, panic-proof C-ABI bindings for Flutter/Dart desktop and mobile:
//! - `tona_studio_native_create`
//! - `tona_studio_native_register_callback`
//! - `tona_studio_native_post_command`
//! - `tona_studio_native_post_command_bytes`
//! - `tona_studio_native_free_string`
//! - `tona_studio_native_free_buffer`
//! - `tona_studio_native_in_flight_buffers`
//! - `tona_studio_native_total_allocated_buffers`
//! - `tona_studio_native_total_freed_buffers`
//! - `tona_studio_native_destroy`

use std::{
    ffi::{CStr, CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
    sync::atomic::{AtomicUsize, Ordering},
};

use crate::worker::{EventCallback, StudioWorkerHandle};

/// Number of push buffers currently allocated and awaiting reclamation across the FFI boundary.
static IN_FLIGHT_PUSH_BUFFERS: AtomicUsize = AtomicUsize::new(0);

/// Cumulative number of push buffers allocated by the native worker.
static TOTAL_ALLOCATED_PUSH_BUFFERS: AtomicUsize = AtomicUsize::new(0);

/// Cumulative number of push buffers freed by the FFI receiver.
static TOTAL_FREED_PUSH_BUFFERS: AtomicUsize = AtomicUsize::new(0);

/// Executes an FFI closure inside `catch_unwind` so Rust panics never unwind across the C ABI.
pub(crate) fn catch_ffi_panic<T, F: FnOnce() -> T>(
    symbol: &'static str,
    fallback: T,
    body: F,
) -> T {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&'static str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("non-string panic payload");
            eprintln!(
                "[tona_studio_native::ffi] caught panic at C-ABI boundary {symbol}: {detail}"
            );
            fallback
        }
    }
}

/// Records a newly allocated push buffer transferred across the C-ABI boundary.
#[inline]
pub(crate) fn record_push_buffer_allocated() {
    TOTAL_ALLOCATED_PUSH_BUFFERS.fetch_add(1, Ordering::Relaxed);
    IN_FLIGHT_PUSH_BUFFERS.fetch_add(1, Ordering::AcqRel);
}

/// Records reclamation of a push buffer previously transferred across the C-ABI boundary.
#[inline]
pub(crate) fn record_push_buffer_freed() {
    TOTAL_FREED_PUSH_BUFFERS.fetch_add(1, Ordering::Relaxed);
    IN_FLIGHT_PUSH_BUFFERS.fetch_sub(1, Ordering::AcqRel);
}

/// Opaque wrapper around [`StudioWorkerHandle`] exposed across the C-ABI boundary.
#[derive(Debug)]
pub struct NativeStudioInstance {
    worker: StudioWorkerHandle,
}

impl NativeStudioInstance {
    /// Creates a new instance with an active background worker thread.
    #[must_use]
    pub fn new() -> Self {
        Self {
            worker: StudioWorkerHandle::new(),
        }
    }

    /// Borrows the internal worker handle.
    #[must_use]
    pub const fn worker(&self) -> &StudioWorkerHandle {
        &self.worker
    }

    /// Mutably borrows the internal worker handle.
    pub const fn worker_mut(&mut self) -> &mut StudioWorkerHandle {
        &mut self.worker
    }
}

impl Default for NativeStudioInstance {
    fn default() -> Self {
        Self::new()
    }
}

/// Creates a new [`NativeStudioInstance`] hosting `StudioCore` on a dedicated background thread.
///
/// Returns a raw pointer that must be freed using [`tona_studio_native_destroy`], or null if
/// initialization panics.
// SAFETY: Unmangled `tona_studio_native_*`-namespaced C-ABI symbol exported for Dart/native hosts.
#[unsafe(no_mangle)]
#[must_use]
pub extern "C" fn tona_studio_native_create() -> *mut NativeStudioInstance {
    catch_ffi_panic("tona_studio_native_create", ptr::null_mut(), || {
        let instance = NativeStudioInstance::new();
        Box::into_raw(Box::new(instance))
    })
}

/// Registers an asynchronous event callback invoked on the background worker thread.
///
/// If `callback` is `None` (or null in C), any existing callback is deregistered.
///
/// # Safety
///
/// `instance` must be either null or a valid pointer returned by [`tona_studio_native_create`]
/// that has not been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_native_register_callback(
    instance: *mut NativeStudioInstance,
    callback: Option<EventCallback>,
) {
    catch_ffi_panic("tona_studio_native_register_callback", (), || {
        if instance.is_null() {
            return;
        }
        // SAFETY: caller guarantees instance is non-null and points to a valid NativeStudioInstance.
        let inst = unsafe { &*instance };
        inst.worker.register_callback(callback);
    });
}

/// Posts a NUL-terminated JSON command or intent non-blockingly to the background worker channel.
///
/// Returns `true` if the command was enqueued immediately without blocking.
///
/// # Safety
///
/// - `instance` must be non-null and point to a valid [`NativeStudioInstance`].
/// - `json_ptr` must be non-null and point to a valid NUL-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_native_post_command(
    instance: *mut NativeStudioInstance,
    json_ptr: *const c_char,
) -> bool {
    catch_ffi_panic("tona_studio_native_post_command", false, || {
        if instance.is_null() || json_ptr.is_null() {
            return false;
        }

        // SAFETY: caller guarantees instance is non-null and points to a valid NativeStudioInstance.
        let inst = unsafe { &*instance };

        // SAFETY: caller guarantees json_ptr is non-null and points to a valid NUL-terminated C string.
        let c_str = unsafe { CStr::from_ptr(json_ptr) };
        inst.worker.post_command_bytes(c_str.to_bytes())
    })
}

/// Posts a sized UTF-8 JSON command slice non-blockingly to the background worker channel
/// without requiring NUL termination or `strlen` scanning.
///
/// Returns `true` if the command was enqueued immediately without blocking.
///
/// # Safety
///
/// - `instance` must be non-null and point to a valid [`NativeStudioInstance`].
/// - `json_ptr` must be non-null and valid for reads of `json_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_native_post_command_bytes(
    instance: *mut NativeStudioInstance,
    json_ptr: *const u8,
    json_len: usize,
) -> bool {
    catch_ffi_panic("tona_studio_native_post_command_bytes", false, || {
        if instance.is_null() || json_ptr.is_null() || json_len == 0 {
            return false;
        }

        // SAFETY: caller guarantees instance is non-null and points to a valid NativeStudioInstance.
        let inst = unsafe { &*instance };

        // SAFETY: caller guarantees json_ptr is valid for json_len bytes.
        let json_bytes = unsafe { slice::from_raw_parts(json_ptr, json_len) };
        inst.worker.post_command_bytes(json_bytes)
    })
}

/// Frees a NUL-terminated UTF-8 string buffer previously allocated via [`CString::into_raw`]
/// and transferred across the C-ABI push callback boundary.
///
/// # Safety
///
/// `ptr` must be either null or a valid pointer passed to [`EventCallback`] by `push_server_envelope`
/// that has not yet been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_native_free_string(ptr: *mut c_char) {
    catch_ffi_panic("tona_studio_native_free_string", (), || {
        if ptr.is_null() {
            return;
        }

        // SAFETY: caller guarantees `ptr` was allocated by `CString::into_raw` in `push_server_envelope`
        // and relinquishes ownership after decoding.
        unsafe {
            drop(CString::from_raw(ptr));
        }
        record_push_buffer_freed();
    });
}

/// Frees a buffer previously passed to [`EventCallback`] by `push_server_envelope`.
///
/// # Safety
///
/// `ptr` must be either null or a valid pointer passed to [`EventCallback`] by `push_server_envelope`
/// that has not yet been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_native_free_buffer(ptr: *mut u8, _len: usize) {
    catch_ffi_panic("tona_studio_native_free_buffer", (), || {
        if ptr.is_null() {
            return;
        }

        // SAFETY: caller guarantees `ptr` was allocated via `CString::into_raw` in `push_server_envelope`
        // and has not yet been freed.
        unsafe {
            drop(CString::from_raw(ptr.cast::<c_char>()));
        }
        record_push_buffer_freed();
    });
}

/// Returns the number of push buffers currently in flight across the C-ABI boundary.
// SAFETY: Unmangled `tona_studio_native_*`-namespaced C-ABI telemetry symbol.
#[unsafe(no_mangle)]
#[must_use]
pub extern "C" fn tona_studio_native_in_flight_buffers() -> usize {
    catch_ffi_panic("tona_studio_native_in_flight_buffers", 0, || {
        IN_FLIGHT_PUSH_BUFFERS.load(Ordering::Acquire)
    })
}

/// Returns the cumulative number of push buffers allocated by the native worker.
// SAFETY: Unmangled `tona_studio_native_*`-namespaced C-ABI telemetry symbol.
#[unsafe(no_mangle)]
#[must_use]
pub extern "C" fn tona_studio_native_total_allocated_buffers() -> usize {
    catch_ffi_panic("tona_studio_native_total_allocated_buffers", 0, || {
        TOTAL_ALLOCATED_PUSH_BUFFERS.load(Ordering::Acquire)
    })
}

/// Returns the cumulative number of push buffers freed across the C-ABI boundary.
// SAFETY: Unmangled `tona_studio_native_*`-namespaced C-ABI telemetry symbol.
#[unsafe(no_mangle)]
#[must_use]
pub extern "C" fn tona_studio_native_total_freed_buffers() -> usize {
    catch_ffi_panic("tona_studio_native_total_freed_buffers", 0, || {
        TOTAL_FREED_PUSH_BUFFERS.load(Ordering::Acquire)
    })
}

/// Destroys a [`NativeStudioInstance`] previously created by [`tona_studio_native_create`].
///
/// Shuts down the background worker thread, joins it, and deallocates all memory.
///
/// # Safety
///
/// `instance` must be either null or a valid pointer returned by [`tona_studio_native_create`]
/// that has not been previously destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tona_studio_native_destroy(instance: *mut NativeStudioInstance) {
    catch_ffi_panic("tona_studio_native_destroy", (), || {
        if instance.is_null() {
            return;
        }

        // SAFETY: caller guarantees instance was allocated by Box::into_raw in tona_studio_native_create
        // and relinquishes ownership.
        let inst = unsafe { Box::from_raw(instance) };
        drop(inst);
    });
}

/// Synchronously clears all registered worker event callbacks and stops background worker threads
/// without freeing [`NativeStudioInstance`] pointers.
///
/// Safe to invoke from host lifecycle teardown hooks before the Dart isolate is destroyed.
// SAFETY: Unmangled `tona_studio_native_*`-namespaced C-ABI lifecycle symbol.
#[unsafe(no_mangle)]
pub extern "C" fn tona_studio_native_quiesce_callbacks() {
    catch_ffi_panic("tona_studio_native_quiesce_callbacks", (), || {
        crate::worker::quiesce_all_native_workers();
    });
}

#[cfg(target_os = "android")]
static ANDROID_CONTEXT_INIT: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// Quiesces all active native studio callbacks and audio workers from `MainActivity.onDestroy()`
/// before `super.onDestroy()` tears down the Dart isolate and deletes `NativeCallable` listeners.
///
/// # Safety
///
/// Invoked by the Android JVM with valid JNI caller arguments.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_dev_tona_studio_MainActivity_nativeQuiesceCallbacks(
    _env: *mut jni_sys::JNIEnv,
    _class: jni_sys::jclass,
) {
    catch_ffi_panic("nativeQuiesceCallbacks", (), || {
        crate::worker::quiesce_all_native_workers();
    });
}

/// Initializes [`ndk_context`] from `FlutterActivity` so Android `cpal` (`AAudio` / `AudioManager`)
/// can enumerate devices and open low-latency hardware audio streams on worker threads.
///
/// # Safety
///
/// Must be invoked by the Android JVM with a valid `JNIEnv` pointer and `Context` local reference.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_dev_tona_studio_MainActivity_nativeInitAndroidContext(
    env: *mut jni_sys::JNIEnv,
    _class: jni_sys::jclass,
    context: jni_sys::jobject,
) {
    catch_ffi_panic("nativeInitAndroidContext", (), || {
        if env.is_null() || context.is_null() {
            return;
        }
        ANDROID_CONTEXT_INIT.get_or_init(|| {
            let mut vm: *mut jni_sys::JavaVM = ptr::null_mut();
            // SAFETY: `env` is a valid non-null `JNIEnv*` supplied by the JVM on this thread,
            // and `context` is a live `android.content.Context` local reference promoted to a
            // process-lifetime JNI `GlobalRef` before registering once with `ndk_context`.
            unsafe {
                let fns = *env;
                if fns.is_null() {
                    return;
                }
                let rc = ((*fns).v1_1.GetJavaVM)(env, &raw mut vm);
                if rc != jni_sys::JNI_OK || vm.is_null() {
                    return;
                }
                let global_ctx = ((*fns).v1_1.NewGlobalRef)(env, context);
                if global_ctx.is_null() {
                    return;
                }
                ndk_context::initialize_android_context(vm.cast(), global_ctx.cast());
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_boundary_catches_panics_without_unwinding_across_c_abi() {
        let ptr_res: *mut NativeStudioInstance =
            catch_ffi_panic("test_ptr", ptr::null_mut(), || {
                panic!("simulated create panic")
            });
        assert!(ptr_res.is_null());

        let bool_res = catch_ffi_panic("test_bool", false, || {
            panic!("simulated post_command {}", 42)
        });
        assert!(!bool_res);

        let count_res = catch_ffi_panic("test_usize", 0_usize, || panic!("simulated counter"));
        assert_eq!(count_res, 0);
    }

    #[test]
    fn ffi_entry_points_handle_null_inputs_and_clean_lifecycle() {
        // SAFETY: Passing null pointers exercises documented null guards on every C-ABI function.
        unsafe {
            tona_studio_native_register_callback(ptr::null_mut(), None);
            assert!(!tona_studio_native_post_command(
                ptr::null_mut(),
                ptr::null()
            ));
            assert!(!tona_studio_native_post_command_bytes(
                ptr::null_mut(),
                ptr::null(),
                0,
            ));
            tona_studio_native_free_string(ptr::null_mut());
            tona_studio_native_free_buffer(ptr::null_mut(), 0);
            tona_studio_native_destroy(ptr::null_mut());
        }

        let inst = tona_studio_native_create();
        assert!(!inst.is_null());
        let _in_flight = tona_studio_native_in_flight_buffers();
        let _alloc = tona_studio_native_total_allocated_buffers();
        let _freed = tona_studio_native_total_freed_buffers();
        tona_studio_native_quiesce_callbacks();
        // SAFETY: `inst` was created above; `quiesce_callbacks` stops callbacks/threads without
        // freeing `inst`, so `tona_studio_native_destroy` remains valid and idempotent on shutdown.
        unsafe {
            tona_studio_native_register_callback(inst, None);
            tona_studio_native_destroy(inst);
        }
    }
}
