//! VST3 `IParameterChanges` / `IParamValueQueue` COM implementations, including a
//! zero-RT-allocation pre-allocated host pool (`HostParamChangesPool`).

use std::sync::atomic::{AtomicU32, Ordering};

use audio_engine::modules::plugin_host_common::{
    MAX_MOD_SLOTS, MAX_PLANAR_FRAMES, PARAM_ECHO_RING_CAPACITY, ShmParamEcho,
};
use vst3::Steinberg::{
    FUnknown_iid, TUID,
    Vst::{IParamValueQueue_iid, IParameterChanges, IParameterChanges_iid},
    kNoInterface, kResultFalse, kResultOk, tresult,
};

/// Maximum number of distinct parameter queues pre-allocated per audio block.
pub const MAX_PREALLOCATED_PARAM_QUEUES: usize = 64;

#[repr(C)]
pub struct IParamValueQueueVtbl {
    pub query_interface: unsafe extern "system" fn(
        *mut IParamValueQueueRaw,
        *const TUID,
        *mut *mut std::ffi::c_void,
    ) -> tresult,
    pub add_ref: unsafe extern "system" fn(*mut IParamValueQueueRaw) -> u32,
    pub release: unsafe extern "system" fn(*mut IParamValueQueueRaw) -> u32,
    pub get_parameter_id: unsafe extern "system" fn(*mut IParamValueQueueRaw) -> u32,
    pub get_point_count: unsafe extern "system" fn(*mut IParamValueQueueRaw) -> i32,
    pub get_point:
        unsafe extern "system" fn(*mut IParamValueQueueRaw, i32, *mut i32, *mut f64) -> tresult,
    pub add_point:
        unsafe extern "system" fn(*mut IParamValueQueueRaw, i32, f64, *mut i32) -> tresult,
}

impl std::fmt::Debug for IParamValueQueueVtbl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IParamValueQueueVtbl")
            .finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IParamValueQueueRaw {
    pub vtbl: *const IParamValueQueueVtbl,
    pub ref_count: AtomicU32,
    pub param_id: u32,
    pub point_count: i32,
    pub points: *const f32,
    pub stride: i32,
    pub max_frames: i32,
}

impl std::fmt::Debug for IParamValueQueueRaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IParamValueQueueRaw")
            .field("param_id", &self.param_id)
            .field("point_count", &self.point_count)
            .field("stride", &self.stride)
            .field("max_frames", &self.max_frames)
            .finish_non_exhaustive()
    }
}

// SAFETY: VST3 COM vtable callback — `this`, `iid`, and `obj` are valid pointers per COM contract.
unsafe extern "system" fn param_queue_query_interface(
    this: *mut IParamValueQueueRaw,
    iid: *const TUID,
    obj: *mut *mut std::ffi::c_void,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || iid.is_null() || obj.is_null() {
            return kResultFalse;
        }
        // SAFETY: Pointers checked non-null above.
        unsafe {
            if *iid == IParamValueQueue_iid || *iid == FUnknown_iid {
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
            eprintln!("tonband-plugin-host: panic caught in IParameterChanges callback");
            kNoInterface
        }
    }
}

// SAFETY: VST3 COM vtable callback — `this` is valid per COM contract.
unsafe extern "system" fn param_queue_add_ref(this: *mut IParamValueQueueRaw) -> u32 {
    if this.is_null() {
        return 1;
    }
    // SAFETY: `this` checked non-null.
    unsafe { (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

// SAFETY: VST3 COM vtable callback — heap-owned queue deallocates when refcount hits zero.
pub unsafe extern "system" fn param_queue_release(this: *mut IParamValueQueueRaw) -> u32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() {
            return 0;
        }
        // SAFETY: `this` checked non-null.
        let old_count = unsafe { (*this).ref_count.fetch_sub(1, Ordering::Release) };
        if old_count == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            // SAFETY: Refcount reached zero; exclusive ownership transferred for deallocation.
            unsafe { drop(Box::from_raw(this)) };
        }
        old_count.saturating_sub(1)
    })) {
        Ok(rem) => rem,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in param release callback");
            0
        }
    }
}

// SAFETY: VST3 COM vtable callback — pool-owned queue never deallocates on release.
unsafe extern "system" fn pooled_param_queue_release(this: *mut IParamValueQueueRaw) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` checked non-null.
    unsafe {
        (*this)
            .ref_count
            .fetch_sub(1, Ordering::AcqRel)
            .saturating_sub(1)
    }
}

// SAFETY: VST3 COM vtable callback — `this` is valid per COM contract.
unsafe extern "system" fn param_queue_get_parameter_id(this: *mut IParamValueQueueRaw) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` checked non-null.
    unsafe { (*this).param_id }
}

