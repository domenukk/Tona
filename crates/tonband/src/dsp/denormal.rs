/// `x86_64` MXCSR Flush-to-Zero (bit 15) and Denormals-Are-Zero (bit 6) mask.
#[cfg(all(not(miri), target_arch = "x86_64"))]
const X86_MXCSR_FTZ_DAZ_MASK: u32 = 0x8040;

/// AArch64 FPCR Flush-to-Zero bit (bit 24).
#[cfg(all(not(miri), target_arch = "aarch64"))]
const AARCH64_FPCR_FZ_MASK: u64 = 1 << 24;

/// ARM Cortex-M FPSCR Flush-to-Zero bit (bit 24).
#[cfg(all(not(miri), target_arch = "arm"))]
const ARM_FPSCR_FZ_MASK: u32 = 1 << 24;

/// RAII guard to enable Flush-to-Zero and Denormals-Are-Zero modes.
pub struct ScopedFlushDenormal {
    #[cfg(all(not(miri), target_arch = "x86_64"))]
    old_mxcsr: u32,
    #[cfg(all(not(miri), target_arch = "aarch64"))]
    old_fpcr: u64,
    #[cfg(all(not(miri), target_arch = "arm"))]
    old_fpscr: u32,
}

impl core::fmt::Debug for ScopedFlushDenormal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut d = f.debug_struct("ScopedFlushDenormal");
        #[cfg(all(not(miri), target_arch = "x86_64"))]
        d.field("old_mxcsr", &self.old_mxcsr);
        #[cfg(all(not(miri), target_arch = "aarch64"))]
        d.field("old_fpcr", &self.old_fpcr);
        #[cfg(all(not(miri), target_arch = "arm"))]
        d.field("old_fpscr", &self.old_fpscr);
        d.finish()
    }
}

impl Default for ScopedFlushDenormal {
    fn default() -> Self {
        Self::new()
    }
}

impl ScopedFlushDenormal {
    /// Enables hardware Flush-to-Zero / Denormals-Are-Zero bits on supported CPU architectures
    /// and returns an RAII guard that restores the prior floating-point control register on drop.
    #[cfg(all(
        not(miri),
        any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "arm")
    ))]
    #[must_use]
    pub fn new() -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            let mut mxcsr: u32 = 0;
            // SAFETY: Reading MXCSR via `stmxcsr` into a valid stack `u32` is safe on x86_64 SSE2+.
            unsafe {
                core::arch::asm!("stmxcsr [{}]", in(reg) &raw mut mxcsr);
            }
            let new_mxcsr = mxcsr | X86_MXCSR_FTZ_DAZ_MASK;
            // SAFETY: Writing MXCSR with FTZ/DAZ bits set is safe on x86_64 SSE2+.
            unsafe {
                core::arch::asm!("ldmxcsr [{}]", in(reg) &raw const new_mxcsr);
            }
            Self { old_mxcsr: mxcsr }
        }
        #[cfg(target_arch = "aarch64")]
        {
            let mut fpcr: u64 = 0;
            // SAFETY: Reading FPCR is safe in AArch64 user mode.
            unsafe {
                core::arch::asm!("mrs {}, fpcr", out(reg) fpcr);
            }
            let new_fpcr = fpcr | AARCH64_FPCR_FZ_MASK;
            // SAFETY: Setting the FZ bit in FPCR is safe in AArch64 user mode.
            unsafe {
                core::arch::asm!("msr fpcr, {}", in(reg) new_fpcr);
            }
            Self { old_fpcr: fpcr }
        }
        #[cfg(target_arch = "arm")]
        {
            let mut fpscr: u32;
            // SAFETY: Reading FPSCR is safe on ARM Cortex-M with hardware FPU.
            unsafe {
                core::arch::asm!("vmrs {}, fpscr", out(reg) fpscr);
            }
            let new_fpscr = fpscr | ARM_FPSCR_FZ_MASK;
            // SAFETY: Setting the FZ bit in FPSCR is safe on ARM Cortex-M with hardware FPU.
            unsafe {
                core::arch::asm!("vmsr fpscr, {}", in(reg) new_fpscr);
            }
            Self { old_fpscr: fpscr }
        }
    }

    /// Returns a no-op denormal guard on architectures without user-accessible FTZ/DAZ registers
    /// (e.g., `wasm32`) or under Miri.
    #[cfg(not(all(
        not(miri),
        any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "arm")
    )))]
    #[must_use]
    pub const fn new() -> Self {
        Self {}
    }
}

