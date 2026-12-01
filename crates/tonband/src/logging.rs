// Re-export log macros or define hidden no-ops re-exported strictly inside `logging`
// so Cargo feature additivity (`--features logging`) never removes public crate-root items.

#[cfg(feature = "logging")]
pub use log::{debug, error, info, trace, warn};

#[cfg(not(feature = "logging"))]
mod noop {
    #[doc(hidden)]
    #[macro_export]
    macro_rules! __tonband_noop_debug {
        (target: $target:expr, $($arg:tt)+) => { { let _target = &$target; let _args = format_args!($($arg)+); } };
        ($($arg:tt)+) => { { let _args = format_args!($($arg)+); } };
    }

    #[doc(hidden)]
    #[macro_export]
    macro_rules! __tonband_noop_error {
        (target: $target:expr, $($arg:tt)+) => { { let _target = &$target; let _args = format_args!($($arg)+); } };
        ($($arg:tt)+) => { { let _args = format_args!($($arg)+); } };
    }

    #[doc(hidden)]
    #[macro_export]
    macro_rules! __tonband_noop_info {
        (target: $target:expr, $($arg:tt)+) => { { let _target = &$target; let _args = format_args!($($arg)+); } };
        ($($arg:tt)+) => { { let _args = format_args!($($arg)+); } };
    }

    #[doc(hidden)]
    #[macro_export]
    macro_rules! __tonband_noop_trace {
        (target: $target:expr, $($arg:tt)+) => { { let _target = &$target; let _args = format_args!($($arg)+); } };
        ($($arg:tt)+) => { { let _args = format_args!($($arg)+); } };
    }

    #[doc(hidden)]
    #[macro_export]
    macro_rules! __tonband_noop_warn {
        (target: $target:expr, $($arg:tt)+) => { { let _target = &$target; let _args = format_args!($($arg)+); } };
        ($($arg:tt)+) => { { let _args = format_args!($($arg)+); } };
    }
}

#[cfg(not(feature = "logging"))]
pub use crate::{
    __tonband_noop_debug as debug, __tonband_noop_error as error, __tonband_noop_info as info,
    __tonband_noop_trace as trace, __tonband_noop_warn as warn,
};

#[cfg(all(
    not(feature = "std"),
    not(target_arch = "wasm32"),
    target_arch = "arm",
    target_os = "none"
))]
#[macro_export]
macro_rules! qemu_log {
    ($($arg:tt)*) => {
        {
            const SYSINFO_CHIP_ID_ADDR: usize = 0x4000_0000;
            const QEMU_DEBUG_PORT_ADDR: usize = 0x5000_0A04;
            let formatted_args = format_args!($($arg)*);
            // SAFETY: `0x4000_0000` (`SYSINFO.CHIP_ID`) is a read-only 32-bit APB identification register
            // on RP2350 (`0` in QEMU emulation, non-zero JEP106 ID on all physical RP2350 silicon).
            let running_in_qemu = unsafe {
                core::ptr::read_volatile(SYSINFO_CHIP_ID_ADDR as *const u32) == 0
            };
            if running_in_qemu {
                struct QemuWriter;
                impl core::fmt::Write for QemuWriter {
                    fn write_str(&mut self, s: &str) -> core::fmt::Result {
                        let ptr = QEMU_DEBUG_PORT_ADDR as *mut u32;
                        for &b in s.as_bytes() {
                            // SAFETY: Volatile MMIO debug write to QEMU char port (`0x5000_0A04`),
                            // gated on `SYSINFO.CHIP_ID == 0` so physical silicon DMA registers are untouched.
                            unsafe {
                                core::ptr::write_volatile(ptr, u32::from(b));
                            }
                        }
                        Ok(())
                    }
                }
                if let Err(_e) = core::fmt::write(&mut QemuWriter, formatted_args) {}
            }
        }
    };
}

#[cfg(all(
    not(all(
        not(feature = "std"),
        not(target_arch = "wasm32"),
        target_arch = "arm",
        target_os = "none"
    )),
    test
))]
#[macro_export]
macro_rules! qemu_log {
    ($($arg:tt)*) => {
        {
            std::eprintln!($($arg)*);
        }
    };
}

#[cfg(all(
    not(all(
        not(feature = "std"),
        not(target_arch = "wasm32"),
        target_arch = "arm",
        target_os = "none"
    )),
    not(test)
))]
#[macro_export]
macro_rules! qemu_log {
    ($($arg:tt)*) => {
        {
            let _args = format_args!($($arg)*);
        }
    };
}
