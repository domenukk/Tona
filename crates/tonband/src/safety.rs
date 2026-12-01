use core::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;

std::thread_local! {
    /// Per-thread nesting counter for real-time context guards.
    /// Incremented on `RealTimeGuard::new()`, decremented on `Drop`.
    /// `is_in_real_time_context()` returns `true` when > 0.
    static RT_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Guard to enable real-time safety checks in the current thread.
///
/// Uses a thread-local nesting counter for O(1) creation and lookup.
/// Multiple guards can be nested safely — the context remains active
/// until the outermost guard is dropped.
#[derive(Debug)]
pub struct RealTimeGuard {
    _private: (),
}

impl RealTimeGuard {
    /// Enters a real-time context (or increments the nesting depth).
    #[must_use]
    pub fn new() -> Self {
        RT_DEPTH.with(|c| c.set(c.get().saturating_add(1)));
        Self { _private: () }
    }
}

impl Drop for RealTimeGuard {
    fn drop(&mut self) {
        RT_DEPTH.with(|c| c.set(c.get().saturating_sub(1)));
    }
}

/// Scope guard that temporarily suspends `RT_DEPTH` strictly while `push_deferred_drop_item`
/// drops a displaced item on a saturated `DeferredDropRing`, avoiding both `core::mem::forget`
/// memory leaks and `nounwind` `GlobalAlloc::dealloc` aborts under [`AuditAllocator`].
pub(crate) struct EmergencyOverflowDropScope {
    saved_depth: u32,
}

impl EmergencyOverflowDropScope {
    #[inline]
    #[must_use]
    pub(crate) fn enter() -> Self {
        let saved_depth = RT_DEPTH.with(|c| {
            let prev = c.get();
            c.set(0);
            prev
        });
        Self { saved_depth }
    }
}

impl Drop for EmergencyOverflowDropScope {
    #[inline]
    fn drop(&mut self) {
        RT_DEPTH.with(|c| c.set(self.saved_depth));
    }
}

/// Returns true if the current thread is in a real-time context.
#[must_use]
pub fn is_in_real_time_context() -> bool {
    RT_DEPTH.with(|c| c.get() > 0)
}

#[cfg(test)]
fn clear_real_time_context() {
    RT_DEPTH.with(|c| c.set(0));
}

/// A global allocator wrapper that panics or aborts on allocation in real-time context.
pub struct AuditAllocator<A: GlobalAlloc>(pub A);

impl<A: GlobalAlloc> core::fmt::Debug for AuditAllocator<A> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AuditAllocator").finish()
    }
}

// SAFETY: `AuditAllocator` delegates to the inner `A: GlobalAlloc`; the audit logic only adds checks (no UB), so the contract is upheld.
unsafe impl<A: GlobalAlloc> GlobalAlloc for AuditAllocator<A> {
    // SAFETY: Delegated to `self.0`; layout validity is the caller's
    // responsibility per the `GlobalAlloc` contract.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if is_in_real_time_context() {
            #[cfg(test)]
            {
                if !std::thread::panicking() {
                    clear_real_time_context();
                    let bt = std::backtrace::Backtrace::force_capture();
                    std::println!("RT ALLOC BACKTRACE:\n{bt}");
                    // SAFETY: Intentional panic — AuditAllocator enforces RT safety invariants (test builds only; production aborts).
                    panic!("Allocation in real-time context!");
                }
            }
            #[cfg(not(test))]
            {
                use std::io::Write;
                std::io::stderr()
                    .write_all(b"ERROR: Allocation in real-time context!\n")
                    // NOLINT: best-effort diagnostic; we abort on the next line regardless of whether stderr is writable
                    .ok();
                std::process::abort();
            }
        }
        // SAFETY: Delegating to the inner global allocator.
        unsafe { self.0.alloc(layout) }
    }

    // SAFETY: Delegated to `self.0`; `ptr` and `layout` validity are the
    // caller's responsibility per the `GlobalAlloc` contract.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if is_in_real_time_context() {
            #[cfg(test)]
            {
                if !std::thread::panicking() {
                    clear_real_time_context();
                    // SAFETY: Intentional panic — AuditAllocator enforces RT safety invariants (test builds only; production aborts).
                    panic!("Deallocation in real-time context!");
                }
            }
            #[cfg(not(test))]
            {
                use std::io::Write;
                std::io::stderr()
                    .write_all(b"ERROR: Deallocation in real-time context!\n")
                    // NOLINT: best-effort diagnostic; we abort on the next line regardless of whether stderr is writable
                    .ok();
                std::process::abort();
            }
        }
        // SAFETY: Delegating to the inner global allocator.
        unsafe { self.0.dealloc(ptr, layout) }
    }
}

impl Default for RealTimeGuard {
    fn default() -> Self {
        Self::new()
    }
}

/// A wrapper around `spin::Mutex` that panics or aborts on lock in real-time context.
#[derive(Debug)]
pub struct AuditMutex<T>(pub spin::Mutex<T>);

impl<T> AuditMutex<T> {
    pub const fn new(value: T) -> Self {
        Self(spin::Mutex::new(value))
    }

    /// Locks the mutex, returning a guard.
    ///
    /// # Panics
    ///
    /// In test builds, panics if a lock is acquired while in a real-time
    /// context. In non-test builds, this aborts the process instead.
    pub fn lock(&self) -> spin::MutexGuard<'_, T> {
        if is_in_real_time_context() {
            #[cfg(test)]
            {
                if !std::thread::panicking() {
                    clear_real_time_context();
                    // SAFETY: Intentional panic — AuditMutex enforces RT safety invariants (test builds only; production aborts).
                    panic!("Lock acquired in real-time context!");
                }
            }
            #[cfg(not(test))]
            {
                use std::io::Write;
                std::io::stderr()
                    .write_all(b"ERROR: Lock acquired in real-time context!\n")
                    // NOLINT: best-effort diagnostic; we abort on the next line regardless of whether stderr is writable
                    .ok();
                std::process::abort();
            }
        }
        self.0.lock()
    }
}

#[cfg(test)]
mod tests {
    use core::alloc::{GlobalAlloc, Layout};
    use std::alloc::System;

    use super::*;

    #[global_allocator]
    static A: AuditAllocator<System> = AuditAllocator(System);

    #[test]
    #[should_panic(expected = "Allocation in real-time context!")]
    fn test_allocation_in_rt_context_fails() {
        let allocator = AuditAllocator(System);
        let _guard = RealTimeGuard::new();
        // SAFETY: We need to call `alloc` to test that it panics in RT context.
        // The layout is valid for `i32`.
        unsafe {
            allocator.alloc(Layout::new::<i32>());
        }
    }

    #[test]
    fn test_allocation_outside_rt_context_works() {
        let allocator = AuditAllocator(System);
        // Outside RT context, it should not panic
        // SAFETY: Testing alloc + dealloc outside RT context with a valid layout; pointer immediately deallocated.
        unsafe {
            let ptr = allocator.alloc(Layout::new::<i32>());
            assert!(!ptr.is_null());
            allocator.dealloc(ptr, Layout::new::<i32>());
        }
    }

    #[test]
    #[should_panic(expected = "Lock acquired in real-time context!")]
    fn test_lock_in_rt_context_fails() {
        let mutex = AuditMutex::new(0);
        let _guard = RealTimeGuard::new();
        let _lock_guard = mutex.lock();
    }

    #[test]
    fn test_lock_outside_rt_context_works() {
        let mutex = AuditMutex::new(0);
        let _lock_guard = mutex.lock();
    }
}
