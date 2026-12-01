//! Minimal VST3 `IBStream` COM implementation backed by an in-memory `Vec<u8>`
//! for `IComponent::get_state` / `set_state` and `IEditController::set_component_state`.

use std::{
    ffi::c_void,
    sync::atomic::{AtomicU32, Ordering},
};

use vst3::Steinberg::{
    FUnknown_iid, IBStream, IBStream_::IStreamSeekMode_, IBStream_iid, TUID, kInvalidArgument,
    kNoInterface, kResultFalse, kResultOk, tresult,
};

use crate::vst3_backend::vst3_i32;

#[repr(C)]
struct IBStreamVtbl {
    query_interface:
        unsafe extern "system" fn(*mut MemoryBStreamRaw, *const TUID, *mut *mut c_void) -> tresult,
    add_ref: unsafe extern "system" fn(*mut MemoryBStreamRaw) -> u32,
    release: unsafe extern "system" fn(*mut MemoryBStreamRaw) -> u32,
    read: unsafe extern "system" fn(*mut MemoryBStreamRaw, *mut c_void, i32, *mut i32) -> tresult,
    write:
        unsafe extern "system" fn(*mut MemoryBStreamRaw, *const c_void, i32, *mut i32) -> tresult,
    seek: unsafe extern "system" fn(*mut MemoryBStreamRaw, i64, i32, *mut i64) -> tresult,
    tell: unsafe extern "system" fn(*mut MemoryBStreamRaw, *mut i64) -> tresult,
}

/// Stack/host-owned VST3 `IBStream` COM wrapper over a `Vec<u8>`.
#[repr(C)]
pub struct MemoryBStreamRaw {
    vtbl: *const IBStreamVtbl,
    ref_count: AtomicU32,
    data: Vec<u8>,
    pos: usize,
}

impl std::fmt::Debug for MemoryBStreamRaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryBStreamRaw")
            .field("len", &self.data.len())
            .field("pos", &self.pos)
            .finish_non_exhaustive()
    }
}

// SAFETY: VST3 COM callback; validates `this`, `iid`, and `obj` before dereferencing.
unsafe extern "system" fn bstream_query_interface(
    this: *mut MemoryBStreamRaw,
    iid: *const TUID,
    obj: *mut *mut c_void,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || iid.is_null() || obj.is_null() {
            return kResultFalse;
        }
        // SAFETY: Pointers verified non-null above per COM contract.
        unsafe {
            if *iid == IBStream_iid || *iid == FUnknown_iid {
                *obj = this.cast();
                (*this).ref_count.fetch_add(1, Ordering::Relaxed);
                kResultOk
            } else {
                *obj = std::ptr::null_mut();
                kNoInterface
            }
        }
    })) {
        Ok(res) => res,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in IBStream callback");
            kNoInterface
        }
    }
}

