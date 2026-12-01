use core::sync::atomic::{AtomicU32, Ordering};

pub static ACTIVE_VOICES: AtomicU32 = AtomicU32::new(0);

#[inline]
pub fn active_voices() -> u32 {
    ACTIVE_VOICES.load(Ordering::Relaxed)
}

#[inline]
pub fn set_voices(count: u32) {
    ACTIVE_VOICES.store(count, Ordering::Relaxed);
}

#[inline]
pub fn add_voices(count: u32) {
    if count > 0 {
        ACTIVE_VOICES.fetch_add(count, Ordering::Relaxed);
    }
}

#[inline]
pub fn sub_voices(count: u32) {
    if count > 0 {
        let mut current = ACTIVE_VOICES.load(Ordering::Relaxed);
        loop {
            let new_value = current.saturating_sub(count);
            match ACTIVE_VOICES.compare_exchange_weak(
                current,
                new_value,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(x) => current = x,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Serializes the tests in this module. They all read, mutate, and assert on
    /// the single process-global [`ACTIVE_VOICES`] counter, so without a shared
    /// lock the default multi-threaded test runner interleaves their
    /// read-modify-read sequences and the exact-value assertions race.
    ///
    /// This isolates the *tests* only; it does not alter the production
    /// [`set_voices`]/[`add_voices`]/[`sub_voices`] semantics, which remain
    /// lock-free and correct under real concurrent use.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    /// Acquires the shared test lock, recovering from a poisoned mutex so a
    /// panicking (failing) sibling test does not cascade into spurious failures
    /// in the others.
    fn lock_tests() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reset the global counter to a known state before each logical test.
    fn reset() {
        set_voices(0);
    }

    #[test]
    fn test_set_and_get_voices() {
        let _guard = lock_tests();
        reset();
        set_voices(42);
        assert_eq!(active_voices(), 42);
        set_voices(0);
        assert_eq!(active_voices(), 0);
    }

    #[test]
    fn test_add_voices_increments() {
        let _guard = lock_tests();
        reset();
        let before = active_voices();
        add_voices(5);
        add_voices(3);
        let after = active_voices();
        assert_eq!(after - before, 8);
    }

    #[test]
    fn test_add_zero_voices_is_noop() {
        let _guard = lock_tests();
        reset();
        set_voices(10);
        add_voices(0);
        assert_eq!(active_voices(), 10);
    }

    #[test]
    fn test_sub_voices_decrements() {
        let _guard = lock_tests();
        reset();
        set_voices(10);
        let before = active_voices();
        sub_voices(3);
        let after = active_voices();
        assert_eq!(before - after, 3);
    }

    #[test]
    fn test_sub_voices_saturates_at_zero() {
        let _guard = lock_tests();
        reset();
        set_voices(2);
        sub_voices(10);
        assert_eq!(active_voices(), 0);
    }

    #[test]
    fn test_sub_zero_voices_is_noop() {
        let _guard = lock_tests();
        reset();
        set_voices(5);
        sub_voices(0);
        assert_eq!(active_voices(), 5);
    }
}