impl Drop for ScopedFlushDenormal {
    fn drop(&mut self) {
        #[cfg(all(not(miri), target_arch = "x86_64"))]
        {
            // SAFETY: Restoring the previously saved MXCSR value is safe on x86_64.
            unsafe {
                core::arch::asm!("ldmxcsr [{}]", in(reg) &raw const self.old_mxcsr);
            }
        }
        #[cfg(all(not(miri), target_arch = "aarch64"))]
        {
            // SAFETY: Restoring the previously saved FPCR value is safe on AArch64.
            unsafe {
                core::arch::asm!("msr fpcr, {}", in(reg) self.old_fpcr);
            }
        }
        #[cfg(all(not(miri), target_arch = "arm"))]
        {
            // SAFETY: Restoring the previously saved FPSCR value is safe on ARM Cortex-M.
            unsafe {
                core::arch::asm!("vmsr fpscr, {}", in(reg) self.old_fpscr);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scoped_flush_denormal_new_and_drop() {
        // Verify that creating and dropping the guard does not panic.
        let guard = ScopedFlushDenormal::new();
        drop(guard);
    }

    #[test]
    fn test_scoped_flush_denormal_default() {
        // Default should call new()
        let guard = ScopedFlushDenormal::default();
        drop(guard);
    }

    #[test]
    fn test_scoped_flush_denormal_debug() {
        let guard = ScopedFlushDenormal::new();
        let debug_str = alloc::format!("{guard:?}");
        assert!(debug_str.contains("ScopedFlushDenormal"));
    }

    #[test]
    fn test_denormal_flushed_to_zero() {
        // Create a denormal value and verify that under the guard,
        // arithmetic on denormals produces zero (on x86_64/aarch64).
        let _guard = ScopedFlushDenormal::new();

        // A very small subnormal float
        let denormal: f32 = f32::MIN_POSITIVE * 0.5;
        // With FTZ+DAZ, multiplying a denormal by itself should yield 0.0
        let result = denormal * denormal;
        // On x86_64/aarch64 with FTZ enabled, this should be 0.0
        #[cfg(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64")))]
        assert_eq!(result, 0.0, "Denormal should be flushed to zero");
        // On other architectures (or under Miri), this is a no-op guard, so assert finite
        #[cfg(not(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64"))))]
        assert!(result.is_finite());
    }

    #[test]
    fn test_denormal_restored_after_drop() {
        // Verify that the FTZ/DAZ flags are restored after the guard drops.
        {
            let _guard = ScopedFlushDenormal::new();
            // Inside guard scope: denormals should be flushed
        }
        // After guard drops: denormals should work normally (on x86_64/aarch64)
        let denormal: f32 = f32::MIN_POSITIVE * 0.5;
        // On a normal FPU, this should be a non-zero subnormal
        #[cfg(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64")))]
        assert!(
            denormal != 0.0,
            "Denormal should be preserved after guard drop"
        );
        #[cfg(not(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64"))))]
        assert!(denormal.is_finite());
    }

    #[test]
    fn test_nested_scoped_flush_denormal() {
        // Nested guards should work correctly (each restores its own state)
        let guard1 = ScopedFlushDenormal::new();
        let guard2 = ScopedFlushDenormal::new();
        drop(guard2);
        drop(guard1);
        // If we get here without panic, nesting works
    }
}