// SAFETY: VST3 COM vtable callback — `this` is valid per COM contract.
unsafe extern "system" fn param_queue_get_point_count(this: *mut IParamValueQueueRaw) -> i32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` checked non-null.
    unsafe { (*this).point_count }
}

// SAFETY: VST3 COM vtable callback — validates pointers and point index bounds.
unsafe extern "system" fn param_queue_get_point(
    this: *mut IParamValueQueueRaw,
    index: i32,
    sample_offset: *mut i32,
    value: *mut f64,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || sample_offset.is_null() || value.is_null() {
            return 1;
        }
        // SAFETY: Pointers verified non-null and index bounds checked below.
        unsafe {
            if index >= 0 && index < (*this).point_count && !(*this).points.is_null() {
                let stride = if (*this).stride > 0 {
                    (*this).stride
                } else {
                    1
                };
                let max_frames = if (*this).max_frames > 0 {
                    (*this).max_frames
                } else {
                    (*this).point_count
                };
                let offset = (index * stride).min(max_frames - 1);
                *sample_offset = offset;
                *value = f64::from(*(*this).points.add(offset as usize));
                0
            } else {
                1
            }
        }
    })) {
        Ok(res) => res,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in param point callback");
            1
        }
    }
}

thread_local! {
    pub static OUTPUT_PARAM_CHANGES: std::cell::RefCell<Vec<(u32, i32, f64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

// SAFETY: VST3 COM vtable callback — pushes output parameter change into thread-local ring.
unsafe extern "system" fn param_queue_add_point(
    this: *mut IParamValueQueueRaw,
    sample_offset: i32,
    value: f64,
    _index: *mut i32,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() {
            return 1;
        }
        // SAFETY: `this` checked non-null.
        let param_id = unsafe { (*this).param_id };
        OUTPUT_PARAM_CHANGES.with(|changes| {
            let mut vec = changes.borrow_mut();
            if vec.len() < PARAM_ECHO_RING_CAPACITY {
                vec.push((param_id, sample_offset, value));
            }
        });
        0
    })) {
        Ok(res) => res,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in param point callback");
            1
        }
    }
}

pub static PARAM_QUEUE_VTBL: IParamValueQueueVtbl = IParamValueQueueVtbl {
    query_interface: param_queue_query_interface,
    add_ref: param_queue_add_ref,
    release: param_queue_release,
    get_parameter_id: param_queue_get_parameter_id,
    get_point_count: param_queue_get_point_count,
    get_point: param_queue_get_point,
    add_point: param_queue_add_point,
};

static POOLED_PARAM_QUEUE_VTBL: IParamValueQueueVtbl = IParamValueQueueVtbl {
    query_interface: param_queue_query_interface,
    add_ref: param_queue_add_ref,
    release: pooled_param_queue_release,
    get_parameter_id: param_queue_get_parameter_id,
    get_point_count: param_queue_get_point_count,
    get_point: param_queue_get_point,
    add_point: param_queue_add_point,
};

#[repr(C)]
pub struct IParameterChangesVtbl {
    pub query_interface: unsafe extern "system" fn(
        *mut IParameterChangesRaw,
        *const TUID,
        *mut *mut std::ffi::c_void,
    ) -> tresult,
    pub add_ref: unsafe extern "system" fn(*mut IParameterChangesRaw) -> u32,
    pub release: unsafe extern "system" fn(*mut IParameterChangesRaw) -> u32,
    pub get_parameter_count: unsafe extern "system" fn(*mut IParameterChangesRaw) -> i32,
    pub get_parameter_data:
        unsafe extern "system" fn(*mut IParameterChangesRaw, i32) -> *mut IParamValueQueueRaw,
    pub add_parameter_data: unsafe extern "system" fn(
        *mut IParameterChangesRaw,
        *const u32,
        *mut i32,
    ) -> *mut IParamValueQueueRaw,
}

impl std::fmt::Debug for IParameterChangesVtbl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IParameterChangesVtbl")
            .finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IParameterChangesRaw {
    pub vtbl: *const IParameterChangesVtbl,
    pub ref_count: AtomicU32,
    pub queues: Vec<*mut IParamValueQueueRaw>,
    /// Optional pre-allocated queue pool backing zero-alloc `add_parameter_data` calls.
    pub pool_base: *mut IParamValueQueueRaw,
    pub pool_capacity: usize,
    pub pool_used: usize,
}

impl Drop for IParameterChangesRaw {
    fn drop(&mut self) {
        if self.pool_base.is_null() {
            for &q in &self.queues {
                if !q.is_null() {
                    // SAFETY: Heap-allocated queues owned by standalone `IParameterChangesRaw`.
                    unsafe {
                        let rem = param_queue_release(q);
                        if rem == u32::MAX {
                            eprintln!("param_queue_release underflow");
                        }
                    }
                }
            }
        }
    }
}

impl std::fmt::Debug for IParameterChangesRaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IParameterChangesRaw")
            .field("queues_len", &self.queues.len())
            .field("pool_used", &self.pool_used)
            .finish_non_exhaustive()
    }
}

// SAFETY: VST3 COM vtable callback — validates pointers before dereferencing.
unsafe extern "system" fn param_changes_query_interface(
    this: *mut IParameterChangesRaw,
    iid: *const TUID,
    obj: *mut *mut std::ffi::c_void,
) -> tresult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || iid.is_null() || obj.is_null() {
            return kResultFalse;
        }
        // SAFETY: Pointers checked non-null above.
        unsafe {
            if *iid == IParameterChanges_iid || *iid == FUnknown_iid {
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
            eprintln!("tonband-plugin-host: panic caught in IParameterChanges callback");
            kNoInterface
        }
    }
}

// SAFETY: VST3 COM vtable callback — `this` is valid per COM contract.
unsafe extern "system" fn param_changes_add_ref(this: *mut IParameterChangesRaw) -> u32 {
    if this.is_null() {
        return 1;
    }
    // SAFETY: `this` verified non-null.
    unsafe { (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

// SAFETY: VST3 COM vtable callback — heap-owned container deallocates on zero refcount.
#[cfg(test)]
pub unsafe extern "system" fn param_changes_release(this: *mut IParameterChangesRaw) -> u32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() {
            return 0;
        }
        // SAFETY: `this` verified non-null.
        let old_count = unsafe { (*this).ref_count.fetch_sub(1, Ordering::Release) };
        if old_count == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            // SAFETY: Refcount reached zero; exclusive ownership transferred.
            unsafe { drop(Box::from_raw(this)) };
        }
        old_count.saturating_sub(1)
    })) {
        Ok(rem) => rem,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in param release callback");
            0
        }
    }
}

// SAFETY: VST3 COM vtable callback — host-owned container never frees on plugin release.
unsafe extern "system" fn pooled_param_changes_release(this: *mut IParameterChangesRaw) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` verified non-null.
    unsafe {
        (*this)
            .ref_count
            .fetch_sub(1, Ordering::AcqRel)
            .saturating_sub(1)
    }
}