// SAFETY: VST3 COM callback; increments host-owned refcount without heap deallocation.
unsafe extern "system" fn bstream_add_ref(this: *mut MemoryBStreamRaw) -> u32 {
    if this.is_null() {
        return 1;
    }
    // SAFETY: `this` verified non-null above.
    unsafe { (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

// SAFETY: VST3 COM callback; decrements host-owned refcount (host drops `MemoryBStreamRaw`).
unsafe extern "system" fn bstream_release(this: *mut MemoryBStreamRaw) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` verified non-null above.
    unsafe {
        (*this)
            .ref_count
            .fetch_sub(1, Ordering::AcqRel)
            .saturating_sub(1)
    }
}

// SAFETY: VST3 COM `IBStream::read`; validates pointer and byte bounds before copying.
unsafe extern "system" fn bstream_read(
    this: *mut MemoryBStreamRaw,
    buffer: *mut c_void,
    num_bytes: i32,
    num_bytes_read: *mut i32,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || buffer.is_null() || num_bytes < 0 {
            return kInvalidArgument;
        }
        // SAFETY: `this` verified non-null and uniquely owned during state RPC.
        let stream = unsafe { &mut *this };
        let req = num_bytes as usize;
        let avail = stream.data.len().saturating_sub(stream.pos);
        let to_read = req.min(avail);
        if to_read > 0 {
            // SAFETY: `buffer` is valid for `num_bytes >= to_read` writable bytes; ranges do not overlap.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    stream.data.as_ptr().add(stream.pos),
                    buffer.cast::<u8>(),
                    to_read,
                );
            }
            stream.pos += to_read;
        }
        if !num_bytes_read.is_null() {
            // SAFETY: `num_bytes_read` verified non-null.
            unsafe { *num_bytes_read = to_read as i32 };
        }
        kResultOk
    })) {
        Ok(res) => res,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in IBStream callback");
            kResultFalse
        }
    }
}

// SAFETY: VST3 COM `IBStream::write`; validates pointer and byte bounds before copying.
unsafe extern "system" fn bstream_write(
    this: *mut MemoryBStreamRaw,
    buffer: *const c_void,
    num_bytes: i32,
    num_bytes_written: *mut i32,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || buffer.is_null() || num_bytes < 0 {
            return kInvalidArgument;
        }
        // SAFETY: `this` verified non-null and uniquely owned during state RPC.
        let stream = unsafe { &mut *this };
        let req = num_bytes as usize;
        if req > 0 {
            // SAFETY: `buffer` is valid for `req` readable bytes per `IBStream::write`.
            let src = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), req) };
            let end = stream.pos.saturating_add(req);
            if end > stream.data.len() {
                stream.data.resize(end, 0);
            }
            stream.data[stream.pos..end].copy_from_slice(src);
            stream.pos = end;
        }
        if !num_bytes_written.is_null() {
            // SAFETY: `num_bytes_written` verified non-null.
            unsafe { *num_bytes_written = req as i32 };
        }
        kResultOk
    })) {
        Ok(res) => res,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in IBStream callback");
            kResultFalse
        }
    }
}

// SAFETY: VST3 COM `IBStream::seek`; bounds-checked cursor repositioning.
unsafe extern "system" fn bstream_seek(
    this: *mut MemoryBStreamRaw,
    pos: i64,
    mode: i32,
    result: *mut i64,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `this` verified non-null.
        let stream = unsafe { &mut *this };
        let base: i64 = if mode == vst3_i32(IStreamSeekMode_::kIBSeekSet) {
            0
        } else if mode == vst3_i32(IStreamSeekMode_::kIBSeekCur) {
            stream.pos as i64
        } else if mode == vst3_i32(IStreamSeekMode_::kIBSeekEnd) {
            stream.data.len() as i64
        } else {
            return kInvalidArgument;
        };
        let target = base.saturating_add(pos);
        if target < 0 {
            return kInvalidArgument;
        }
        stream.pos = target as usize;
        if !result.is_null() {
            // SAFETY: `result` verified non-null.
            unsafe { *result = stream.pos as i64 };
        }
        kResultOk
    })) {
        Ok(res) => res,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in IBStream callback");
            kResultFalse
        }
    }
}

// SAFETY: VST3 COM `IBStream::tell`; writes current stream offset.
unsafe extern "system" fn bstream_tell(this: *mut MemoryBStreamRaw, pos: *mut i64) -> tresult {
    if this.is_null() || pos.is_null() {
        return kInvalidArgument;
    }
    // SAFETY: `this` and `pos` verified non-null.
    unsafe {
        *pos = (*this).pos as i64;
    }
    kResultOk
}

static BSTREAM_VTBL: IBStreamVtbl = IBStreamVtbl {
    query_interface: bstream_query_interface,
    add_ref: bstream_add_ref,
    release: bstream_release,
    read: bstream_read,
    write: bstream_write,
    seek: bstream_seek,
    tell: bstream_tell,
};

impl MemoryBStreamRaw {
    /// Creates a new in-memory `IBStream` initialized with `initial_bytes`.
    #[must_use]
    pub fn new(initial_bytes: Vec<u8>) -> Self {
        Self {
            vtbl: &raw const BSTREAM_VTBL,
            ref_count: AtomicU32::new(1),
            data: initial_bytes,
            pos: 0,
        }
    }

    /// Rewinds the cursor back to byte `0`.
    pub const fn rewind(&mut self) {
        self.pos = 0;
    }

    /// Consumes the stream and returns its accumulated bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }

    /// Borrows this COM object as a `*mut IBStream` for a synchronous COM call.
    #[must_use]
    pub const fn as_ibstream_ptr(&mut self) -> *mut IBStream {
        (&raw mut *self).cast::<IBStream>()
    }
}
