//! Tona main entry point.

#[cfg(target_arch = "wasm32")]
use js_sys::Promise;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn force_tls() -> i32 {
    thread_local! {
        static TLS_INIT: std::cell::UnsafeCell<i32> = std::cell::UnsafeCell::new(0);
    }
    TLS_INIT.with(|x| {
        // SAFETY: Forces TLS initialization on WASM where it isn't automatic.
        // Only accesses a thread-local variable, so no data races are possible.
        unsafe {
            let ptr = x.get();
            core::ptr::write_volatile(ptr, core::ptr::read_volatile(ptr) + 1);
            core::ptr::read_volatile(ptr)
        }
    })
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn start_worker_pool(num_threads: usize) -> Promise {
    console_error_panic_hook::set_once();
    force_tls();
    tonarack::init_thread_pool(num_threads)
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn mark_wasm_worker_pool_ready() {
    tonarack::audio::backend::wasm_worklet::mark_worker_pool_ready();
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn start_app() {
    console_error_panic_hook::set_once();
    tonarack::run();
}
#[cfg(not(target_arch = "wasm32"))]
use tonarack::run;

#[cfg(all(
    not(target_arch = "wasm32"),
    feature = "tracy",
    not(feature = "dhat-heap")
))]
#[global_allocator]
static GLOBAL: tracy_client::ProfiledAllocator<std::alloc::System> =
    tracy_client::ProfiledAllocator::new(std::alloc::System, 100);

#[cfg(feature = "dhat-heap")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

fn main() {
    #[cfg(feature = "dhat-heap")]
    dhat::Profiler::new_heap();

    #[cfg(not(target_arch = "wasm32"))]
    {
        ctrlc::set_handler(move || {
            audio_engine::buffer_pool::set_shutdown_flag();
            std::process::exit(0);
        })
        .expect("failed to set Ctrl-C handler");

        run();

        audio_engine::buffer_pool::set_shutdown_flag();
    }
}