// SAFETY: VST3 COM vtable callback — `this` is valid per COM contract.
unsafe extern "system" fn param_changes_get_parameter_count(
    this: *mut IParameterChangesRaw,
) -> i32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` verified non-null.
    unsafe { (*this).queues.len() as i32 }
}

// SAFETY: VST3 COM vtable callback — bounds-checked queue lookup.
unsafe extern "system" fn param_changes_get_parameter_data(
    this: *mut IParameterChangesRaw,
    index: i32,
) -> *mut IParamValueQueueRaw {
    if this.is_null() || index < 0 {
        return std::ptr::null_mut();
    }
    // SAFETY: `this` verified non-null; `index` bounds-checked.
    let queues = unsafe { &(*this).queues };
    queues
        .get(index as usize)
        .copied()
        .unwrap_or(std::ptr::null_mut())
}

// SAFETY: VST3 COM vtable callback — serves pre-allocated slot when pooled, else heap fallback.
unsafe extern "system" fn param_changes_add_parameter_data(
    this: *mut IParameterChangesRaw,
    id: *const u32,
    index: *mut i32,
) -> *mut IParamValueQueueRaw {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if this.is_null() || id.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY: `this` and `id` verified non-null.
        let param_id = unsafe { *id };
        // SAFETY: `this` is uniquely accessed on the audio thread during `process()`.
        let container = unsafe { &mut *this };
        if !container.pool_base.is_null() {
            if container.pool_used >= container.pool_capacity {
                return std::ptr::null_mut();
            }
            // SAFETY: `pool_used < pool_capacity` inside host-owned pre-allocated queue array.
            let slot = unsafe { container.pool_base.add(container.pool_used) };
            container.pool_used += 1;
            // SAFETY: `slot` points to an initialized `IParamValueQueueRaw` inside the pool.
            unsafe {
                (*slot).vtbl = &raw const POOLED_PARAM_QUEUE_VTBL;
                (*slot).ref_count.store(1, Ordering::Relaxed);
                (*slot).param_id = param_id;
                (*slot).point_count = 0;
                (*slot).points = std::ptr::null();
                (*slot).stride = 1;
                (*slot).max_frames = 0;
            }
            if !index.is_null() {
                // SAFETY: `index` verified non-null.
                unsafe { *index = container.queues.len() as i32 };
            }
            if container.queues.len() < container.queues.capacity() {
                container.queues.push(slot);
            }
            return slot;
        }
        let q = Box::new(IParamValueQueueRaw {
            vtbl: &raw const PARAM_QUEUE_VTBL,
            ref_count: AtomicU32::new(1),
            param_id,
            point_count: 0,
            points: std::ptr::null(),
            stride: 1,
            max_frames: 0,
        });
        let raw_q = Box::into_raw(q);
        if !index.is_null() {
            // SAFETY: `index` verified non-null.
            unsafe { *index = container.queues.len() as i32 };
        }
        container.queues.push(raw_q);
        raw_q
    })) {
        Ok(ptr) => ptr,
        Err(_panic) => {
            eprintln!("tonband-plugin-host: panic caught in add_parameter_data callback");
            std::ptr::null_mut()
        }
    }
}

#[cfg(test)]
pub static PARAM_CHANGES_VTBL: IParameterChangesVtbl = IParameterChangesVtbl {
    query_interface: param_changes_query_interface,
    add_ref: param_changes_add_ref,
    release: param_changes_release,
    get_parameter_count: param_changes_get_parameter_count,
    get_parameter_data: param_changes_get_parameter_data,
    add_parameter_data: param_changes_add_parameter_data,
};

static POOLED_PARAM_CHANGES_VTBL: IParameterChangesVtbl = IParameterChangesVtbl {
    query_interface: param_changes_query_interface,
    add_ref: param_changes_add_ref,
    release: pooled_param_changes_release,
    get_parameter_count: param_changes_get_parameter_count,
    get_parameter_data: param_changes_get_parameter_data,
    add_parameter_data: param_changes_add_parameter_data,
};

/// Pre-allocated zero-RT-allocation VST3 input + output parameter change COM storage.
#[derive(Debug)]
pub struct HostParamChangesPool {
    in_changes: Box<IParameterChangesRaw>,
    out_changes: Box<IParameterChangesRaw>,
    in_queues: Box<[IParamValueQueueRaw; MAX_PREALLOCATED_PARAM_QUEUES]>,
    out_queues: Box<[IParamValueQueueRaw; MAX_PREALLOCATED_PARAM_QUEUES]>,
    inline_values: Box<[f32; MAX_PREALLOCATED_PARAM_QUEUES]>,
    mod_buffers: Vec<Vec<f32>>,
    in_count: usize,
}

impl HostParamChangesPool {
    /// Allocates all VST3 parameter change COM structs and modulation buffers once at startup.
    #[must_use]
    pub fn new() -> Self {
        let make_queue = || IParamValueQueueRaw {
            vtbl: &raw const POOLED_PARAM_QUEUE_VTBL,
            ref_count: AtomicU32::new(1),
            param_id: 0,
            point_count: 0,
            points: std::ptr::null(),
            stride: 1,
            max_frames: 0,
        };
        let mut in_queues = Box::new(std::array::from_fn(|_| make_queue()));
        let mut out_queues = Box::new(std::array::from_fn(|_| make_queue()));
        let in_changes = Box::new(IParameterChangesRaw {
            vtbl: &raw const POOLED_PARAM_CHANGES_VTBL,
            ref_count: AtomicU32::new(1),
            queues: Vec::with_capacity(MAX_PREALLOCATED_PARAM_QUEUES),
            pool_base: in_queues.as_mut_ptr(),
            pool_capacity: MAX_PREALLOCATED_PARAM_QUEUES,
            pool_used: 0,
        });
        let out_changes = Box::new(IParameterChangesRaw {
            vtbl: &raw const POOLED_PARAM_CHANGES_VTBL,
            ref_count: AtomicU32::new(1),
            queues: Vec::with_capacity(MAX_PREALLOCATED_PARAM_QUEUES),
            pool_base: out_queues.as_mut_ptr(),
            pool_capacity: MAX_PREALLOCATED_PARAM_QUEUES,
            pool_used: 0,
        });
        Self {
            in_changes,
            out_changes,
            in_queues,
            out_queues,
            inline_values: Box::new([0.0_f32; MAX_PREALLOCATED_PARAM_QUEUES]),
            mod_buffers: vec![vec![0.0_f32; MAX_PLANAR_FRAMES]; MAX_MOD_SLOTS],
            in_count: 0,
        }
    }

    /// Resets both input and output COM containers for the next audio block (zero allocations).
    pub fn begin_block(&mut self) {
        self.in_count = 0;
        self.in_changes.queues.clear();
        self.in_changes.pool_base = self.in_queues.as_mut_ptr();
        self.in_changes.pool_used = 0;
        self.in_changes.ref_count.store(1, Ordering::Relaxed);
        self.out_changes.queues.clear();
        self.out_changes.pool_base = self.out_queues.as_mut_ptr();
        self.out_changes.pool_used = 0;
        self.out_changes.ref_count.store(1, Ordering::Relaxed);
        OUTPUT_PARAM_CHANGES.with(|c| {
            let mut v = c.borrow_mut();
            if v.capacity() < PARAM_ECHO_RING_CAPACITY {
                let needed = PARAM_ECHO_RING_CAPACITY - v.len();
                v.reserve(needed);
            }
            v.clear();
        });
    }

    /// Appends a single-point parameter update into the pre-allocated input queue pool.
    pub fn push_single_point(&mut self, param_id: u32, normalized_value: f32) {
        if self.in_count >= MAX_PREALLOCATED_PARAM_QUEUES {
            return;
        }
        let idx = self.in_count;
        self.in_count += 1;
        self.inline_values[idx] = normalized_value;
        let pt_ptr = &raw const self.inline_values[idx];
        let q = &mut self.in_queues[idx];
        q.vtbl = &raw const POOLED_PARAM_QUEUE_VTBL;
        q.ref_count.store(1, Ordering::Relaxed);
        q.param_id = param_id;
        q.point_count = 1;
        q.points = pt_ptr;
        q.stride = 1;
        q.max_frames = 1;
        self.in_changes.queues.push(&raw mut *q);
    }

    /// Returns a mutable pre-allocated modulation buffer for `slot_idx`.
    #[must_use]
    pub fn mod_buffer_mut(&mut self, slot_idx: usize) -> Option<&mut [f32]> {
        self.mod_buffers.get_mut(slot_idx).map(Vec::as_mut_slice)
    }

    /// Binds pre-populated `mod_buffers[slot_idx]` to a pre-allocated input queue.
    pub fn push_mod_slot_queue(
        &mut self,
        slot_idx: usize,
        param_id: u32,
        point_count: i32,
        stride: i32,
        frames: i32,
    ) {
        if self.in_count >= MAX_PREALLOCATED_PARAM_QUEUES || slot_idx >= self.mod_buffers.len() {
            return;
        }
        let idx = self.in_count;
        self.in_count += 1;
        let pt_ptr = self.mod_buffers[slot_idx].as_ptr();
        let q = &mut self.in_queues[idx];
        q.vtbl = &raw const POOLED_PARAM_QUEUE_VTBL;
        q.ref_count.store(1, Ordering::Relaxed);
        q.param_id = param_id;
        q.point_count = point_count;
        q.points = pt_ptr;
        q.stride = stride;
        q.max_frames = frames;
        self.in_changes.queues.push(&raw mut *q);
    }

    /// Returns COM interface pointers `(input_param_changes, output_param_changes)` for `ProcessData`.
    #[must_use]
    pub const fn as_vst_ptrs(&mut self) -> (*mut IParameterChanges, *mut IParameterChanges) {
        (
            (&raw mut *self.in_changes).cast::<IParameterChanges>(),
            (&raw mut *self.out_changes).cast::<IParameterChanges>(),
        )
    }

    /// Drains plugin-emitted output parameter changes into `out` as [`ShmParamEcho`].
    pub fn drain_output_echoes(out: &mut Vec<ShmParamEcho>) {
        out.clear();
        OUTPUT_PARAM_CHANGES.with(|c| {
            let mut changes = c.borrow_mut();
            for &(param_id, _offset, value) in changes.iter() {
                if out.len() < out.capacity() {
                    out.push(ShmParamEcho {
                        param_id,
                        flags: 0,
                        value,
                    });
                }
            }
            changes.clear();
        });
    }
}
